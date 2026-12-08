package agent

import (
	"errors"
	"path"
	"strings"
)

const workspaceInstructionsAction = "workspace_instructions"

func projectRelativeDirectory(args map[string]any, field string) (string, error) {
	directory, present := args[field]
	if !present {
		directory = "."
	}
	value, ok := directory.(string)
	if !ok || value == "" || len(value) > 512 || path.IsAbs(value) || !noSecrets(value) {
		return "", errors.New("directory must be project-relative and at most 512 bytes")
	}
	for component := range strings.SplitSeq(value, "/") {
		if component == ".." {
			return "", errors.New("parent directory references are unavailable")
		}
	}
	value = path.Clean(value)
	if strings.Count(value, "/") >= 24 {
		return "", errors.New("relative directory may contain up to 24 levels")
	}
	return value, nil
}
