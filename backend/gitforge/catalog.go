package gitforge

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
char *zentrale_git(_GoString_,_GoString_,_GoString_,_GoString_,_GoString_,unsigned int,_GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

type step[T any] struct {
	Path, Error string
	Body        json.RawMessage
	Items       []T
	Item        T
}

// The engine only sees public account details. The transport owns the
// credentials and applies the same origin and response limits on every page.
func plan[T any](a domain.GitConnection, op, ref, input string, page int, response json.RawMessage) (step[T], error) {
	raw := C.zentrale_git(a.Kind, a.UserName, op, ref, input, C.uint(page), string(response))
	defer C.zentrale_free(raw)
	var part step[T]
	err := json.Unmarshal([]byte(C.GoString(raw)), &part)
	if err == nil && part.Error != "" {
		err = errors.New(part.Error)
	}
	return part, err
}

func fetch[T any](ctx context.Context, c *Client, a account, op, ref string, input any) (step[T], error) {
	var result step[T]
	var data []byte
	var err error
	if input != nil {
		data, err = json.Marshal(input)
		if err != nil {
			return result, err
		}
	}
	var response json.RawMessage
	for page := 0; ; page++ {
		part, err := plan[T](a.Public, op, ref, string(data), page, response)
		if err != nil {
			return step[T]{}, err
		}
		result.Items = append(result.Items, part.Items...)
		if part.Path == "" {
			result.Item = part.Item
			return result, nil
		}
		url := c.apiRoot(a) + part.Path
		if op == "delete-key" {
			return result, c.accountRequest(ctx, a, "DELETE", url, nil, false, nil)
		}
		method := "GET"
		var body any
		if part.Body != nil {
			method, body = "POST", part.Body
		}
		response = nil
		if err := c.accountRequest(ctx, a, method, url, body, false, &response); err != nil {
			return step[T]{}, err
		}
	}
}

func (c *Client) repository(ctx context.Context, a account, ref string) (domain.GitRepository, error) {
	p, err := fetch[domain.GitRepository](ctx, c, a, "repo", ref, nil)
	return p.Item, err
}

func (c *Client) namespaces(ctx context.Context, a account) ([]domain.GitNamespace, error) {
	p, err := fetch[domain.GitNamespace](ctx, c, a, "namespaces", "", nil)
	return p.Items, err
}

type deployKey struct {
	ID        int
	PublicKey string
	Writable  bool
}

func (c *Client) deployKeys(ctx context.Context, a account, r domain.GitRepository) ([]deployKey, error) {
	p, err := fetch[deployKey](ctx, c, a, "keys", r.ID, nil)
	return p.Items, err
}

func (c *Client) createDeployKey(ctx context.Context, a account, r domain.GitRepository, key string) (deployKey, error) {
	p, err := fetch[deployKey](ctx, c, a, "add-key", r.ID, map[string]string{"title": "Zentrale – " + r.FullName, "key": key})
	if err == nil && (!p.Item.Writable || publicKeyIdentity(key) == "" || publicKeyIdentity(p.Item.PublicKey) != publicKeyIdentity(key)) {
		err = errors.New("provider did not confirm a writable deploy key; retry the repository connection")
	}
	return p.Item, err
}

func (c *Client) deleteDeployKey(ctx context.Context, a account, r domain.GitRepository, id int) error {
	_, err := fetch[deployKey](ctx, c, a, "delete-key", r.ID, id)
	return err
}
