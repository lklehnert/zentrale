package mailbox

import (
	"bufio"
	"context"
	"crypto/tls"
	"errors"
	"io"
	"net"
	"strings"
	"time"
)

// Visit receives stable transport identifiers and a lazy reader. Returning
// false stops the scan. Reading is optional and never changes mailbox state.
type Visit func(id string, read func() ([]byte, error)) (bool, error)

func Scan(ctx context.Context, config Config, visit Visit) error {
	switch config.Protocol {
	case "imap", "pop3":
		conn, closeConnection, err := mailConnection(ctx, config.Endpoint, true)
		if err != nil {
			return err
		}
		defer closeConnection()
		if config.Protocol == "imap" {
			return scanIMAP(conn, config, visit)
		}
		return scanPOP(conn, config, visit)
	case "jmap":
		return scanJMAP(ctx, config, visit)
	default:
		return errors.New("unsupported mailbox protocol")
	}
}

func tlsConfig(address string) *tls.Config {
	host, _, _ := net.SplitHostPort(address)
	return &tls.Config{ServerName: host, MinVersion: tls.VersionTLS12}
}

func mailConnection(ctx context.Context, address string, implicitTLS bool) (net.Conn, func(), error) {
	dialer := &net.Dialer{Timeout: 15 * time.Second}
	var conn net.Conn
	var err error
	if implicitTLS {
		conn, err = (&tls.Dialer{NetDialer: dialer, Config: tlsConfig(address)}).DialContext(ctx, "tcp", address)
	} else {
		conn, err = dialer.DialContext(ctx, "tcp", address)
	}
	if err != nil {
		return nil, nil, err
	}
	deadline := time.Now().Add(60 * time.Second)
	if limit, ok := ctx.Deadline(); ok && limit.Before(deadline) {
		deadline = limit
	}
	_ = conn.SetDeadline(deadline)
	stop := context.AfterFunc(ctx, func() { _ = conn.Close() })
	return conn, func() { stop(); _ = conn.Close() }, nil
}

func wireLine(r *bufio.Reader) (string, error) {
	line, err := r.ReadSlice('\n')
	return strings.TrimRight(string(line), "\r\n"), err
}

func readMessage(r io.Reader) ([]byte, error) {
	data, err := io.ReadAll(io.LimitReader(r, maxMessageBytes+1))
	if len(data) > maxMessageBytes {
		return nil, ErrDiscard
	}
	return data, err
}
