package fileshare

import (
	"context"
	"encoding/binary"
	"io"
	"net"
	"os"
	"time"
)

func (s *Share) directRoute() bool {
	return s.bypassVPN && os.Getenv("ZENTRALE_SHARE_SOCKET") != ""
}

func dialDirect(ctx context.Context, network, address string) (net.Conn, error) {
	if network != "tcp" || len(address) > 512 {
		return nil, ErrUnavailable
	}
	ctx, cancel := context.WithTimeout(ctx, dialTimeout)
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
		return nil, ErrUnavailable
	}
	return conn, nil
}

func (s *Share) dialTCP(ctx context.Context, address string) (net.Conn, func(), error) {
	dialer := net.Dialer{Timeout: dialTimeout}
	dial := dialer.DialContext
	if s.directRoute() {
		dial = dialDirect
	}
	conn, err := dial(ctx, "tcp", address)
	if err != nil {
		return nil, nil, operationError(ctx)
	}
	if deadline, ok := ctx.Deadline(); ok {
		if err := conn.SetDeadline(deadline); err != nil {
			conn.Close()
			return nil, nil, operationError(ctx)
		}
	}

	// Cancelling the socket also unblocks protocol calls without a context.
	stop := context.AfterFunc(ctx, func() { conn.Close() })
	return conn, func() {
		stop()
		conn.Close()
	}, nil
}
