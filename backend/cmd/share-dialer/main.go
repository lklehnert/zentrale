// share-dialer is the only UID exempted from VPN routing. It has no application
// data, credentials, published ports or access to the Codex worker.
package main

import (
	"encoding/binary"
	"io"
	"log"
	"net"
	"os"
	"time"
)

const socket = "/run/share-dialer/direct.sock"

func main() {
	if err := os.Remove(socket); err != nil && !os.IsNotExist(err) {
		log.Fatal(err)
	}
	listener, err := net.Listen("unix", socket)
	if err != nil {
		log.Fatal(err)
	}
	defer listener.Close()
	if err := os.Chmod(socket, 0660); err != nil {
		log.Fatal(err)
	}
	slots := make(chan struct{}, 64)
	for {
		conn, err := listener.Accept()
		if err != nil {
			log.Fatal(err)
		}
		select {
		case slots <- struct{}{}:
			go func() { defer func() { <-slots }(); relay(conn) }()
		default:
			conn.Close()
		}
	}
}

func relay(client net.Conn) {
	defer client.Close()
	deadline := time.Now().Add(10 * time.Second)
	client.SetDeadline(deadline)
	var length uint16
	if binary.Read(client, binary.BigEndian, &length) != nil || length == 0 || length > 512 {
		return
	}
	address := make([]byte, length)
	if _, err := io.ReadFull(client, address); err != nil {
		return
	}
	// Resolve here too, so LAN-only names never go to the VPN resolver.
	peer, err := net.DialTimeout("tcp", string(address), time.Until(deadline))
	if err != nil {
		return
	}
	defer peer.Close()
	if _, err = client.Write([]byte{1}); err != nil {
		return
	}
	deadline = time.Now().Add(10 * time.Minute)
	client.SetDeadline(deadline)
	peer.SetDeadline(deadline)
	go func() { _, _ = io.Copy(peer, client); peer.Close() }()
	_, _ = io.Copy(client, peer)
}
