package main

import (
	"encoding/binary"
	"io"
	"net"
	"testing"
	"time"
)

func TestRelay(t *testing.T) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	go func() {
		peer, err := listener.Accept()
		if err != nil {
			return
		}
		defer peer.Close()
		io.Copy(peer, peer)
	}()
	client, server := net.Pipe()
	defer client.Close()
	client.SetDeadline(time.Now().Add(3 * time.Second))
	go relay(server)
	addr := listener.Addr().String()
	client.Write(append(binary.BigEndian.AppendUint16(nil, uint16(len(addr))), addr...))
	var ack [1]byte
	if _, err := io.ReadFull(client, ack[:]); err != nil || ack[0] != 1 {
		t.Fatal(err)
	}
	client.Write([]byte("test"))
	var b [4]byte
	if _, err := io.ReadFull(client, b[:]); err != nil || string(b[:]) != "test" {
		t.Fatal(b, err)
	}
}
