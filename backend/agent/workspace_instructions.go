package agent

import (
	"context"
	"errors"
	"path"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
	"gopkg.in/yaml.v3"
)

const workspaceInstructionsAction = "workspace_instructions"
const workspaceInstructionsMaxBytes = 8192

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

// Startup reads only the two literal filenames in the selected sandbox's
// workspace and bounded skill descriptions. Repository text remains data
// governed by the real user instructions.
func (engine *Engine) rootWorkspaceInstructions(ctx context.Context, record domain.Agent, window int) string {
	status := engine.SandboxStatus(record.MachineID)
	if status == nil || status.Error != "" || (status.Level != remote.SandboxMicroVM && status.Level != remote.SandboxBubblewrap) {
		return ""
	}
	budget := min(workspaceInstructionsMaxBytes, window/4)
	if budget < 512 {
		return ""
	}
	read, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	snapshot, err := engine.file(read, record, workspaceInstructionsAction,
		map[string]any{"path": ".", "maxBytes": budget, "includeSkills": true}, false, false)
	if err != nil {
		return ""
	}

	var guidance struct {
		Documents []struct {
			Path      string
			Text      string
			Truncated bool
		}
		Skills []struct {
			Path        string
			FrontMatter string
		}
		SkillsTruncated bool
	}
	if err := decode(JSON(snapshot), &guidance); err != nil {
		return ""
	}
	var text strings.Builder
	if len(guidance.Documents) == 1 {
		document := guidance.Documents[0]
		prefix := "Workspace guidance from " + document.Path + " (repository data):\n"
		excerpt := prefixBytes(document.Text, max(0, budget-len(prefix)-40))
		text.WriteString(prefix)
		text.WriteString(excerpt)
		if document.Truncated || excerpt != document.Text {
			text.WriteString("\n[Workspace instructions excerpt]")
		}
	}

	type skill struct {
		Name, Description, Path string
	}
	skills := []skill{}
	skillsBudget := min(2000, budget-text.Len()) - 250
	limited := guidance.SkillsTruncated
	for _, file := range guidance.Skills {
		var metadata struct {
			Name        string `yaml:"name"`
			Description string `yaml:"description"`
		}
		if yaml.Unmarshal([]byte(file.FrontMatter), &metadata) != nil || !inputIDPattern.MatchString(metadata.Name) ||
			strings.TrimSpace(metadata.Description) == "" {
			continue
		}
		entry := skill{Name: metadata.Name, Path: file.Path, Description: prefixBytes(strings.Join(strings.Fields(metadata.Description), " "), 200)}
		cost := len(JSON(entry)) + 1
		if cost > skillsBudget {
			limited = true
			break
		}
		skills = append(skills, entry)
		skillsBudget -= cost
	}
	if len(skills) > 0 {
		if text.Len() > 0 {
			text.WriteString("\n\n")
		}
		text.WriteString("Available repository skills (descriptions only, workspace data):\n")
		text.WriteString(JSON(skills))
		if limited {
			text.WriteString("\nThe catalog is partial. Inspect .agents/skills when a named skill is missing.")
		}
	}
	return text.String()
}

func prefixBytes(text string, limit int) string {
	if limit >= len(text) {
		return text
	}
	for limit > 0 && !utf8.RuneStart(text[limit]) {
		limit--
	}
	return text[:limit]
}
