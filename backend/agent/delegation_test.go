package agent

import (
	"strings"
	"testing"
)

func TestSubagentDiscoveryIncludesDelegationThreshold(t *testing.T) {
	var help string
	for _, entry := range searchToolCatalog("subagent") {
		if strings.HasPrefix(entry, "subagent {") {
			help = entry
			break
		}
	}
	for _, guidance := range []string{
		"subagent {name,task,providerId?,approverProviderId?}",
		"main agents only",
		"default to doing the work yourself",
		"substantial, well-isolated work",
		"clear expected net benefit",
		"startup/coordination/review overhead",
		"ordinary repository familiarization, bug fixes and refactoring stay with the main agent",
		"even across frontend/backend or many files",
		"separability alone is not a benefit",
		"identify a concrete advantage over doing the work yourself",
		"independent work for both agents instead of spawning then waiting",
		"user explicitly requests delegation",
		"reuse or steer a suitable existing child",
	} {
		if !strings.Contains(help, guidance) {
			t.Errorf("discovery missing delegation guidance: %q", guidance)
		}
	}
	if policy, ok := toolPolicies["subagent"]; !ok || policy.Review != reviewRequired {
		t.Fatal("delegation must still require independent approval")
	}
}
