package agent

import (
	"net/http"
)

type turnTestTransport func(*http.Request) (*http.Response, error)

func (transport turnTestTransport) RoundTrip(request *http.Request) (*http.Response, error) {
	return transport(request)
}
