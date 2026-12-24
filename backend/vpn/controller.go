// Package vpn manages the encrypted WireGuard profile and the small privileged
// routing helper started by the VPN-capable container entrypoint.
package vpn

import (
	"bufio"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"net"
	"os"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/lklehnert/zentrale/datastore"
)

const credential = "outgoing_wireguard"

// VPNSettings is the only projection exposed to administrators. Never embed the
// stored configuration, the raw profile, or even a masked key in this type.
type VPNSettings struct {
	Available     bool   `json:"available"`
	Configured    bool   `json:"configured"`
	Enabled       bool   `json:"enabled"`
	State         string `json:"state"`
	Endpoint      string `json:"endpoint"`
	Addresses     string `json:"addresses"`
	DNS           string `json:"dns"`
	LastHandshake string `json:"lastHandshake"`
}

type config struct {
	Enabled                  bool
	Profile                  string
	Endpoint, Addresses, DNS string
}

type reply struct {
	State, Endpoint, Addresses, DNS, Error string
	Handshake                              int64
}

type Controller struct {
	mu     sync.Mutex
	store  *datastore.Instance
	conn   net.Conn
	reader *bufio.Reader
	legacy bool
	leases int
}

var errUnavailable = errors.New("WireGuard controller unavailable")

// Open runs before OIDC discovery, agent recovery or any other outbound work.
// A stored active policy must never silently disappear on a deployment change.
func Open(store *datastore.Instance) (*Controller, error) {
	c := &Controller{store: store, legacy: os.Getenv("ZENTRALE_VPN_LEGACY") == "1"}
	if v := os.Getenv("ZENTRALE_VPN_FD"); v != "" {
		os.Unsetenv("ZENTRALE_VPN_FD")
		fd, err := strconv.Atoi(v)
		if err != nil || fd < 3 {
			return nil, errUnavailable
		}
		syscall.CloseOnExec(fd)
		file := os.NewFile(uintptr(fd), "wireguard-control")
		if file == nil {
			return nil, errUnavailable
		}
		c.conn, err = net.FileConn(file)
		file.Close()
		if err != nil {
			return nil, errUnavailable
		}
		c.reader = bufio.NewReaderSize(c.conn, 8192)
	}
	if err := c.restore(); err != nil {
		c.Close()
		return nil, err
	}
	return c, nil
}

func (c *Controller) Close() {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.conn != nil {
		c.conn.Close()
		c.conn = nil
	}
}

func (c *Controller) load() (config, error) {
	raw, err := c.store.Credential(credential)
	if errors.Is(err, sql.ErrNoRows) {
		return config{}, nil
	}
	var cfg config
	if err != nil || json.Unmarshal(raw, &cfg) != nil || cfg.Profile == "" {
		return config{}, errors.New("cannot load encrypted WireGuard profile")
	}
	return cfg, nil
}

func (c *Controller) restore() error {
	if c.legacy {
		r, err := c.command("status", "")
		if err != nil || r.State != "active" {
			return errors.New("cannot restore mounted WireGuard profile")
		}
		return nil
	}
	cfg, err := c.load()
	if err != nil {
		return err
	}
	if cfg.Enabled {
		if _, err = c.command("apply", cfg.Profile); err != nil {
			return errors.New("cannot restore active WireGuard tunnel, refusing direct egress")
		}
	} else if c.conn != nil {
		_, err = c.command("disable", "")
	}
	return err
}

// One request at a time. Discard a broken channel instead of risking a stale
// reply being mistaken for approval of the next routing change.
func (c *Controller) command(action, profile string) (reply, error) {
	if c.conn == nil {
		return reply{}, errUnavailable
	}
	_ = c.conn.SetDeadline(time.Now().Add(20 * time.Second))
	err := json.NewEncoder(c.conn).Encode(map[string]string{"action": action, "profile": profile})
	var r reply
	if err == nil {
		var line []byte
		line, err = c.reader.ReadSlice('\n')
		if err == nil {
			err = json.Unmarshal(line, &r)
		}
	}
	if err != nil {
		c.conn.Close()
		c.conn = nil
		return reply{}, errUnavailable
	}
	switch r.Error {
	case "":
		return r, nil
	case "invalid":
		return reply{}, errors.New("invalid WireGuard profile")
	case "handshake":
		return reply{}, errors.New("WireGuard handshake timed out")
	default:
		return reply{}, errors.New("WireGuard network configuration failed")
	}
}

func (c *Controller) Status() (VPNSettings, error) {
	if c == nil {
		return VPNSettings{State: "unavailable"}, nil
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	cfg, err := c.load()
	if err != nil {
		return VPNSettings{}, err
	}
	return c.status(cfg), nil
}

func (c *Controller) status(cfg config) VPNSettings {
	s := VPNSettings{Enabled: cfg.Enabled, Configured: cfg.Profile != "", Endpoint: cfg.Endpoint, Addresses: cfg.Addresses, DNS: cfg.DNS, State: "unavailable"}
	if c.legacy {
		return VPNSettings{State: "legacy", Enabled: true, Configured: true}
	}
	if r, err := c.command("status", ""); err == nil {
		s.Available = true
		s.State = r.State
		if r.Handshake > 0 {
			s.LastHandshake = time.Unix(r.Handshake, 0).UTC().Format(time.RFC3339)
		}
	}
	return s
}

// Change probes a replacement before committing it. A failed handshake never
// touches live routing or credentials. Persist desired state before switching,
// so even an interrupted activation cannot restart with direct egress.
func (c *Controller) Change(ctx context.Context, action, profile string) (VPNSettings, error) {
	if c == nil {
		return VPNSettings{}, errUnavailable
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.conn == nil || c.legacy {
		return VPNSettings{}, errUnavailable
	}
	if err := ctx.Err(); err != nil {
		return VPNSettings{}, err
	}
	if c.leases != 0 && action != "probe" {
		return VPNSettings{}, errors.New("WireGuard is in use by protected conversations")
	}
	if len(profile) > 16384 {
		return VPNSettings{}, errors.New("invalid WireGuard profile")
	}
	cfg, err := c.load()
	if err != nil {
		return VPNSettings{}, err
	}
	previous := cfg
	switch action {
	case "delete":
		if cfg.Enabled {
			return VPNSettings{}, errors.New("disable WireGuard before removing the profile")
		}
		if err = c.store.DeleteCredential(credential); err != nil {
			return VPNSettings{}, err
		}
		return c.status(config{}), nil
	case "disable":
		if cfg.Profile == "" {
			return VPNSettings{}, errors.New("no WireGuard profile configured")
		}
		cfg.Enabled = false
	case "save", "enable", "probe":
		if action == "save" && cfg.Enabled {
			return VPNSettings{}, errors.New("use enable to replace an active WireGuard profile")
		}
		if profile != "" {
			cfg.Profile = strings.TrimSpace(profile)
		}
		if cfg.Profile == "" {
			return VPNSettings{}, errors.New("no WireGuard profile configured")
		}
		operation := "probe"
		if action == "save" {
			operation = "validate"
		}
		info, e := c.command(operation, cfg.Profile)
		if e != nil {
			return VPNSettings{}, e
		}
		if action == "probe" {
			return VPNSettings{Available: true, State: "verified", Endpoint: info.Endpoint, Addresses: info.Addresses, DNS: info.DNS}, nil
		}
		cfg.Endpoint, cfg.Addresses, cfg.DNS = info.Endpoint, info.Addresses, info.DNS
		cfg.Enabled = action == "enable"
	default:
		return VPNSettings{}, errors.New("invalid WireGuard action")
	}
	if err := ctx.Err(); err != nil {
		return VPNSettings{}, err
	}
	if action == "enable" {
		// Seal direct egress before committing an enabled policy, including
		// the interval between a successful handshake and interface setup.
		if _, err = c.command("guard", ""); err != nil {
			return VPNSettings{}, err
		}
	}
	if err = c.persist(cfg); err != nil {
		if action == "enable" && !previous.Enabled {
			_, _ = c.command("disable", "")
		}
		return VPNSettings{}, err
	}
	switch action {
	case "enable":
		_, err = c.command("apply", cfg.Profile)
	case "disable":
		_, err = c.command("disable", "")
	}
	if err != nil {
		// A failed first activation stays blocked. For a replacement, put
		// the last known profile back without ever dropping the firewall.
		if previous.Enabled {
			if restoreErr := c.persist(previous); restoreErr != nil {
				return VPNSettings{}, restoreErr
			}
			_, _ = c.command("apply", previous.Profile)
		}
		return VPNSettings{}, err
	}
	return c.status(cfg), nil
}

func (c *Controller) persist(cfg config) error {
	raw, err := json.Marshal(cfg)
	if err != nil {
		return err
	}
	return c.store.SetCredential(credential, raw)
}

// Acquire pins the active kill-switch policy. A disconnect can block traffic
// but cannot switch a protected turn to direct routing. Only administrators
// change the container policy. A conversation never toggles a global route.
func (c *Controller) Acquire() (func(), error) {
	if c == nil {
		return nil, errUnavailable
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	status, err := c.command("status", "")
	if err != nil || status.State != "active" {
		return nil, errUnavailable
	}
	c.leases++
	return sync.OnceFunc(func() { c.mu.Lock(); c.leases--; c.mu.Unlock() }), nil
}
