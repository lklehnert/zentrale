package hosted

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"strings"
	"time"

	modal "github.com/modal-labs/modal-client/go"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/netguard"
)

func modalAPIToken(credential string) (id, secret string, ok bool) {
	id, secret, found := strings.Cut(strings.TrimSpace(credential), ".")
	return id, secret, found && strings.HasPrefix(id, "ak-") && len(id) > 3 && slug(id) &&
		strings.HasPrefix(secret, "as-") && len(secret) > 3 && slug(secret) && !strings.ContainsAny(id+secret, ".")
}

func runModalFunction(ctx context.Context, provider domain.Provider, input map[string]any) (json.RawMessage, error) {
	dest, err := netguard.Resolve("endpoint", "modal", provider.BaseURL)
	if err != nil || dest.Function == "" {
		return nil, errors.New("invalid Modal API connection")
	}
	environment, app, function := dest.Environment, dest.App, dest.Function
	client, err := newModalAPIClient(provider.Credential, environment)
	if err != nil {
		return nil, err
	}
	defer client.Close()
	remoteFunction, err := client.Functions.FromName(ctx, app, function, &modal.FunctionFromNameParams{Environment: environment})
	if err != nil {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		return nil, errors.New("could not find the deployed Modal Function; check the API token, environment and names")
	}
	// Modal cancels synchronous invocations after the caller disconnects.
	value, err := remoteFunction.Remote(ctx, []any{input}, nil)
	if err != nil {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		return nil, errors.New("the Modal Function call failed; check its arguments and logs")
	}
	value, err = modalJSON(value)
	if err != nil {
		return nil, err
	}
	encoded, err := json.Marshal(value)
	if err != nil || len(encoded) > maxResponse {
		return nil, errors.New("invalid or oversized Modal inference response")
	}
	return encoded, nil
}

func newModalAPIClient(credential, environment string) (*modal.Client, error) {
	id, secret, ok := modalAPIToken(credential)
	if !ok {
		return nil, errors.New("invalid Modal API token pair")
	}
	maxThrottleWait := time.Duration(0)
	client, err := modal.NewClientWithOptions(&modal.ClientParams{
		TokenID: id, TokenSecret: secret, Environment: environment,
		Logger:          slog.New(slog.NewTextHandler(io.Discard, nil)),
		MaxThrottleWait: &maxThrottleWait,
		GRPCUnaryInterceptors: []grpc.UnaryClientInterceptor{
			func(ctx context.Context, method string, req, reply any, conn *grpc.ClientConn, invoke grpc.UnaryInvoker, options ...grpc.CallOption) error {
				// Constrain the SDK's ambient control-plane configuration.
				switch conn.Target() {
				case "api.modal.com:443", "api.modal2.com:443", "api.modal.com", "api.modal2.com":
				default:
					return status.Error(codes.PermissionDenied, "unapproved Modal API address")
				}
				if strings.HasSuffix(method, "/FunctionRetryInputs") || strings.HasSuffix(method, "/AttemptRetry") {
					return status.Error(codes.FailedPrecondition, "retrying the approved inference would require fresh approval")
				}
				return invoke(ctx, method, req, reply, conn, options...)
			},
		},
	})
	if err != nil {
		return nil, errors.New("could not initialize the Modal API connection")
	}
	return client, nil
}

// CBOR decodes untyped dictionaries with arbitrary key types. Accept only
// text keys so the Modal result has the same JSON contract as a Web Function.
func modalJSON(value any) (any, error) {
	switch value := value.(type) {
	case map[any]any:
		output := make(map[string]any, len(value))
		for key, item := range value {
			name, ok := key.(string)
			if !ok {
				return nil, errors.New("the Modal Function must use text keys in its result")
			}
			converted, err := modalJSON(item)
			if err != nil {
				return nil, err
			}
			output[name] = converted
		}
		return output, nil
	case []any:
		for index, item := range value {
			converted, err := modalJSON(item)
			if err != nil {
				return nil, err
			}
			value[index] = converted
		}
	}
	return value, nil
}
