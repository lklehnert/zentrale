package agent

import (
	"strings"
	"testing"
)

func TestReviewerPromptsCheckOnlyObviousCodeQualityViolations(t *testing.T) {
	for name, prompt := range map[string]string{
		"action approval": approverInstructions,
		"goal completion": goalReviewInstructions,
	} {
		t.Run(name, func(t *testing.T) {
			for _, guidance := range []string{
				"new or changed code is clean, clear, human-readable",
				"uses appropriate abstractions",
				"Reject only obvious code-quality violations",
				"heavily compressed or obfuscated handwritten code",
				"do not nitpick style or demand speculative refactoring",
				"Non-human-readable code is allowed only when the original user instructions explicitly request it",
			} {
				if !strings.Contains(prompt, guidance) {
					t.Errorf("missing code-quality review guidance: %q", guidance)
				}
			}
		})
	}
}
