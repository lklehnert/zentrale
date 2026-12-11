package agent

import (
	_ "embed"
)

//go:embed scripts/git.py
var gitScript string
