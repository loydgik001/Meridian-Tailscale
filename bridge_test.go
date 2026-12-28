package main

import (
	"context"
	"io"
	"net"
	"net/http/httptest"
	"net/netip"
	"testing"
	"testing/synctest"
	"time"

	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tsnet"
	"tailscale.com/tstest/integration"
	"tailscale.com/tstest/integration/testcontrol"
	"tailscale.com/types/key"
	"tailscale.com/types/logger"
)

func TestLoginOrigin(t *testing.T) {
	for link, want := range map[string]bool{
		"https://login.tailscale.com/a/test":             true,
		"https://login.tailscale.com.example.org/a/test": false,
		"https://user@login.tailscale.com/a/test":        false,
		"http://login.tailscale.com/a/test":              false,
	} {
		if loginURL(link) != want {
			t.Error("unexpected origin decision")
		}
	}
}

func must[T any](t *testing.T) func(T, error) T {
	return func(value T, err error) T {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		return value
	}
}

type halfOpenConn struct{ net.Conn }

func (halfOpenConn) CloseWrite() error { return nil }

func TestRelayReleasesHalfOpenPeer(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		source, client := net.Pipe()
		defer source.Close()
		target, peer := net.Pipe()
		defer target.Close()
		defer peer.Close()
		client.Close()
		// The peer keeps its write half open without ever sending a reply.
		relay(source, halfOpenConn{target})
	})
}

func TestRoomRoutesExcludeUnconnectedNodesAndClearIdlePaths(t *testing.T) {
	peer := &ipnstate.PeerStatus{
		NodeID: 101, DNSName: "guest.private.example.", TailscaleIPs: []netip.Addr{netip.MustParseAddr("100.64.0.2")},
		Active: true, CurAddr: "192.0.2.1:1234", Relay: "region",
	}
	status := &ipnstate.Status{Peer: map[key.NodePublic]*ipnstate.PeerStatus{
		key.NewNode().Public(): peer,
		key.NewNode().Public(): {NodeID: 102, DNSName: "unrelated.private.example.", TailscaleIPs: []netip.Addr{netip.MustParseAddr("100.64.0.3")}},
	}}
	links := newLinks(true)
	links.ips[10001] = peer.TailscaleIPs[0]
	check := func(want string) {
		t.Helper()
		paths := links.snapshot(status)
		if len(paths) != 1 || paths[10001] != (linkInfo{ID: 101, Name: "guest", Route: want}) {
			t.Fatalf("unexpected room links: %v", paths)
		}
	}
	check("direct")
	peer.CurAddr = ""
	check("relay")
	peer.Relay, peer.PeerRelay = "", "192.0.2.1:5678:vni:1"
	check("relay")
	peer.Active = false
	check("")
}

func TestTailnetRelays(t *testing.T) {
	t.Setenv("PATH", "")
	ctrl := &testcontrol.Server{DERPMap: integration.RunDERPAndSTUN(t, logger.Discard, "127.0.0.1"), Logf: logger.Discard}
	ctrl.HTTPTestServer = httptest.NewUnstartedServer(ctrl)
	ctrl.HTTPTestServer.Start()
	defer ctrl.HTTPTestServer.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()
	node := func(name string) *tsnet.Server {
		s := &tsnet.Server{Dir: t.TempDir(), Hostname: name, ControlURL: ctrl.HTTPTestServer.URL, UserLogf: logger.Discard}
		t.Cleanup(func() { s.Close() })
		if _, err := s.Up(ctx); err != nil {
			t.Fatal(err)
		}
		return s
	}
	host, guest := node("host"), node("guest")
	addr, _ := host.TailscaleIPs()
	remote := netip.AddrPortFrom(addr, overlayPort)
	status, err := guest.Up(ctx)
	if err != nil || !knownPeer(status, remote) {
		t.Fatal("host not found", err)
	}
	deadline, _ := ctx.Deadline()
	local := (&net.Dialer{}).DialContext
	t.Run("TCP", func(t *testing.T) {
		server := must[net.Listener](t)(net.Listen("tcp", "127.0.0.1:0"))
		defer server.Close()
		inbound := must[net.Listener](t)(host.Listen("tcp4", remote.String()))
		defer inbound.Close()
		outbound := must[net.Listener](t)(net.Listen("tcp4", "127.0.0.1:0"))
		defer outbound.Close()
		hostLinks, guestLinks := newLinks(true), newLinks(false)
		go hostLinks.streams(inbound, server.Addr().String(), local)
		go guestLinks.streams(outbound, remote.String(), guest.Dial)
		accepted := make(chan uint16, 1)
		go func() {
			conn, err := server.Accept()
			if err != nil {
				return
			}
			defer conn.Close()
			conn.SetDeadline(deadline)
			var req [5]byte
			if _, err := io.ReadFull(conn, req[:]); err != nil {
				return
			}
			accepted <- conn.RemoteAddr().(*net.TCPAddr).AddrPort().Port()
			if _, err := io.ReadAll(conn); err == nil {
				conn.Write(req[:])
			}
		}()
		conn := must[net.Conn](t)(local(ctx, "tcp", outbound.Addr().String()))
		defer conn.Close()
		conn.SetDeadline(deadline)
		conn.Write([]byte("hello"))
		select {
		case hostPort := <-accepted:
			hostStatus := must[*ipnstate.Status](t)(host.Up(ctx))
			guestPort := conn.LocalAddr().(*net.TCPAddr).AddrPort().Port()
			if hostLinks.snapshot(hostStatus)[hostPort].ID != status.Self.NodeID ||
				guestLinks.snapshot(status)[guestPort].ID != hostStatus.Self.NodeID {
				t.Fatal("loopback connection did not resolve to its remote Tailscale node")
			}
		case <-ctx.Done():
			t.Fatal(ctx.Err())
		}
		conn.(*net.TCPConn).CloseWrite()
		reply := must[[]byte](t)(io.ReadAll(conn))
		if string(reply) != "hello" {
			t.Error("TCP half-close lost reply")
		}
	})
	t.Run("UDP", func(t *testing.T) {
		server := must[net.PacketConn](t)(net.ListenPacket("udp4", "127.0.0.1:0"))
		defer server.Close()
		server.SetDeadline(deadline)
		inbound := must[net.PacketConn](t)(host.ListenPacket("udp4", remote.String()))
		defer inbound.Close()
		outbound := must[net.PacketConn](t)(net.ListenPacket("udp4", "127.0.0.1:0"))
		defer outbound.Close()
		go datagrams(inbound, server.LocalAddr().String(), local)
		go datagrams(outbound, remote.String(), guest.Dial)
		go func() {
			var buf [16]byte
			for {
				n, peer, err := server.ReadFrom(buf[:])
				if err != nil {
					return
				}
				server.WriteTo(buf[:n], peer)
			}
		}()
		conn := must[net.Conn](t)(local(ctx, "udp", outbound.LocalAddr().String()))
		defer conn.Close()
		for ctx.Err() == nil {
			conn.Write([]byte("udp"))
			conn.SetReadDeadline(time.Now().Add(300 * time.Millisecond))
			var buf [16]byte
			if n, err := conn.Read(buf[:]); err == nil && string(buf[:n]) == "udp" {
				return
			}
		}
		t.Error("no UDP response")
	})
}
