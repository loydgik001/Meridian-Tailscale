package main

import (
	"context"
	"io"
	"net"
	"net/netip"
	"os"
	"sync"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tsnet"
)

const overlayPort = 45542
const maxFlows = 256
const idle = 90 * time.Second

type dialer func(context.Context, string, string) (net.Conn, error)

// Both sides relay raw traffic. Only the Rust room controller interprets game ports.
func bridge(node *tsnet.Server, client *local.Client, self *ipnstate.PeerStatus, bind, dst netip.AddrPort, host bool) error {
	listen, packet, dial := net.Listen, net.ListenPacket, dialer(node.Dial)
	if host {
		listen, packet, dial = node.Listen, node.ListenPacket, (&net.Dialer{}).DialContext
	}
	tcp, err := listen("tcp4", bind.String())
	if err != nil {
		return err
	}
	defer tcp.Close()
	addr, err := netip.ParseAddrPort(tcp.Addr().String())
	if err != nil {
		return err
	}
	udp, err := packet("udp4", addr.String())
	if err != nil {
		return err
	}
	defer udp.Close()
	if err := output.Encode(map[string]any{
		"event": "transport", "address": addr.String(), "id": self.NodeID, "name": nodeName(self),
	}); err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	links := newLinks(host)
	drained := make(chan error, 1)
	done := make(chan error, 3)
	go func() { drained <- links.streams(tcp, dst.String(), dial) }()
	go func() { done <- datagrams(udp, dst.String(), dial) }()
	go func() { done <- links.watch(ctx, client) }()
	go func() {
		_, err := io.Copy(io.Discard, os.Stdin)
		done <- err
	}()
	select {
	case err := <-drained:
		return err
	case err := <-done:
		cancel()
		tcp.Close()
		// Rust drops the local room sockets first. Give their FINs time to reach
		// the other nodes before closing the userspace TCP stack.
		select {
		case <-drained:
		case <-time.After(1500 * time.Millisecond):
		}
		return err
	}
}

func (links *activeLinks) streams(listener net.Listener, dst string, dial dialer) error {
	var active sync.WaitGroup
	defer active.Wait()
	slots := make(chan struct{}, maxFlows)
	for {
		incoming, err := listener.Accept()
		if err != nil {
			return err
		}
		select {
		case slots <- struct{}{}:
			active.Go(func() {
				defer func() { <-slots }()
				defer incoming.Close()
				ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
				next, err := dial(ctx, "tcp", dst)
				cancel()
				if err != nil {
					return
				}
				defer next.Close()
				defer links.track(incoming, next)()
				relay(incoming, next)
			})
		default:
			incoming.Close()
		}
	}
}

func relay(a, b net.Conn) {
	done := make(chan struct{}, 2)
	copyTo := func(dst, src net.Conn) {
		_, err := io.Copy(dst, src)
		if half, ok := dst.(interface{ CloseWrite() error }); ok && err == nil {
			half.CloseWrite()
		} else {
			dst.Close()
		}
		done <- struct{}{}
	}
	go copyTo(a, b)
	go copyTo(b, a)
	<-done
	// Drain a final reply, but don't let a half-open peer keep a relay slot forever.
	deadline := time.Now().Add(15 * time.Second)
	a.SetDeadline(deadline)
	b.SetDeadline(deadline)
	<-done
}

func datagrams(listener net.PacketConn, dst string, dial dialer) error {
	flows := make(map[string]net.Conn)
	var mu sync.Mutex
	defer func() {
		mu.Lock()
		defer mu.Unlock()
		for _, conn := range flows {
			conn.Close()
		}
	}()
	// Each client socket needs a distinct return path, including clients on the same IP.
	reply := func(conn net.Conn, peer net.Addr) {
		defer func() {
			conn.Close()
			mu.Lock()
			delete(flows, peer.String())
			mu.Unlock()
		}()
		buf := make([]byte, 65535)
		for {
			n, err := conn.Read(buf)
			if err != nil {
				return
			}
			conn.SetReadDeadline(time.Now().Add(idle))
			if _, err := listener.WriteTo(buf[:n], peer); err != nil {
				return
			}
		}
	}
	buf := make([]byte, 65535)
	for {
		n, peer, err := listener.ReadFrom(buf)
		if err != nil {
			return err
		}
		mu.Lock()
		conn, full := flows[peer.String()], len(flows) >= maxFlows
		mu.Unlock()
		if conn == nil {
			if full {
				continue
			}
			ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
			conn, err = dial(ctx, "udp", dst)
			cancel()
			if err != nil {
				continue
			}
			conn.SetReadDeadline(time.Now().Add(idle))
			mu.Lock()
			flows[peer.String()] = conn
			mu.Unlock()
			go reply(conn, peer)
		}
		conn.SetReadDeadline(time.Now().Add(idle))
		if _, err := conn.Write(buf[:n]); err != nil {
			conn.Close()
		}
	}
}
