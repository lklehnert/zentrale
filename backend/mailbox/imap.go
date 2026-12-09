package mailbox

import (
	"bufio"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"regexp"
	"strconv"
	"strings"
	"unicode/utf16"
)

var uidValidityPattern = regexp.MustCompile(`(?i)\[UIDVALIDITY ([1-9][0-9]*)\]`)
var fetchUIDPattern = regexp.MustCompile(`(?i)[ (]UID ([1-9][0-9]*)[ )]`)
var bodyLiteralPattern = regexp.MustCompile(`(?i)[ (]BODY\[\](?:<0>)? \{([0-9]+)\}$`)
var fetchLinePattern = regexp.MustCompile(`(?i)^\* [1-9][0-9]* FETCH \(`)

type imapConnection struct {
	conn     net.Conn
	reader   *bufio.Reader
	sequence int
}

func scanIMAP(conn net.Conn, c Config, visit Visit) error {
	client := imapConnection{conn: conn, reader: bufio.NewReaderSize(conn, 1<<20)}
	greeting, err := wireLine(client.reader)
	if err != nil || !strings.HasPrefix(strings.ToUpper(greeting), "* OK ") {
		return errors.New("IMAP greeting failed")
	}
	if err := client.command("LOGIN "+imapQuote(c.Username)+" "+imapQuote(c.Password), nil); err != nil {
		return errors.New("IMAP login failed")
	}
	folder := c.Folder
	if folder == "" {
		folder = "INBOX"
	}
	var validity string
	if err := client.command("EXAMINE "+imapQuote(imapFolder(folder)), func(line string) error {
		if match := uidValidityPattern.FindStringSubmatch(line); len(match) > 0 {
			validity = match[1]
		}
		return nil
	}); err != nil || validity == "" {
		return errors.New("IMAP mailbox unavailable or missing UIDVALIDITY")
	}
	var uids []string
	if err := client.command("UID SEARCH ALL", func(line string) error {
		if fields := strings.Fields(line); len(fields) >= 2 && fields[0] == "*" && strings.EqualFold(fields[1], "SEARCH") {
			uids = append(uids, fields[2:]...)
		}
		return nil
	}); err != nil {
		return err
	}
	for _, uid := range uids {
		if _, ok := positiveNumber(uid); !ok {
			return errors.New("invalid IMAP UID")
		}
		more, err := visit(validity+":"+uid, func() ([]byte, error) { return client.fetch(uid) })
		if err != nil || !more {
			return err
		}
	}
	return nil
}

func (c *imapConnection) command(command string, response func(string) error) error {
	c.sequence++
	tag := "Z" + strconv.Itoa(c.sequence)
	if _, err := fmt.Fprintf(c.conn, "%s %s\r\n", tag, command); err != nil {
		return err
	}
	for {
		line, err := wireLine(c.reader)
		if err != nil {
			return err
		}
		if status, ok := strings.CutPrefix(line, tag+" "); ok {
			result := strings.Fields(status)
			if len(result) > 0 && strings.EqualFold(result[0], "OK") {
				if response != nil {
					return response(line)
				}
				return nil
			}
			return errors.New("IMAP command rejected")
		}
		if !strings.HasPrefix(line, "* ") || strings.HasPrefix(strings.ToUpper(line), "* BYE") {
			return errors.New("unexpected IMAP response")
		}
		if response != nil {
			if err := response(line); err != nil {
				return err
			}
		}
	}
}

func (c *imapConnection) fetch(uid string) ([]byte, error) {
	var data []byte
	var discard bool
	err := c.command(fmt.Sprintf("UID FETCH %s (UID BODY.PEEK[]<0.%d>)", uid, maxMessageBytes+1), func(line string) error {
		if !fetchLinePattern.MatchString(line) {
			return nil
		}
		match := bodyLiteralPattern.FindStringSubmatch(line)
		if match == nil {
			return nil
		}
		size, err := strconv.Atoi(match[1])
		if err != nil || size > maxMessageBytes+1 || data != nil || discard {
			return errors.New("invalid IMAP body literal")
		}
		body := make([]byte, size)
		if _, err := io.ReadFull(c.reader, body); err != nil {
			return err
		}
		tail, err := wireLine(c.reader)
		if err != nil {
			return err
		}
		identity := fetchUIDPattern.FindStringSubmatch(line + tail)
		if identity == nil || identity[1] != uid || !strings.HasSuffix(tail, ")") {
			return errors.New("IMAP body has an unexpected UID")
		}
		if size > maxMessageBytes {
			discard = true
		} else {
			data = body
		}
		return nil
	})
	if err == nil && (discard || data == nil) {
		return nil, ErrDiscard
	}
	return data, err
}

func imapQuote(value string) string {
	return `"` + strings.NewReplacer(`\`, `\\`, `"`, `\"`).Replace(value) + `"`
}

func imapFolder(folder string) string {
	var b strings.Builder
	var unicode []rune
	flush := func() {
		if len(unicode) == 0 {
			return
		}
		b.WriteByte('&')
		var encoded []byte
		for _, unit := range utf16.Encode(unicode) {
			encoded = binary.BigEndian.AppendUint16(encoded, unit)
		}
		b.WriteString(base64.NewEncoding("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,").WithPadding(base64.NoPadding).EncodeToString(encoded))
		b.WriteByte('-')
		unicode = unicode[:0]
	}
	for _, r := range folder {
		if r < 0x20 || r > 0x7e {
			unicode = append(unicode, r)
			continue
		}
		flush()
		b.WriteRune(r)
		if r == '&' {
			b.WriteByte('-')
		}
	}
	flush()
	return b.String()
}

func positiveNumber(s string) (uint64, bool) {
	n, err := strconv.ParseUint(s, 10, 32)
	return n, err == nil && n > 0 && strconv.FormatUint(n, 10) == s
}
