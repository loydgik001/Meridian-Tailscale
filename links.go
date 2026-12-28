package main

import (
	"context"
	"maps"
	"net"
	"net/netip"
	"strconv"
	"strings"
	"sync"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tailcfg"
)

type activeLinks struct {
	host    bool
	mu      sync.Mutex
	ips     map[uint16]netip.Addr
	changed chan struct{}
}

func newLinks(host bool) *activeLinks {
	return &activeLinks{host: host, ips: make(map[uint16]netip.Addr), changed: make(chan struct{}, 1)}
}

func (links *activeLinks) notify() {
	select {
	case links.changed <- struct{}{}:
	default:
	}
}

// The loopback source port identifies the same live TCP flow in the Rust room.
func (links *activeLinks) track(incoming, next net.Conn) func() {
	loopback, remote := incoming.RemoteAddr(), next.RemoteAddr()
	if links.host {
		loopback, remote = next.LocalAddr(), incoming.RemoteAddr()
	}
	addr, err := netip.ParseAddrPort(loopback.String())
	peer, peerErr := netip.ParseAddrPort(remote.String())
	if err != nil || peerErr != nil {
		return func() {}
	}
	links.mu.Lock()
	links.ips[addr.Port()] = peer.Addr().Unmap()
	links.mu.Unlock()
	links.notify()
	return func() {
		links.mu.Lock()
		delete(links.ips, addr.Port())
		links.mu.Unlock()
		links.notify()
	}
}

type linkInfo struct {
	ID    tailcfg.NodeID `json:"id"`
	Name  string         `json:"name"`
	Route string         `json:"route,omitempty"`
}

func nodeName(peer *ipnstate.PeerStatus) string {
	name, _, _ := strings.Cut(peer.DNSName, ".")
	if name == "" {
		return "Tailscale #" + strconv.FormatInt(int64(peer.NodeID), 10)
	}
	return name
}

func route(peer *ipnstate.PeerStatus) string {
	// Relay may contain the home DERP region even on a direct or idle link.
	switch {
	case !peer.Active:
		return ""
	case peer.CurAddr != "":
		return "direct"
	case peer.PeerRelay != "" || peer.Relay != "":
		return "relay"
	default:
		return ""
	}
}

func (links *activeLinks) snapshot(status *ipnstate.Status) map[uint16]linkInfo {
	byIP := make(map[netip.Addr]*ipnstate.PeerStatus)
	for _, peer := range status.Peer {
		for _, ip := range peer.TailscaleIPs {
			byIP[ip] = peer
		}
	}
	links.mu.Lock()
	defer links.mu.Unlock()
	paths := make(map[uint16]linkInfo, len(links.ips))
	for port, ip := range links.ips {
		if peer := byIP[ip]; peer != nil && peer.NodeID > 0 {
			paths[port] = linkInfo{ID: peer.NodeID, Name: nodeName(peer), Route: route(peer)}
		}
	}
	return paths
}

func (links *activeLinks) watch(ctx context.Context, client *local.Client) error {
	ticker := time.NewTicker(2 * time.Second)
	defer ticker.Stop()
	var previous map[uint16]linkInfo
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-ticker.C:
		case <-links.changed:
		}
		links.mu.Lock()
		active := len(links.ips) > 0
		links.mu.Unlock()
		paths := map[uint16]linkInfo{}
		if active {
			poll, cancel := context.WithTimeout(ctx, 2*time.Second)
			status, err := client.Status(poll)
			cancel()
			if err == nil {
				paths = links.snapshot(status)
			}
		}
		if !maps.Equal(previous, paths) {
			if err := output.Encode(map[string]any{"event": "paths", "links": paths}); err != nil {
				return err
			}
			previous = paths
		}
	}
}
