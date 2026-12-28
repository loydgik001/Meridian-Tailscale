package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/ipn"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/ipn/store"
	"tailscale.com/tsnet"
)

var output = json.NewEncoder(os.Stdout)

func account(name, avatar string) error {
	event := map[string]any{"event": "account", "online": name != "", "name": name}
	if u, err := url.Parse(avatar); err == nil && u.Scheme == "https" && u.Hostname() != "" && u.User == nil {
		event["avatar"] = map[string]string{"url": u.String()}
	}
	return output.Encode(event)
}

func loginURL(raw string) bool {
	u, err := url.Parse(raw)
	return err == nil && u.Scheme == "https" && u.Host == "login.tailscale.com" && u.User == nil && len(u.Path) > 1
}

func awaitStatus(ctx context.Context, client *local.Client, login bool) (*ipnstate.Status, error) {
	tick := time.NewTicker(300 * time.Millisecond)
	defer tick.Stop()
	sent := ""
	for {
		status, err := client.Status(ctx)
		if err != nil {
			return nil, err
		}
		if status.BackendState == ipn.Running.String() && status.Self != nil && len(status.TailscaleIPs) > 0 {
			return status, nil
		}
		if status.AuthURL != "" {
			if !login {
				return nil, nil
			}
			if !loginURL(status.AuthURL) {
				return nil, errors.New("login origin")
			}
			if status.AuthURL != sent {
				if err := output.Encode(map[string]string{"event": "authorize", "url": status.AuthURL}); err != nil {
					return nil, err
				}
				sent = status.AuthURL
			}
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-tick.C:
		}
	}
}

func run() error {
	// Keep tsnet's node files separate from the account lock. The Windows file
	// store reserves the directory name "Tailscale" for daemon ACL management.
	dir := filepath.Join(os.Getenv("FLSL_ACCOUNT_DIR"), "node")
	if len(os.Args) != 2 || !filepath.IsAbs(dir) {
		return errors.New("configuration")
	}
	mode := os.Args[1]
	if mode != "login" {
		if _, err := os.Stat(filepath.Join(dir, "tailscaled.state")); os.IsNotExist(err) {
			return account("", "")
		}
	}
	limit := 20 * time.Second
	if mode == "login" {
		limit = 175 * time.Second
	}
	ctx, cancel := context.WithTimeout(context.Background(), limit)
	defer cancel()
	// Use only this plugin's state. The generic Windows store can migrate system state.
	quiet := func(string, ...any) {}
	state, err := store.NewFileStore(quiet, filepath.Join(dir, "tailscaled.state"))
	if err != nil {
		return err
	}
	node := &tsnet.Server{
		Dir: dir, Hostname: "meridian-game", ControlURL: ipn.DefaultControlURL,
		UserLogf: quiet, Store: state,
	}
	client, err := node.LocalClient()
	if err != nil {
		return err
	}
	defer node.Close()
	if mode == "logout" {
		if err := client.Logout(ctx); err != nil {
			return err
		}
		return account("", "")
	}
	status, err := awaitStatus(ctx, client, mode == "login")
	if err != nil {
		return err
	}
	if status == nil {
		return account("", "")
	}
	switch mode {
	case "account", "login":
		profile := status.User[status.Self.UserID]
		name := profile.DisplayName
		if name == "" {
			name = profile.LoginName
		}
		if name == "" {
			name = status.Self.HostName
		}
		return account(name, profile.ProfilePicURL)
	case "host", "join":
		scanner := bufio.NewScanner(os.Stdin)
		if !scanner.Scan() {
			return io.EOF
		}
		dst, err := netip.ParseAddrPort(scanner.Text())
		if err != nil || !dst.Addr().Is4() || dst.Port() == 0 {
			return errors.New("address")
		}
		if mode == "host" {
			if !dst.Addr().IsLoopback() {
				return errors.New("local")
			}
			self, _ := node.TailscaleIPs()
			if !self.IsValid() {
				return errors.New("address")
			}
			return bridge(node, client, status.Self, netip.AddrPortFrom(self, overlayPort), dst, true)
		}
		if !knownPeer(status, dst) {
			return output.Encode(map[string]string{"event": "error", "code": "unreachable"})
		}
		return bridge(node, client, status.Self, netip.MustParseAddrPort("127.0.0.1:0"), dst, false)
	}
	return errors.New("mode")
}

func knownPeer(status *ipnstate.Status, dst netip.AddrPort) bool {
	if dst.Port() != overlayPort {
		return false
	}
	for _, peer := range status.Peer {
		for _, addr := range peer.TailscaleIPs {
			if addr == dst.Addr() {
				return true
			}
		}
	}
	return false
}

func main() {
	log.SetOutput(io.Discard)
	if err := run(); err != nil {
		os.Exit(1)
	}
}
