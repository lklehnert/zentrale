package providers

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"sort"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

const maximumCatalogBytes = 16 * 1024 * 1024

func (client *HTTPClient) List(ctx context.Context, provider domain.Provider) ([]domain.LanguageModel, error) {
	if UsesChatBridge(provider.Kind) {
		if err := Validate(&provider); err != nil {
			return nil, err
		}
	}
	models := make(map[string]domain.LanguageModel)
	page, err := catalog(provider, nil)
	if err != nil {
		return nil, err
	}
	seen := map[string]bool{}
	for page.Next != "" {
		endpoint := page.Next + url.QueryEscape(page.Cursor)
		if len(seen) >= 100 || seen[endpoint] {
			return nil, errors.New("model catalog exceeded its pagination limit")
		}
		seen[endpoint] = true
		raw, err := client.catalogPage(ctx, provider, endpoint)
		if err != nil {
			return nil, err
		}
		page, err = catalog(provider, raw)
		if err != nil {
			return nil, err
		}
		for _, model := range page.Models {
			models[model.ID] = model
		}
	}

	result := make([]domain.LanguageModel, 0, len(models))

	for _, model := range models {
		result = append(result, model)
	}

	sort.Slice(result, func(left, right int) bool {
		if result[left].Name == result[right].Name {
			return result[left].ID < result[right].ID
		}
		return result[left].Name < result[right].Name
	})

	if len(result) == 0 {
		return nil, errors.New("provider returned no language models")
	}

	return result, nil
}

func (client *HTTPClient) catalogPage(
	ctx context.Context,
	provider domain.Provider,
	endpoint string,
) ([]byte, error) {
	address := strings.TrimRight(provider.BaseURL, "/") + endpoint
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, address, nil)
	if err != nil {
		return nil, err
	}

	applyAccountHeaders(request.Header, provider, "", provider.Kind == "anthropic")

	// Keep the inference client's network policy, bound each discovery
	// request and never forward account credentials on redirects.
	direct := *client.httpForProvider(provider)
	if direct.Timeout == 0 || direct.Timeout > 30*time.Second {
		direct.Timeout = 30 * time.Second
	}
	direct.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	response, err := direct.Do(request)
	if err != nil {
		return nil, err
	}
	defer response.Body.Close()

	if response.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("model discovery returned HTTP %d", response.StatusCode)
	}

	encoded, err := io.ReadAll(io.LimitReader(response.Body, maximumCatalogBytes+1))
	if err != nil {
		return nil, err
	}

	if len(encoded) > maximumCatalogBytes {
		return nil, errors.New("model catalog is too large")
	}

	return encoded, nil
}
