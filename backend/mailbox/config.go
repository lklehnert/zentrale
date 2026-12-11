// Package mailbox handles the mail transport and authentication boundary for short chats.
package mailbox

import (
	"errors"
	"net"
	"net/mail"
	"net/url"
	"regexp"
	"strconv"
	"strings"
)

const MaxFileBytes = 25 << 20
const maxMessageBytes = 36 << 20

var domainPattern = regexp.MustCompile(`^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$`)

// SenderDomain canonicalizes a DNS name. Allowlist entries match exactly.
func SenderDomain(s string) string {
	s = strings.ToLower(s)
	if len(s) > 253 || !strings.Contains(s, ".") {
		return ""
	}
	for label := range strings.SplitSeq(s, ".") {
		if !domainPattern.MatchString(label) {
			return ""
		}
	}
	return s
}

func Address(s string) (local, domain string, ok bool) {
	address, err := mail.ParseAddress(s)
	if err != nil || address.Name != "" || address.Address != s {
		return "", "", false
	}
	for _, c := range s {
		if c <= ' ' || c >= 127 || strings.ContainsRune(`"\<>(),;:[]`, c) {
			return "", "", false
		}
	}
	at := strings.LastIndexByte(s, '@')
	if at < 1 {
		return "", "", false
	}
	local, domain = s[:at], SenderDomain(s[at+1:])
	return local, domain, domain != ""
}

func (c Config) Validate() error {
	if c.Protocol != "imap" && c.Protocol != "pop3" && c.Protocol != "jmap" {
		return errors.New("select IMAP, POP3 or JMAP")
	}
	if c.Protocol == "jmap" {
		if _, err := httpsURL(c.Endpoint); err != nil {
			return errors.New("enter an HTTPS JMAP session URL")
		}
	} else if !hostPort(c.Endpoint) || c.Username == "" {
		return errors.New("enter the incoming server as host:port and a username")
	}
	if !hostPort(c.SMTP) || (c.SMTPSecurity != "tls" && c.SMTPSecurity != "starttls") {
		return errors.New("enter the SMTP server as host:port and select TLS or STARTTLS")
	}
	if _, _, ok := Address(c.From); !ok {
		return errors.New("enter a valid reply sender address")
	}
	if len(c.AuthService) > 253 || c.AuthService == "" || strings.ContainsAny(c.AuthService, " \t\r\n;()\"\\") {
		return errors.New("enter the trusted incoming authentication service ID")
	}
	if c.Password == "" || (c.SMTPUsername != "" && c.SMTPPassword == "") {
		return errors.New("enter the mailbox and SMTP credentials")
	}
	for _, field := range []string{c.Endpoint, c.Username, c.Password, c.Folder, c.SMTP, c.SMTPUsername, c.SMTPPassword} {
		if len(field) > 4096 || strings.ContainsAny(field, "\x00\r\n") {
			return errors.New("mailbox fields contain invalid characters or are too long")
		}
	}
	if c.Protocol == "pop3" && strings.ContainsAny(c.Username, " \t") {
		return errors.New("the POP3 username must not contain whitespace")
	}
	return nil
}

type Config struct {
	Protocol, Endpoint, Folder, Username, Password string
	AuthService                                    string
	SMTP, SMTPSecurity, SMTPUsername, SMTPPassword string
	From                                           string
}

func hostPort(s string) bool {
	host, port, err := net.SplitHostPort(s)
	n, numberErr := strconv.Atoi(port)
	return err == nil && host != "" && !strings.ContainsAny(host, " /?#@\t\r\n") && numberErr == nil && n > 0 && n <= 65535
}

func httpsURL(s string) (*url.URL, error) {
	u, err := url.Parse(s)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" || u.User != nil || u.Fragment != "" || u.Opaque != "" {
		return nil, errors.New("invalid HTTPS URL")
	}
	return u, nil
}
