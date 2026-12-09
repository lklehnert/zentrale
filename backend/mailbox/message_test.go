package mailbox

import (
	"bytes"
	"errors"
	"io"
	"mime"
	"mime/multipart"
	"net/mail"
	"strings"
	"testing"
	"time"
)

const testDKIM = "DKIM-Signature: v=1; d=example.org; s=test; b=12345678abc; bh=abc\r\n"
const testAuthResults = "Authentication-Results: mx.example.net;\r\n\tspf=pass (mail from checked) smtp.mailfrom=Alice@example.org;\r\n\tdkim=pass header.d=example.org header.s=test\r\n"

func TestMailAuthenticationRequiresBothAlignedResults(t *testing.T) {
	sender := "From: Alice <Alice@example.org>\r\n"
	mail := sender + testDKIM + testAuthResults + "Subject: Request\r\n\r\nHi"
	replacements := map[string]string{
		"valid":                        mail,
		"missing SPF":                  strings.Replace(mail, "spf=pass (mail from checked) smtp.mailfrom=Alice@example.org;", "", 1),
		"missing DKIM":                 strings.Replace(mail, ";\r\n\tdkim=pass header.d=example.org header.s=test", "", 1),
		"SPF failure":                  strings.Replace(mail, "spf=pass", "spf=fail", 1),
		"DKIM failure":                 strings.Replace(mail, "dkim=pass", "dkim=fail", 1),
		"SPF unaligned":                strings.Replace(mail, "smtp.mailfrom=Alice@example.org", "smtp.mailfrom=evil.example", 1),
		"DKIM unaligned":               strings.Replace(mail, "header.d=example.org", "header.d=evil.example", 1),
		"HELO only":                    strings.Replace(mail, "smtp.mailfrom", "smtp.helo", 1),
		"untrusted gateway":            strings.Replace(mail, "mx.example.net", "fake.example.net", 1),
		"ambiguous gateway":            testAuthResults + mail,
		"ambiguous sender":             sender + mail,
		"no DKIM signature":            strings.Replace(mail, testDKIM, "", 1),
		"partial DKIM signature":       strings.Replace(mail, "bh=abc", "bh=abc; l=0", 1),
		"SPF hidden in comment":        strings.Replace(mail, "spf=pass (mail from checked) smtp.mailfrom=Alice@example.org;", "(spf=pass smtp.mailfrom=Alice@example.org;)", 1),
		"auto reply":                   "Auto-Submitted: auto-replied\r\n" + mail,
		"valid with untrusted results": "Authentication-Results: foreign.example.net; dkim=fail\r\n" + mail,
		"valid with DKIM prefix":       strings.Replace(mail, "header.d=example.org", "header.b=12345678", 1),
		"copied DKIM prefix":           strings.Replace(testDKIM, "d=example.org", "d=other.example", 1) + strings.Replace(mail, "header.d=example.org", "header.b=12345678", 1),
	}
	for name, raw := range replacements {
		t.Run(name, func(t *testing.T) {
			parsed, err := Parse([]byte(raw), "mx.example.net", func(address string) bool { return address == "Alice@example.org" })
			if strings.HasPrefix(name, "valid") {
				if err != nil || parsed.Text != "Request\n\nHi" {
					t.Fatalf("valid message rejected: %+v %v", parsed, err)
				}
			} else if !errors.Is(err, ErrDiscard) {
				t.Fatalf("unverified message accepted: %+v %v", parsed, err)
			}
		})
	}
}

func TestMailMalformedSubjectUsesValidUTF8(t *testing.T) {
	raw := "From: alice@example.org\r\n" + testAuthResults + testDKIM +
		"Subject: " + strings.Repeat("\x80", 300) + " hello\r\n\r\nbody"
	msg, err := Parse([]byte(raw), "mx.example.net", func(string) bool { return true })
	if err != nil || !strings.HasSuffix(msg.Subject, "hello") || !strings.HasSuffix(msg.Text, "body") {
		t.Fatalf("unexpected result %q, %v", msg.Text, err)
	}
}

func TestMailMIMEAndReply(t *testing.T) {
	raw := "From: alice@example.org\r\nReply-To: other@example.net\r\n" + testAuthResults + testDKIM +
		"Message-ID: <incoming@example.org>\r\nSubject: =?UTF-8?Q?Gr=C3=BC=C3=9Fe?=\r\n" +
		"Content-Type: multipart/mixed; boundary=outer\r\n\r\n" +
		"--outer\r\nContent-Type: multipart/alternative; boundary=inner\r\n\r\n" +
		"--inner\r\nContent-Type: text/html\r\n\r\n<p>HTML fallback</p>\r\n" +
		"--inner\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n" +
		"Sch=F6n\r\n--inner--\r\n" +
		"--outer\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=demo.txt\r\n" +
		"Content-Transfer-Encoding: base64\r\n\r\nZmlsZQ==\r\n--outer--\r\n"
	msg, err := Parse([]byte(raw), "mx.example.net", func(string) bool { return true })
	if err != nil || msg.From != "alice@example.org" || msg.Text != "Grüße\n\nSchön" || len(msg.Files) != 1 || string(msg.Files[0].Data) != "file" {
		t.Fatalf("unexpected MIME parse: %+v, %v", msg, err)
	}
	for _, files := range [][]File{nil, msg.Files} {
		wire, err := encodeReply("chat@example.net", Reply{To: msg.From, Subject: "Re: " + msg.Subject, Text: "Fertig.",
			ID: "<reply@example.net>", InReplyTo: msg.ID, Date: time.Now(), Files: files})
		if err != nil {
			t.Fatal(err)
		}
		reply, err := mail.ReadMessage(bytes.NewReader(wire))
		if err != nil || reply.Header.Get("To") != "<alice@example.org>" || reply.Header.Get("In-Reply-To") != msg.ID ||
			reply.Header.Get("Auto-Submitted") != "auto-replied" {
			t.Fatalf("unexpected reply header: %v, %v", reply, err)
		}
		if len(files) == 0 {
			data, _ := io.ReadAll(reply.Body)
			if string(data) != "Fertig." {
				t.Fatalf("text-only reply lost body: %q", data)
			}
			continue
		}
		_, params, _ := mime.ParseMediaType(reply.Header.Get("Content-Type"))
		reader := multipart.NewReader(reply.Body, params["boundary"])
		first, err := reader.NextPart()
		if err != nil {
			t.Fatal(err)
		}
		body, _ := io.ReadAll(first)
		second, err := reader.NextPart()
		if err != nil || second.FileName() != "demo.txt" || string(body) != "Fertig." {
			t.Fatalf("unexpected multipart reply: %q, %v, %v", body, second, err)
		}
		data, _ := io.ReadAll(second)
		if strings.TrimSpace(string(data)) != "ZmlsZQ==" {
			t.Fatalf("unexpected attachment bytes: %q", data)
		}
	}
}
