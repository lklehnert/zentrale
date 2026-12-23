// The isolated worker has no database, provider credentials or network route.
package main

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
)

func run() error {
	syscall.Umask(0077)
	if len(os.Args) == 3 && os.Args[1] == "codex-exec-relay" {
		return codexproxy.ConnectRelay(os.Args[2], os.Stdin, os.Stdout)
	}
	if len(os.Args) == 2 && os.Args[1] == "health" {
		client, err := net.DialTimeout("unix", os.Getenv(codexproxy.WorkerSocketEnv), time.Second)
		if err != nil {
			return err
		}
		return client.Close()
	}
	if len(os.Args) != 1 {
		return errors.New("unexpected Codex worker command")
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	return codexproxy.RunWorker(ctx)
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
