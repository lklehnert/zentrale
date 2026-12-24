package agent

import (
	_ "embed"
	"errors"
)

//go:embed scripts/git.py
var gitScript string

var ErrVPNRequired = errors.New("Diese Unterhaltung benötigt ein aktives VPN.")

func (engine *Engine) protect() (func(), error) {
	if engine.acquireVPN != nil {
		if release, err := engine.acquireVPN(); err == nil && release != nil {
			return release, nil
		}
	}
	return nil, ErrVPNRequired
}
