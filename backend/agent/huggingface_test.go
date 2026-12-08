package agent

import (
	"net/http"
)

type datasetRoundTripper func(*http.Request) (*http.Response, error)

func (run datasetRoundTripper) RoundTrip(request *http.Request) (*http.Response, error) {
	return run(request)
}
