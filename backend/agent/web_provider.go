package agent

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/netip"
	"net/url"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/netguard"
	"github.com/lklehnert/zentrale/providers"
	"golang.org/x/net/idna"
)

var parallelClient = func() *http.Client {
	client := netguard.HTTPClient(false)
	// Extract can spend up to 20 seconds loading the page before responding.
	client.Transport.(*http.Transport).ResponseHeaderTimeout = 45 * time.Second
	client.Timeout = 60 * time.Second
	return client
}()

type webPage struct {
	Source    string   `json:"source"`
	URL       string   `json:"url"`
	Text      string   `json:"text"`
	Links     []string `json:"links,omitempty"`
	Truncated bool     `json:"truncated,omitempty"`
}

// Only tool arguments are sent to the configured web service. Never retry
// an explicit choice on another service or by fetching the page directly.
func (cfg webConfig) call(ctx context.Context, tool string, args map[string]any) (any, error) {
	ctx, cancel := context.WithTimeout(ctx, 75*time.Second)
	defer cancel()
	switch tool {
	case "web_search":
		query, exact := stringArg(args, "query"), boolArg(args, "exact")
		if cfg.Provider == "auto" {
			return searchPublicWeb(ctx, chatWebClient, query, exact)
		}
		return searchWeb(ctx, parallelClient, query, exact, cfg)
	case "web_read":
		address := stringArg(args, "url")
		if cfg.Provider == "auto" {
			return fetchChatWeb(ctx, address)
		}
		public, err := researchURL(address)
		if err != nil {
			return nil, err
		}
		switch cfg.Provider {
		case "parallel":
			return parallelRead(ctx, parallelClient, cfg.ParallelKey, public)
		case "tinfoil":
			return tinfoilRead(ctx, cfg.TinfoilKey, public)
		}
	}
	return nil, errors.New("unsupported web tool or provider")
}

// Do not resolve the target locally. A local DNS lookup would disclose
// the requested site even when the user chose enclave-mediated retrieval.
func researchURL(raw string) (string, error) {
	u, err := url.Parse(raw)
	if err != nil || validateChatWebURL(u) != nil || strings.ContainsAny(raw, "\\\r\n\t") {
		return "", errors.New("a public HTTP(S) URL on a standard port is required")
	}
	host := strings.TrimSuffix(strings.ToLower(u.Hostname()), ".")
	if ip, err := netip.ParseAddr(host); err == nil {
		if !netguard.PublicAddress(ip) {
			return "", errors.New("private web addresses are not allowed")
		}
	} else {
		name, err := idna.Lookup.ToASCII(host)
		if err != nil || !searchDomainPattern.MatchString(name) || len(name) > 253 {
			return "", errors.New("a public domain name is required")
		}
		for _, suffix := range []string{"localhost", "local", "internal", "home.arpa", "onion", "lan"} {
			if inSearchDomain(name, suffix) {
				return "", errors.New("private web addresses are not allowed")
			}
		}
	}
	u.Fragment, u.RawFragment = "", ""
	return u.String(), nil
}

func webText(text string, limit int) string {
	text = strings.TrimSpace(text)
	if len(text) <= limit {
		return text
	}
	return strings.ToValidUTF8(text[:limit], "")
}

type parallelResult struct {
	Title, URL string
	Excerpts   []string
	Content    string `json:"full_content"`
	Links      []string
}

func parallelRequest(ctx context.Context, client *http.Client, key, operation string, body map[string]any) ([]parallelResult, error) {
	if key == "" || operation != "search" && operation != "extract" {
		return nil, errors.New("invalid Parallel web request")
	}
	data, err := json.Marshal(body)
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, "https://eu.parallel.ai/v1/"+operation, bytes.NewReader(data))
	if err != nil {
		return nil, err
	}
	req.Header.Set("x-api-key", key)
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")
	direct := *client
	direct.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	res, err := direct.Do(req)
	if err != nil {
		return nil, errors.New("Parallel EU is unavailable")
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("Parallel EU returned HTTP %d", res.StatusCode)
	}
	const limit = 2 << 20
	data, err = io.ReadAll(io.LimitReader(res.Body, limit+1))
	var payload struct {
		Results []parallelResult
		Errors  []json.RawMessage
	}
	if err != nil || len(data) > limit || json.Unmarshal(data, &payload) != nil || payload.Results == nil || len(payload.Errors) != 0 {
		return nil, errors.New("invalid or unsuccessful Parallel EU response")
	}
	return payload.Results, nil
}

func parallelSearch(key string) func(context.Context, *http.Client, string) ([]webSearchResult, error) {
	return func(ctx context.Context, client *http.Client, query string) ([]webSearchResult, error) {
		results, err := parallelRequest(ctx, client, key, "search", map[string]any{
			"mode": "basic", "search_queries": []string{query}, "max_chars_total": 10000,
			"advanced_settings": map[string]any{"max_results": 10},
		})
		if err != nil {
			return nil, err
		}
		items := make([]webSearchResult, 0, len(results))
		for _, item := range results {
			items = append(items, webSearchResult{Title: item.Title, URL: item.URL, Description: strings.Join(item.Excerpts, "\n")})
		}
		return items, nil
	}
}

func parallelRead(ctx context.Context, client *http.Client, key, address string) (webPage, error) {
	results, err := parallelRequest(ctx, client, key, "extract", map[string]any{
		"mode": "fast", "urls": []string{address},
		"advanced_settings": map[string]any{"full_content": map[string]int{"max_chars_per_result": maxChatTextBytes + 1}, "links": true},
	})
	if err != nil {
		return webPage{}, err
	}
	if len(results) != 1 || results[0].URL != address || strings.TrimSpace(results[0].Content) == "" {
		return webPage{}, errors.New("Parallel returned no readable content for this URL")
	}
	item := results[0]
	page := webPage{Source: "Parallel", URL: address, Text: webText(item.Content, maxChatTextBytes), Truncated: len(item.Content) > maxChatTextBytes}
	budget := 8192
	for _, raw := range item.Links {
		if link, err := researchURL(raw); err == nil && len(link) <= budget {
			page.Links = append(page.Links, link)
			budget -= len(link)
			if len(page.Links) == 32 {
				break
			}
		}
	}
	return page, nil
}

func tinfoilSearch(key string) func(context.Context, *http.Client, string) ([]webSearchResult, error) {
	return func(ctx context.Context, _ *http.Client, query string) ([]webSearchResult, error) {
		if utf8.RuneCountInString(query) > 400 {
			return nil, errors.New("Tinfoil search requires at most 400 characters")
		}
		results, err := providers.TinfoilWeb(ctx, key, "search", map[string]any{"query": query, "max_results": 10, "max_content_chars": 1000, "content_mode": "highlights"})
		if err != nil {
			return nil, err
		}
		items := make([]webSearchResult, 0, len(results))
		for _, item := range results {
			items = append(items, webSearchResult{Title: item.Title, URL: item.URL, Description: item.Content})
		}
		return items, nil
	}
}

func tinfoilRead(ctx context.Context, key, address string) (webPage, error) {
	items, err := providers.TinfoilWeb(ctx, key, "fetch", map[string]any{"urls": []string{address}, "max_content_chars": 50000})
	if err != nil {
		return webPage{}, err
	}
	if len(items) != 1 || items[0].URL != address || strings.TrimSpace(items[0].Content) == "" {
		return webPage{}, errors.New("Tinfoil returned no checked page for this URL")
	}
	item := items[0]
	return webPage{Source: "Tinfoil", URL: address, Text: webText(item.Content, maxChatTextBytes), Truncated: item.Truncated || len(item.Content) > maxChatTextBytes}, nil
}
