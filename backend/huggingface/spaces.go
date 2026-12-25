package huggingface

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strings"

	"github.com/lklehnert/zentrale/netguard"
)

var spaceEventID = regexp.MustCompile(`^[a-zA-Z0-9_-]{1,128}$`)

func SpaceTarget(address, endpoint string) (string, string, error) {
	dest, err := netguard.Resolve("space", address, endpoint)
	return dest.URL, dest.Path, err
}

// RewriteInSpace invokes a Gradio endpoint with one text input and takes its
// first text output. No browser session, file uploads or automatic retries.
func (service *Service) RewriteInSpace(ctx context.Context, address, endpoint, input, accountName string) (string, error) {
	var output string
	err := service.predictText(ctx, address, endpoint, input, accountName, &output)
	if err == nil && strings.TrimSpace(output) == "" {
		err = errors.New("the Gradio endpoint must return text as its first output")
	}
	return output, err
}

func (service *Service) RewriteBatchInSpace(ctx context.Context, address, endpoint string, input []string, accountName string) ([]string, error) {
	var output []string
	err := service.predictText(ctx, address, endpoint, input, accountName, &output)
	return output, err
}

func (service *Service) predictText(ctx context.Context, address, endpoint string, input any, accountName string, output any) error {
	address, endpoint, err := SpaceTarget(address, endpoint)
	if err != nil {
		return err
	}
	var token string
	var release func()
	if accountName != "" {
		ctx, token, release, err = service.beginRequestFor(ctx, accountName)
		if err != nil {
			return err
		}
	} else {
		service.mu.Lock()
		if service.closed {
			service.mu.Unlock()
			return errors.New("Hugging Face connection service is closed")
		}
		ctx, release = service.requestContext(ctx)
		service.mu.Unlock()
	}
	defer release()

	address += "/gradio_api/call/" + endpoint
	payload, err := json.Marshal(map[string][]any{"data": {input}})
	if err != nil {
		return err
	}
	response, err := service.callSpace(ctx, http.MethodPost, address, token, bytes.NewReader(payload))
	if err != nil {
		return err
	}
	var receipt struct {
		EventID string `json:"event_id"`
	}
	err = decodeResponse(response.Body, &receipt, 16*1024)
	response.Body.Close()
	if err != nil || !spaceEventID.MatchString(receipt.EventID) {
		return errors.New("the Gradio Space did not return a valid event ID")
	}
	response, err = service.callSpace(ctx, http.MethodGet, address+"/"+receipt.EventID, token, nil)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	responseData, err := netguard.ReadStream[json.RawMessage](response.Body, "gradio", 128<<10, 2<<20)
	if ctx.Err() != nil {
		return ctx.Err()
	}
	if err != nil {
		return err
	}
	encoded, err := netguard.FilterResult(responseData.Result, token, false)
	if err != nil {
		return err
	}
	if json.Unmarshal(encoded, output) != nil {
		return errors.New("the Gradio endpoint returned an incompatible text result")
	}
	return nil
}

func (service *Service) callSpace(ctx context.Context, method, address, token string, body io.Reader) (*http.Response, error) {
	request, err := http.NewRequestWithContext(ctx, method, address, body)
	if err != nil {
		return nil, errors.New("invalid Gradio Space request")
	}
	if method == http.MethodPost {
		request.Header.Set("Content-Type", "application/json")
		request.Header.Set("Accept", "application/json")
	} else {
		request.Header.Set("Accept", "text/event-stream")
	}
	if token != "" {
		request.Header.Set("Authorization", "Bearer "+token)
	}
	response, err := service.spaceClient.Do(request)
	if err != nil {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		return nil, errors.New("could not connect to the Hugging Face Space")
	}
	if response.StatusCode != http.StatusOK {
		response.Body.Close()
		return nil, fmt.Errorf("Gradio Space returned HTTP %d; check the endpoint, access and ZeroGPU quota", response.StatusCode)
	}
	return response, nil
}
