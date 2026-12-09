package mailbox

import (
	"bytes"
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"mime"
	"mime/multipart"
	"mime/quotedprintable"
	"net"
	"net/mail"
	"net/smtp"
	"net/textproto"
	"strings"
	"time"
)

var ErrDeliveryUncertain = errors.New("SMTP acceptance is unknown")

type Reply struct {
	To, Subject, ID, InReplyTo, Text string
	Date                             time.Time
	Files                            []File
}

func Send(ctx context.Context, c Config, reply Reply) error {
	wire, err := encodeReply(c.From, reply)
	if err != nil {
		return err
	}
	conn, closeConnection, err := mailConnection(ctx, c.SMTP, c.SMTPSecurity == "tls")
	if err != nil {
		return err
	}
	defer closeConnection()
	host, _, _ := net.SplitHostPort(c.SMTP)
	client, err := smtp.NewClient(conn, host)
	if err != nil {
		return err
	}
	defer client.Close()
	if c.SMTPSecurity == "starttls" {
		if err := client.StartTLS(tlsConfig(c.SMTP)); err != nil {
			return err
		}
	}
	if c.SMTPUsername != "" {
		if err := client.Auth(smtp.PlainAuth("", c.SMTPUsername, c.SMTPPassword, host)); err != nil {
			return err
		}
	}
	if err := client.Mail(c.From); err != nil {
		return err
	}
	if err := client.Rcpt(reply.To); err != nil {
		return err
	}
	data, err := client.Data()
	if err != nil {
		return err
	}
	if _, err := data.Write(wire); err != nil {
		return err
	}
	if err := data.Close(); err != nil {
		var status *textproto.Error
		if errors.As(err, &status) && status.Code >= 400 && status.Code < 600 {
			return err
		}
		return ErrDeliveryUncertain
	}
	return nil
}

func encodeReply(from string, reply Reply) ([]byte, error) {
	if _, _, ok := Address(from); !ok {
		return nil, errors.New("invalid SMTP sender")
	}
	if _, _, ok := Address(reply.To); !ok || !messageIDPattern.MatchString(reply.ID) {
		return nil, errors.New("invalid SMTP reply")
	}
	var wire bytes.Buffer
	fmt.Fprintf(&wire, "From: %s\r\nTo: %s\r\nSubject: %s\r\nDate: %s\r\nMessage-ID: %s\r\nAuto-Submitted: auto-replied\r\nMIME-Version: 1.0\r\n",
		(&mail.Address{Address: from}).String(), (&mail.Address{Address: reply.To}).String(), encodeSubject(reply.Subject),
		reply.Date.UTC().Format(time.RFC1123Z), reply.ID)
	if messageIDPattern.MatchString(reply.InReplyTo) {
		fmt.Fprintf(&wire, "In-Reply-To: %s\r\nReferences: %s\r\n", reply.InReplyTo, reply.InReplyTo)
	}
	if len(reply.Files) == 0 {
		wire.WriteString("Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n")
		if err := writeReplyText(&wire, reply.Text); err != nil {
			return nil, err
		}
		return wire.Bytes(), nil
	}
	parts := multipart.NewWriter(&wire)
	fmt.Fprintf(&wire, "Content-Type: multipart/mixed; boundary=%q\r\n\r\n", parts.Boundary())
	body, err := parts.CreatePart(textproto.MIMEHeader{
		"Content-Type": {"text/plain; charset=UTF-8"}, "Content-Transfer-Encoding": {"quoted-printable"},
	})
	if err != nil {
		return nil, err
	}
	if err := writeReplyText(body, reply.Text); err != nil {
		return nil, err
	}
	for _, file := range reply.Files {
		part, err := parts.CreatePart(textproto.MIMEHeader{
			"Content-Type": {"application/octet-stream"}, "Content-Transfer-Encoding": {"base64"},
			"Content-Disposition": {mime.FormatMediaType("attachment", map[string]string{"filename": attachmentName(file.Name)})},
		})
		if err != nil {
			return nil, err
		}
		// 57 bytes encode to one 76-character MIME line.
		for offset := 0; offset < len(file.Data); offset += 57 {
			encoded := base64.StdEncoding.EncodeToString(file.Data[offset:min(offset+57, len(file.Data))])
			if _, err := io.WriteString(part, encoded+"\r\n"); err != nil {
				return nil, err
			}
		}
	}
	if err := parts.Close(); err != nil {
		return nil, err
	}
	return wire.Bytes(), nil
}

func encodeSubject(subject string) string {
	subject = strings.Map(func(r rune) rune {
		if r < 32 || r == 127 {
			return ' '
		}
		return r
	}, subject)
	value := mime.QEncoding.Encode("UTF-8", truncateUTF8(strings.Join(strings.Fields(subject), " "), 240))
	if strings.HasPrefix(value, "=?UTF-8?") {
		value = strings.ReplaceAll(value, "?= =?UTF-8?", "?=\r\n =?UTF-8?")
	}
	return value
}

func writeReplyText(w io.Writer, text string) error {
	encoder := quotedprintable.NewWriter(w)
	if _, err := io.WriteString(encoder, text); err != nil {
		return err
	}
	return encoder.Close()
}
