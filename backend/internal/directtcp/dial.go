// Package directtcp connects explicitly opted-in clients through the isolated
// dialer, which uses the original DNS resolver and routes outside WireGuard.
package directtcp

import (
	"context"
	"encoding/binary"
	"errors"
	"io"
	"net"
	"os"
	"time"
)

var errUnavailable = errors.New("direct TCP dialer unavailable")

func Configured() bool {
	return os.Getenv("ZENTRALE_SHARE_SOCKET") != ""
}

// DialContext sends a hostname and port to the dialer without resolving it
// locally. A missing or failed dialer never falls back to another route.
func DialContext(ctx context.Context, network, address string) (net.Conn, error) {
	if !Configured() || network != "tcp" || len(address) == 0 || len(address) > 512 {
		return nil, errUnavailable
	}
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	conn, err := (&net.Dialer{}).DialContext(ctx, "unix", os.Getenv("ZENTRALE_SHARE_SOCKET"))
	if err != nil {
		return nil, err
	}
	stop := context.AfterFunc(ctx, func() { conn.Close() })
	defer stop()
	deadline, _ := ctx.Deadline()
	conn.SetDeadline(deadline)
	frame := binary.BigEndian.AppendUint16(nil, uint16(len(address)))
	var ack [1]byte
	if _, err = conn.Write(append(frame, address...)); err == nil {
		_, err = io.ReadFull(conn, ack[:])
	}
	if err != nil || ack[0] != 1 || !stop() || conn.SetDeadline(time.Time{}) != nil {
		conn.Close()
		return nil, errUnavailable
	}
	return conn, nil
}
