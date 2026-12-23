package fileshare

import (
	"context"
	"net"

	"github.com/lklehnert/zentrale/internal/directtcp"
)

func (s *Share) directRoute() bool {
	return s.bypassVPN && directtcp.Configured()
}

func (s *Share) dialTCP(ctx context.Context, address string) (net.Conn, func(), error) {
	dialer := net.Dialer{Timeout: dialTimeout}
	dial := dialer.DialContext
	if s.directRoute() {
		dial = directtcp.DialContext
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
