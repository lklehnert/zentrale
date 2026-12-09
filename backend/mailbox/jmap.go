package mailbox

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/yosida95/uritemplate/v3"
)

const jmapCore = "urn:ietf:params:jmap:core"
const jmapMail = "urn:ietf:params:jmap:mail"

type jmapClient struct {
	client      *http.Client
	config      Config
	origin, api *url.URL
	account     string
	download    *uritemplate.Template
}

func scanJMAP(ctx context.Context, c Config, visit Visit) error {
	origin, err := httpsURL(c.Endpoint)
	if err != nil {
		return err
	}
	client := jmapClient{config: c, origin: origin, client: &http.Client{
		Timeout: 45 * time.Second,
		CheckRedirect: func(request *http.Request, previous []*http.Request) error {
			if len(previous) >= 5 || request.URL.Scheme != "https" || request.URL.User != nil ||
				!strings.EqualFold(request.URL.Host, origin.Host) || request.Method != http.MethodGet {
				return http.ErrUseLastResponse
			}
			return nil
		},
	}}
	var session struct {
		APIURL, DownloadURL string
		PrimaryAccounts     map[string]string
	}
	if err := client.request(ctx, origin, nil, &session); err != nil {
		return err
	}
	client.api, err = client.sameOrigin(session.APIURL)
	if err != nil {
		return err
	}
	client.account = session.PrimaryAccounts[jmapMail]
	if client.account == "" || session.DownloadURL == "" {
		return errors.New("JMAP session has no primary mail account or download URL")
	}
	client.download, err = uritemplate.New(session.DownloadURL)
	if err != nil {
		return errors.New("invalid JMAP download URL template")
	}
	var folders struct {
		List []struct{ ID, Name, Role string }
	}
	if err := client.call(ctx, "Mailbox/get", map[string]any{"properties": []string{"id", "name", "role"}}, &folders); err != nil {
		return err
	}
	folder := ""
	for _, row := range folders.List {
		if (c.Folder == "" && row.Role == "inbox") || (c.Folder != "" && (row.Name == c.Folder || row.ID == c.Folder)) {
			if folder != "" {
				return errors.New("ambiguous JMAP mailbox name; use its ID")
			}
			folder = row.ID
		}
	}
	if folder == "" {
		return errors.New("JMAP mailbox unavailable")
	}
	for position := 0; ; {
		var page struct {
			IDs      []string
			Position int
		}
		if err := client.call(ctx, "Email/query", map[string]any{
			"filter": map[string]string{"inMailbox": folder}, "position": position, "limit": 100,
			"sort": []map[string]any{{"property": "receivedAt", "isAscending": true}},
		}, &page); err != nil {
			return err
		}
		if len(page.IDs) == 0 || page.Position < position {
			return nil
		}
		for _, id := range page.IDs {
			more, err := visit(client.account+":"+id, func() ([]byte, error) { return client.email(ctx, id) })
			if err != nil || !more {
				return err
			}
		}
		position = page.Position + len(page.IDs)
	}
}

func (c *jmapClient) email(ctx context.Context, id string) ([]byte, error) {
	var found struct {
		List []struct {
			ID, BlobID string
			Size       int64
		}
	}
	if err := c.call(ctx, "Email/get", map[string]any{"ids": []string{id}, "properties": []string{"id", "blobId", "size"}}, &found); err != nil {
		return nil, err
	}
	if len(found.List) != 1 || found.List[0].ID != id || found.List[0].BlobID == "" || found.List[0].Size > maxMessageBytes {
		return nil, ErrDiscard
	}
	download, err := c.download.Expand(uritemplate.Values{
		"accountId": uritemplate.String(c.account), "blobId": uritemplate.String(found.List[0].BlobID),
		"name": uritemplate.String("message.eml"), "type": uritemplate.String("message/rfc822"),
	})
	if err != nil {
		return nil, errors.New("could not expand JMAP download URL")
	}
	endpoint, err := c.sameOrigin(download)
	if err != nil {
		return nil, err
	}
	var raw []byte
	err = c.request(ctx, endpoint, nil, &raw)
	return raw, err
}

func (c *jmapClient) sameOrigin(address string) (*url.URL, error) {
	u, err := httpsURL(address)
	if err != nil || !strings.EqualFold(u.Host, c.origin.Host) {
		return nil, errors.New("JMAP endpoints must share the session URL origin")
	}
	return u, nil
}

func (c *jmapClient) call(ctx context.Context, method string, args map[string]any, out any) error {
	args["accountId"] = c.account
	body, err := json.Marshal(map[string]any{"using": []string{jmapCore, jmapMail}, "methodCalls": [][]any{{method, args, "0"}}})
	if err != nil {
		return err
	}
	var result struct{ MethodResponses [][]json.RawMessage }
	if err := c.request(ctx, c.api, body, &result); err != nil {
		return err
	}
	if len(result.MethodResponses) != 1 || len(result.MethodResponses[0]) != 3 ||
		string(result.MethodResponses[0][0]) != `"`+method+`"` || string(result.MethodResponses[0][2]) != `"0"` {
		return errors.New("JMAP method failed: " + method)
	}
	return json.Unmarshal(result.MethodResponses[0][1], out)
}

func (c *jmapClient) request(ctx context.Context, endpoint *url.URL, body []byte, out any) error {
	method := http.MethodGet
	if body != nil {
		method = http.MethodPost
	}
	req, err := http.NewRequestWithContext(ctx, method, endpoint.String(), bytes.NewReader(body))
	if err != nil {
		return err
	}
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if c.config.Username == "" {
		req.Header.Set("Authorization", "Bearer "+c.config.Password)
	} else {
		req.SetBasicAuth(c.config.Username, c.config.Password)
	}
	response, err := c.client.Do(req)
	if err != nil {
		return errors.New("JMAP connection failed")
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		if _, ok := out.(*[]byte); ok && response.StatusCode == http.StatusNotFound {
			return ErrDiscard
		}
		return errors.New("JMAP returned HTTP " + response.Status)
	}
	if raw, ok := out.(*[]byte); ok {
		*raw, err = readMessage(response.Body)
		return err
	}
	const maxJSON = 2 << 20
	encoded, err := io.ReadAll(io.LimitReader(response.Body, maxJSON+1))
	if err != nil || len(encoded) > maxJSON {
		return errors.New("invalid or oversized JMAP response")
	}
	return json.Unmarshal(encoded, out)
}
