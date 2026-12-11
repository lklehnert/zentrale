package mailbox

import (
	"bufio"
	"errors"
	"io"
	"net"
	"net/textproto"
	"strconv"
	"strings"
)

type popConnection struct {
	conn     net.Conn
	reader   *bufio.Reader
	lastSize int64
}

func scanPOP(conn net.Conn, c Config, visit Visit) error {
	client := popConnection{conn: conn, reader: bufio.NewReaderSize(conn, 16<<10)}
	if err := client.ok(); err != nil {
		return err
	}
	if err := client.command("USER " + c.Username); err != nil {
		return errors.New("POP3 login failed")
	}
	if err := client.command("PASS " + c.Password); err != nil {
		return errors.New("POP3 login failed")
	}
	if err := client.command("UIDL"); err != nil {
		return errors.New("POP3 server must support UIDL")
	}
	type entry struct{ number, id string }
	var entries []entry
	for {
		line, err := wireLine(client.reader)
		if err != nil {
			return err
		}
		if line == "." {
			break
		}
		fields := strings.Fields(line)
		if len(fields) != 2 || len(fields[1]) > 70 || len(entries) >= 100000 {
			return errors.New("invalid or oversized POP3 UIDL listing")
		}
		if _, ok := positiveNumber(fields[0]); !ok {
			return errors.New("invalid POP3 message number")
		}
		entries = append(entries, entry{fields[0], fields[1]})
	}
	for _, entry := range entries {
		closed := false
		more, err := visit(entry.id, func() ([]byte, error) {
			if err := client.command("LIST " + entry.number); err != nil {
				return nil, err
			}
			// The LIST status line is consumed by command. Use the size to
			// avoid downloading an oversized message, and still bound RETR.
			if client.lastSize > maxMessageBytes {
				return nil, ErrDiscard
			}
			if err := client.command("RETR " + entry.number); err != nil {
				return nil, err
			}
			data, err := readMessage(textproto.NewReader(client.reader).DotReader())
			if errors.Is(err, ErrDiscard) {
				closed = true
			}
			return data, err
		})
		if err != nil || !more || closed {
			return err
		}
	}
	return client.command("QUIT")
}

func (c *popConnection) command(command string) error {
	if _, err := io.WriteString(c.conn, command+"\r\n"); err != nil {
		return err
	}
	return c.ok()
}

func (c *popConnection) ok() error {
	line, err := wireLine(c.reader)
	if err != nil {
		return err
	}
	if line != "+OK" && !strings.HasPrefix(line, "+OK ") {
		return errors.New("POP3 command rejected")
	}
	c.lastSize = 0
	if fields := strings.Fields(line); len(fields) == 3 {
		c.lastSize, _ = strconv.ParseInt(fields[2], 10, 64)
	}
	return nil
}
