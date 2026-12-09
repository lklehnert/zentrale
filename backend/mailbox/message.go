package mailbox

import (
	"bytes"
	"encoding/base64"
	"errors"
	"io"
	"mime"
	"mime/multipart"
	"mime/quotedprintable"
	"net/mail"
	"net/textproto"
	"regexp"
	"strings"
	"unicode/utf8"

	"golang.org/x/net/html"
	"golang.org/x/net/html/charset"
)

var ErrDiscard = errors.New("message discarded")

const maxTextBytes = 64 << 10
const maxFiles = 30

var wordDecoder = mime.WordDecoder{CharsetReader: func(label string, r io.Reader) (io.Reader, error) {
	return charset.NewReaderLabel(label, r)
}}
var messageIDPattern = regexp.MustCompile(`^<[!-;=?-~]+@[!-;=?-~]+>$`)

type File struct {
	Name string
	Data []byte
}

type Message struct {
	From, Subject, ID, Text string
	Files                   []File
}

// Parse checks mail authenticity before decoding any MIME parts.
func Parse(raw []byte, authService string, allow func(address string) bool) (Message, error) {
	var result Message
	if len(raw) > maxMessageBytes {
		return result, ErrDiscard
	}
	const maxHeaderBytes = 256 << 10
	if len(raw) > maxHeaderBytes+4 {
		head := raw[:maxHeaderBytes+4]
		if !bytes.Contains(head, []byte("\r\n\r\n")) && !bytes.Contains(head, []byte("\n\n")) {
			return result, ErrDiscard
		}
	}

	msg, err := mail.ReadMessage(bytes.NewReader(raw))
	if err != nil {
		return result, ErrDiscard
	}
	result.From = authenticatedSender(msg.Header, authService)
	if result.From == "" || !allow(result.From) {
		return Message{}, ErrDiscard
	}
	if subject, err := wordDecoder.DecodeHeader(msg.Header.Get("Subject")); err == nil {
		result.Subject = truncateUTF8(strings.Join(strings.Fields(subject), " "), 240)
	}
	if id := strings.TrimSpace(msg.Header.Get("Message-Id")); len(id) <= 255 && messageIDPattern.MatchString(id) {
		result.ID = id
	}
	parts := mimeParts{}
	text, err := parts.read(textproto.MIMEHeader(msg.Header), msg.Body, 0)
	if err != nil {
		return Message{}, ErrDiscard
	}
	result.Files = parts.files
	result.Text = truncateUTF8(strings.TrimSpace(text.body), maxTextBytes)
	if result.Subject != "" {
		result.Text = strings.TrimSpace(result.Subject + "\n\n" + result.Text)
	}
	if result.Text == "" && len(result.Files) == 0 {
		return Message{}, ErrDiscard
	}
	return result, nil
}

type mimeParts struct {
	files        []File
	bytes, count int
}

type mailBody struct {
	body  string
	plain bool
}

func (p *mimeParts) read(h textproto.MIMEHeader, r io.Reader, depth int) (mailBody, error) {
	p.count++
	if depth > 12 || p.count > 200 {
		return mailBody{}, ErrDiscard
	}
	kind, params := "text/plain", map[string]string(nil)
	if contentType := h.Get("Content-Type"); contentType != "" {
		var err error
		kind, params, err = mime.ParseMediaType(contentType)
		if err != nil {
			return mailBody{}, err
		}
	}
	encoding := strings.ToLower(strings.TrimSpace(h.Get("Content-Transfer-Encoding")))
	switch encoding {
	case "base64":
		r = base64.NewDecoder(base64.StdEncoding, r)
	case "quoted-printable":
		r = quotedprintable.NewReader(r)
	case "", "7bit", "8bit", "binary":
	default:
		return mailBody{}, ErrDiscard
	}
	if strings.HasPrefix(kind, "multipart/") {
		reader := multipart.NewReader(r, params["boundary"])
		var selected mailBody
		for {
			part, err := reader.NextRawPart()
			if err == io.EOF {
				return selected, nil
			}
			if err != nil {
				return mailBody{}, err
			}
			body, err := p.read(part.Header, part, depth+1)
			if err != nil {
				return mailBody{}, err
			}
			if kind == "multipart/alternative" {
				if body.body != "" && (selected.body == "" || body.plain && !selected.plain) {
					selected = body
				}
			} else if body.body != "" && selected.body == "" {
				selected = body
			}
		}
	}
	disposition, attributes, _ := mime.ParseMediaType(h.Get("Content-Disposition"))
	name := attributes["filename"]
	if name == "" {
		name = params["name"]
	}
	if name != "" || disposition == "attachment" || kind != "text/plain" && kind != "text/html" {
		if len(p.files) >= maxFiles {
			return mailBody{}, ErrDiscard
		}
		data, err := io.ReadAll(io.LimitReader(r, int64(MaxFileBytes-p.bytes+1)))
		if err != nil || len(data) > MaxFileBytes-p.bytes {
			return mailBody{}, ErrDiscard
		}
		p.bytes += len(data)
		p.files = append(p.files, File{Name: attachmentName(name), Data: data})
		return mailBody{}, nil
	}
	if label := params["charset"]; label != "" && !strings.EqualFold(label, "utf-8") && !strings.EqualFold(label, "us-ascii") {
		var err error
		r, err = charset.NewReaderLabel(label, r)
		if err != nil {
			return mailBody{}, err
		}
	}
	data, err := io.ReadAll(io.LimitReader(r, maxTextBytes*4))
	if err != nil {
		return mailBody{}, err
	}
	if kind == "text/html" {
		return mailBody{body: htmlText(data)}, nil
	}
	return mailBody{body: strings.ToValidUTF8(string(data), "\uFFFD"), plain: true}, nil
}

func attachmentName(name string) string {
	if decoded, err := wordDecoder.DecodeHeader(name); err == nil {
		name = decoded
	}
	name = strings.Map(func(r rune) rune {
		if r < 32 || r == 127 || r == '/' || r == '\\' {
			return '_'
		}
		return r
	}, name)
	name = truncateUTF8(strings.TrimSpace(name), 240)
	if name == "" || name == "." || name == ".." {
		return "attachment"
	}
	return name
}

func htmlText(data []byte) string {
	z := html.NewTokenizer(bytes.NewReader(data))
	var text strings.Builder
	var hidden []string
	for text.Len() < maxTextBytes {
		token := z.Next()
		switch token {
		case html.ErrorToken:
			return strings.TrimSpace(text.String())
		case html.StartTagToken, html.EndTagToken, html.SelfClosingTagToken:
			tag, _ := z.TagName()
			switch string(tag) {
			case "head", "script", "style", "template":
				if token == html.StartTagToken {
					hidden = append(hidden, string(tag))
				} else if token == html.EndTagToken && len(hidden) > 0 && hidden[len(hidden)-1] == string(tag) {
					hidden = hidden[:len(hidden)-1]
				}
			case "p", "div", "br", "li", "blockquote", "tr", "h1", "h2", "h3":
				if len(hidden) == 0 {
					text.WriteByte('\n')
				}
			}
		case html.TextToken:
			if len(hidden) == 0 {
				text.Write(z.Text())
			}
		}
	}
	return text.String()
}

func truncateUTF8(s string, limit int) string {
	s = strings.ToValidUTF8(s, "\uFFFD")
	if len(s) <= limit {
		return s
	}
	for !utf8.RuneStart(s[limit]) {
		limit--
	}
	return s[:limit]
}
