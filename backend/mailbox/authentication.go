package mailbox

import (
	"net/mail"
	"strings"
)

// authenticatedSender accepts only the delivery gateway's RFC 8601 result.
// That gateway must strip incoming headers that claim its authserv-id and
// prevent delivery paths that bypass its checks (including mailbox imports).
func authenticatedSender(h mail.Header, authService string) string {
	if len(h["From"]) != 1 || len(h["Sender"]) > 0 || !personalMail(h) {
		return ""
	}
	from, err := mail.ParseAddress(h.Get("From"))
	if err != nil {
		return ""
	}
	_, domain, ok := Address(from.Address)
	if !ok {
		return ""
	}

	var trusted []string
	for _, field := range h["Authentication-Results"] {
		parts, valid := authResultParts(field)
		id := strings.Fields(parts[0])
		if len(id) == 0 || !strings.EqualFold(strings.Trim(id[0], `"`), authService) {
			continue
		}
		if trusted != nil || !valid || len(parts) < 2 || len(id) > 2 || (len(id) == 2 && id[1] != "1") {
			return ""
		}
		trusted = parts[1:]
	}

	spf, dkim := 0, false
	for _, part := range trusted {
		method, value, props, ok := authProperties(part)
		if !ok {
			return ""
		}
		switch method {
		case "spf", "spf/1":
			// A HELO result cannot stand in for SMTP MAIL FROM. Multiple
			// reports for MAIL FROM are ambiguous, even if one says pass.
			if props["smtp.mailfrom"] == "" && props["smtp.helo"] != "" {
				continue
			}
			if value != "pass" || mailFromDomain(props["smtp.mailfrom"]) != domain {
				return ""
			}
			spf++
		case "dkim", "dkim/1":
			if value == "pass" && matchingSignature(h["Dkim-Signature"], domain, props) {
				dkim = true
			}
		}
	}
	if spf != 1 || !dkim {
		return ""
	}
	return from.Address
}

func personalMail(h mail.Header) bool {
	for _, value := range h["Auto-Submitted"] {
		if !strings.EqualFold(strings.TrimSpace(value), "no") {
			return false
		}
	}
	switch strings.ToLower(strings.TrimSpace(h.Get("Precedence"))) {
	case "bulk", "list", "junk":
		return false
	}
	return h.Get("List-Id") == "" && !(len(h["Return-Path"]) > 0 && strings.TrimSpace(h.Get("Return-Path")) == "<>")
}

func mailFromDomain(value string) string {
	if !strings.Contains(value, "@") {
		return SenderDomain(value)
	}
	_, domain, _ := Address(value)
	return domain
}

// Match the gateway's DKIM result to the signing domain and an actual complete
// body signature. Some gateways report header.b and header.i without header.d.
func matchingSignature(headers []string, domain string, props map[string]string) bool {
	reported := props["header.d"]
	if reported != "" && SenderDomain(reported) != domain {
		return false
	}
	prefix, selector := props["header.b"], props["header.s"]
	if reported == "" && len(prefix) < 8 {
		return false
	}
	matches, uniquePrefix := 0, 0
	for _, h := range headers {
		tags := make(map[string]string)
		for part := range strings.SplitSeq(h, ";") {
			key, value, ok := strings.Cut(strings.TrimSpace(part), "=")
			if ok {
				tags[strings.TrimSpace(key)] = strings.Join(strings.Fields(value), "")
			}
		}
		if tags["s"] == "" || tags["b"] == "" ||
			(selector != "" && !strings.EqualFold(selector, tags["s"])) || !strings.HasPrefix(tags["b"], prefix) {
			continue
		}
		uniquePrefix++
		if SenderDomain(tags["d"]) != domain {
			continue
		}
		if _, partial := tags["l"]; partial {
			return false
		}
		matches++
	}
	return matches > 0 && (reported != "" || uniquePrefix == 1)
}

// Strip RFC comments and split result clauses outside quoted strings. A
// semicolon in a comment or quoted reason cannot introduce a result.
func authResultParts(field string) ([]string, bool) {
	var parts []string
	var part strings.Builder
	var depth int
	var quoted, escaped bool
	for _, c := range field {
		switch {
		case escaped:
			if depth == 0 {
				part.WriteRune(c)
			}
			escaped = false
		case (quoted || depth > 0) && c == '\\':
			if quoted {
				part.WriteRune(c)
			}
			escaped = true
		case depth > 0:
			switch c {
			case '(':
				depth++
			case ')':
				depth--
			}
		case c == '"':
			quoted = !quoted
			part.WriteRune(c)
		case !quoted && c == '(':
			depth++
			part.WriteByte(' ')
		case !quoted && c == ';':
			parts = append(parts, part.String())
			part.Reset()
		default:
			part.WriteRune(c)
		}
	}
	return append(parts, part.String()), depth == 0 && !quoted && !escaped
}

func authProperties(part string) (method, result string, props map[string]string, ok bool) {
	props = make(map[string]string)
	space := func(c rune) bool { return c == ' ' || c == '\t' }
	for strings.TrimSpace(part) != "" {
		part = strings.TrimSpace(part)
		key, rest, found := strings.Cut(part, "=")
		key = strings.ToLower(strings.TrimSpace(key))
		if !found || key == "" || strings.IndexFunc(key, space) >= 0 {
			return "", "", nil, false
		}
		rest = strings.TrimLeftFunc(rest, space)
		var value string
		if strings.HasPrefix(rest, `"`) {
			var word strings.Builder
			closed := false
			for i := 1; i < len(rest); i++ {
				if rest[i] == '"' {
					value, part, closed = word.String(), rest[i+1:], true
					break
				}
				if rest[i] == '\\' && i+1 < len(rest) {
					i++
				}
				word.WriteByte(rest[i])
			}
			if !closed || part != "" && !space(rune(part[0])) {
				return "", "", nil, false
			}
		} else if end := strings.IndexFunc(rest, space); end >= 0 {
			value, part = rest[:end], rest[end:]
		} else {
			value, part = rest, ""
		}
		if method == "" {
			method, result = key, strings.ToLower(value)
		} else {
			if _, duplicate := props[key]; duplicate {
				return "", "", nil, false
			}
			props[key] = value
		}
	}
	return method, result, props, method != "" && result != ""
}
