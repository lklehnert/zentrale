package agent

import (
	"context"
	"hash/maphash"
	"regexp"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const (
	projectObservationWindow = 16
	projectObservationBytes  = 32 * 1024
	projectObservationLines  = 256
	projectObservationNotice = "Harness observation: The preceding tool results largely duplicated earlier evidence. " +
		"Reuse it if still current, or use tool_output for a missing excerpt. " +
		"Make and test the focused change when the evidence is sufficient. For a running job, use job_poll."
)

var observationLineNumber = regexp.MustCompile(`^(?:[^:\s]+:)?[0-9]+(?::|-|\t)\s*`)

type projectObservations struct {
	seed     maphash.Seed
	recent   []map[uint64]struct{}
	repeated int
	notify   bool
}

// Match the output even when shell arguments or reported line numbers change.
// The model can use this feedback while the relevant results are in scope.
// The original request and complete result stay in the transcript.
func observeProjectToolResult(ctx context.Context, action string, result any) {
	state, _ := ctx.Value(toolFeedbackKey{}).(*toolFeedback)
	values, ok := result.(map[string]any)
	if state == nil || !ok {
		return
	}
	var output string
	switch action {
	case "exec":
		output = stringArg(values, "output")
		if job, ok := values["job"].(domain.Job); ok {
			output = job.Output
		}
	case "read_file":
		output = stringArg(values, "content")
	case workspaceInspectionAction:
		items, _ := values["items"].([]any)
		var contents strings.Builder
		for _, item := range items {
			observation, _ := item.(map[string]any)
			contents.WriteString(stringArg(observation, "content"))
			contents.WriteByte('\n')
		}
		output = contents.String()
	}
	if output == "" {
		return
	}
	state.mutex.Lock()
	defer state.mutex.Unlock()
	state.observations.record(output)
}

func (observations *projectObservations) record(output string) {
	if len(observations.recent) == 0 {
		observations.seed = maphash.MakeSeed()
	}
	lines := make(map[uint64]struct{})
	for line := range strings.SplitSeq(output[:min(len(output), projectObservationBytes)], "\n") {
		line = strings.TrimSpace(line)
		line = observationLineNumber.ReplaceAllString(line, "")
		if len(line) >= 16 {
			lines[maphash.String(observations.seed, line)] = struct{}{}
		}
		if len(lines) == projectObservationLines {
			break
		}
	}
	if len(lines) < 8 {
		return
	}
	shared := 0
	for line := range lines {
		for _, earlier := range observations.recent {
			if _, present := earlier[line]; present {
				shared++
				break
			}
		}
	}
	if len(observations.recent) == projectObservationWindow {
		copy(observations.recent, observations.recent[1:])
		observations.recent = observations.recent[:projectObservationWindow-1]
	}
	observations.recent = append(observations.recent, lines)
	if shared*5 < len(lines)*3 {
		observations.repeated = 0
		return
	}
	observations.repeated++
	if observations.repeated == 3 || observations.repeated%projectObservationWindow == 0 {
		observations.notify = true
	}
}

func takeProjectObservation(ctx context.Context) bool {
	state, _ := ctx.Value(toolFeedbackKey{}).(*toolFeedback)
	if state == nil {
		return false
	}
	state.mutex.Lock()
	defer state.mutex.Unlock()
	notify := state.observations.notify
	state.observations.notify = false
	return notify
}

func anchorProjectObservation(ctx context.Context, messageID string) {
	prompt, _ := ctx.Value(projectPromptKey{}).(*projectPrompt)
	if prompt == nil || messageID == "" || !takeProjectObservation(ctx) {
		return
	}
	anchors := prompt.observationAnchors
	if len(anchors) == recentProjectMessageLimit {
		anchors = anchors[1:]
	}
	prompt.observationAnchors = append(anchors, messageID)
}

func resetProjectObservations(ctx context.Context) {
	state, _ := ctx.Value(toolFeedbackKey{}).(*toolFeedback)
	if state != nil {
		state.mutex.Lock()
		defer state.mutex.Unlock()
		state.observations = projectObservations{}
	}
}
