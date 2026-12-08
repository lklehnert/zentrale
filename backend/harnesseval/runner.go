package harnesseval

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"path"
	"runtime/debug"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

type Plan struct {
	Label     string               `json:"label"`
	MachineID string               `json:"machineId"`
	Models    []domain.ModelChoice `json:"models"`
	Approver  domain.ModelChoice   `json:"approver"`
	Cases     []string             `json:"cases"`

	Repetitions       int `json:"repetitions"`
	RunTimeoutSeconds int `json:"runTimeoutSeconds"`
	MaxModelRequests  int `json:"maxModelRequests"`
}

type RunResult struct {
	MachineID       string `json:"machineId"`
	AgentID         string `json:"agentId,omitempty"`
	ProjectID       string `json:"projectId,omitempty"`
	RemoteDirectory string `json:"remoteDirectory,omitempty"`

	Model         domain.ModelChoice `json:"model"`
	ProviderKind  string             `json:"providerKind"`
	Case          string             `json:"case"`
	FixtureSHA256 string             `json:"fixtureSha256"`
	Repetition    int                `json:"repetition"`

	Passed       bool   `json:"passed"`
	Error        string `json:"error,omitempty"`
	CleanupError string `json:"cleanupError,omitempty"`

	DurationMillis     int64 `json:"durationMillis"`
	SetupMillis        int64 `json:"setupMillis"`
	AgentMillis        int64 `json:"agentMillis"`
	VerificationMillis int64 `json:"verificationMillis"`
	CleanupMillis      int64 `json:"cleanupMillis"`
	ModelMillis        int64 `json:"modelMillis"`

	ModelRequests        int  `json:"modelRequests"`
	TokensReported       bool `json:"tokensReported"`
	EstimatedInputTokens int  `json:"estimatedInputTokens"`

	MainUsage     domain.UsageSummary `json:"mainUsage"`
	SubagentUsage domain.UsageSummary `json:"subagentUsage"`
	ApproverUsage domain.UsageSummary `json:"approverUsage"`
	TotalUsage    domain.UsageSummary `json:"totalUsage"`
	Purposes      map[string]int      `json:"inferencePurposes"`
	PrefixChanges map[string]int      `json:"prefixChanges"`
	ToolCalls     map[string]int      `json:"toolCalls"`
	Sandbox       string              `json:"sandbox"`
}

type Report struct {
	Label     string      `json:"label"`
	StartedAt time.Time   `json:"startedAt"`
	Runs      []RunResult `json:"runs"`

	HarnessRevision string `json:"harnessRevision"`
	DirtyBuild      bool   `json:"dirtyBuild"`
}

func decodeValue(value any, target any) error {
	return json.Unmarshal([]byte(agent.JSON(value)), target)
}

// Run requires a disposable datastore. Every task gets a fresh remote directory
// and agent/VM; original projects and conversations are never used for a run.
func Run(ctx context.Context, store *datastore.Instance, client providers.Client, plan Plan) (Report, error) {
	report := Report{Label: plan.Label, StartedAt: time.Now().UTC(), Runs: []RunResult{}}

	if build, ok := debug.ReadBuildInfo(); ok {
		for _, setting := range build.Settings {
			if setting.Key == "vcs.revision" {
				report.HarnessRevision = setting.Value
			}

			if setting.Key == "vcs.modified" {
				report.DirtyBuild = setting.Value == "true"
			}
		}
	}

	if plan.Repetitions == 0 {
		plan.Repetitions = 1
	}

	if plan.RunTimeoutSeconds == 0 {
		plan.RunTimeoutSeconds = 180
	}

	if plan.MaxModelRequests == 0 {
		plan.MaxModelRequests = 40
	}

	if len(plan.Models) == 0 ||
		len(plan.Models) > 20 ||
		plan.Repetitions < 1 ||
		plan.Repetitions > 10 ||
		plan.RunTimeoutSeconds < 1 ||
		plan.RunTimeoutSeconds > 1800 ||
		plan.MaxModelRequests < 1 ||
		plan.MaxModelRequests > 200 {
		return report, errors.New("provide 1–20 models, 1–10 repetitions, 1–1800 seconds and 1–200 requests per run")
	}

	var machine domain.Machine
	if err := store.Load("machine", plan.MachineID, &machine); err != nil {
		return report, err
	}

	selected := map[string]bool{}
	allCases := len(plan.Cases) == 0

	for _, id := range plan.Cases {
		selected[id] = true
	}

	cases := []taskCase{}
	for _, task := range builtinCases() {
		if allCases || selected[task.id] {
			cases = append(cases, task)
		}

		delete(selected, task.id)
	}

	if len(selected) > 0 {
		return report, errors.New("unknown evaluation case")
	}

	for _, model := range plan.Models {
		for _, choice := range []domain.ModelChoice{model, plan.Approver} {
			var catalog domain.LanguageModel
			if err := store.Load("model", choice.ProviderID+":"+choice.ModelID, &catalog); err != nil {
				return report, fmt.Errorf("model is not configured: %s/%s", choice.ProviderID, choice.ModelID)
			}
		}

		for _, task := range cases {
			for repetition := 1; repetition <= plan.Repetitions; repetition++ {
				if err := ctx.Err(); err != nil {
					return report, err
				}

				result := runCase(ctx, store, client, plan, machine, model, task, repetition)
				report.Runs = append(report.Runs, result)
			}
		}
	}

	return report, nil
}

func runCase(
	parent context.Context,
	store *datastore.Instance,
	client providers.Client,
	plan Plan,
	machine domain.Machine,
	model domain.ModelChoice,
	task taskCase,
	repetition int,
) (result RunResult) {
	digest := sha256.Sum256([]byte(agent.JSON(task.files) + task.prompt + task.verify))
	result = RunResult{
		Model:         model,
		Case:          task.id,
		FixtureSHA256: hex.EncodeToString(digest[:]),
		Repetition:    repetition,
		MachineID:     machine.ID,
	}

	start := time.Now()
	defer func() { result.DurationMillis = time.Since(start).Milliseconds() }()

	ctx, cancel := context.WithTimeout(parent, time.Duration(plan.RunTimeoutSeconds)*time.Second)
	defer cancel()

	for _, providerID := range []string{model.ProviderID, plan.Approver.ProviderID} {
		var configuration domain.Provider
		if err := store.Load("provider", providerID, &configuration); err != nil {
			result.Error = err.Error()
			return
		}

		if providerID == model.ProviderID {
			result.ProviderKind = configuration.Kind
		}

		// A copied refresh token must never rotate the original account's token.
		if configuration.AuthMode == "device" {
			if configuration.OAuth == nil ||
				time.Until(configuration.OAuth.ExpiresAt) < time.Duration(plan.RunTimeoutSeconds+120)*time.Second {
				result.Error = "evaluation requires a device session valid beyond this run; refresh the original session before creating a snapshot"
				return
			}

			configuration.OAuth.RefreshToken = ""

			if err := store.Save("provider", providerID, "", configuration); err != nil {
				result.Error = err.Error()
				return
			}
		}
	}

	meter := newMeter(client, plan.MaxModelRequests)
	engine, err := agent.New(store, meter)
	if err != nil {
		result.Error = err.Error()
		return
	}

	var record domain.Agent
	closed := false
	finish := func() {
		if !closed {
			if record.ID != "" {
				_ = engine.Stop(record.ID)
			}
			engine.Close()
			closed = true
		}
	}

	connector := engine.Remote.Connector
	connection, err := connector.Dial(ctx, machine.ID)
	if err != nil {
		finish()
		result.Error = err.Error()

		return
	}
	defer connection.Close()

	if err := remote.CheckAvailability(ctx, connection, machine); err != nil {
		finish()
		result.Error = err.Error()

		return
	}

	directory, err := remote.Run(ctx, connection, "mktemp -d /tmp/zentrale-eval-XXXXXXXX")
	directory = strings.TrimSpace(directory)
	if err != nil ||
		!strings.HasPrefix(directory, "/tmp/zentrale-eval-") ||
		path.Dir(directory) != "/tmp" ||
		!remote.ValidID(path.Base(directory)) {
		finish()
		result.Error = "could not create a private evaluation directory"

		return
	}

	project := domain.Project{
		ID:        agent.NewID(),
		Name:      "Harness evaluation",
		Directory: directory + "/project",
		MachineIDs: []string{
			machine.ID,
		},
	}

	result.ProjectID, result.RemoteDirectory = project.ID, project.Directory
	defer func() {
		cleanupStarted := time.Now()
		defer func() { result.CleanupMillis = time.Since(cleanupStarted).Milliseconds() }()

		finish()
		cleanup, stop := context.WithTimeout(context.Background(), 30*time.Second)
		defer stop()
		if err := cleanupCase(cleanup, store, connector, machine, project, record, result.Sandbox); err != nil {
			result.CleanupError = err.Error()
		}
	}()

	if err := store.Save("project", project.ID, "", project); err != nil {
		result.Error = err.Error()
		return
	}

	record, err = engine.CreateProjectTaskFor("", project.ID, "Evaluation "+task.id, model, agent.ProjectTaskOptions{})
	if err != nil {
		result.Error = err.Error()
		return
	}

	result.AgentID = record.ID
	seed := "import json,pathlib\nroot=pathlib.Path(" + fmt.Sprintf("%q", project.Directory) + ")\nroot.mkdir(mode=0o700)\nfiles=json.loads(" + fmt.Sprintf("%q", agent.JSON(task.files)) + ")\nfor name,content in files.items():\n target=root/name\n target.parent.mkdir(parents=True,exist_ok=True)\n target.write_text(content)\n"
	if _, err := remote.Run(ctx, connection, "python3 -I -c "+remote.Quote(seed)); err != nil {
		result.Error = err.Error()
		return
	}

	prompt := task.prompt + "\nWork only in this project. You may install python3 inside your Fedora MicroVM with packages_install network=true if needed. Other internet access is unnecessary. Do not edit unrelated files. Use the actual tools and verify the result."
	updates, unsubscribe := engine.Subscribe()
	defer unsubscribe()

	if err := engine.PromptContext(ctx, record.ID, prompt); err != nil {
		result.Error = err.Error()
		return
	}

	result.SetupMillis = time.Since(start).Milliseconds()
	agentStarted := time.Now()

	for {
		var current domain.Agent
		if err := store.Load("agent", record.ID, &current); err != nil {
			result.Error = err.Error()
			break
		}

		if current.Status != "running" {
			if current.Status != "idle" {
				result.Error = current.Error

				if result.Error == "" {
					result.Error = "agent ended with status " + current.Status
				}
			}

			break
		}

		select {
		case <-updates:
		case <-time.After(100 * time.Millisecond):
		case <-ctx.Done():
			result.Error = ctx.Err().Error()
		}

		if ctx.Err() != nil {
			break
		}
	}

	// Stop and join all work before collecting metrics or running a verifier.
	result.AgentMillis = time.Since(agentStarted).Milliseconds()
	finish()
	result.MainUsage, _ = store.UsageSummary(record.ID)
	result.ApproverUsage, _ = store.UsageSummary(record.ApproverID)
	agents, err := store.List("agent", &project.ID, 500, 0)
	if err != nil {
		result.Error = err.Error()
		return
	}
	result.Purposes, result.PrefixChanges = make(map[string]int), make(map[string]int)

	for _, entry := range agents {
		id, _ := entry["id"].(string)
		usage, err := store.UsageSummary(id)
		if err != nil {
			result.Error = err.Error()
			return
		}
		addUsage(&result.TotalUsage, usage)
		if entry["role"] == "subagent" {
			addUsage(&result.SubagentUsage, usage)
		}
		activities, _ := store.List("tool_activity", &id, 500, 0)
		meter.collectActivities(activities)
		for offset := 0; ; offset += 100 {
			traces, err := store.RecentInferenceTraces(id, 100, offset)
			if err != nil {
				result.Error = err.Error()
				return
			}
			for _, trace := range traces {
				var entry domain.InferenceTrace
				if err := decodeValue(trace, &entry); err != nil {
					result.Error = err.Error()
					return
				}
				result.Purposes[entry.Purpose]++
				result.PrefixChanges[entry.PrefixChange]++
				result.EstimatedInputTokens += entry.EstimatedSystemTokens + entry.EstimatedToolTokens +
					entry.EstimatedConversationTokens + entry.EstimatedRuntimeTokens
			}
			if len(traces) < 100 {
				break
			}
		}
	}

	result.ModelRequests, result.ModelMillis, result.TokensReported, result.ToolCalls = meter.calls, meter.duration.Milliseconds(), meter.tokensReported, meter.tools

	if result.Error != "" {
		return
	}
	// Joining the engine detaches its daemon transport. A verifier owns a fresh
	// attachment; it must not use a handle whose client lifetime has ended.
	connection, err = connector.Dial(ctx, machine.ID)
	if err != nil {
		result.Error = err.Error()
		return
	}
	defer connection.Close()

	temporary := "/tmp/zentrale-" + record.ID
	verificationStarted := time.Now()
	defer func() {
		result.VerificationMillis = time.Since(verificationStarted).Milliseconds()
	}()

	_, err = remote.Run(ctx, connection, "mkdir -p -- "+remote.Quote(temporary))
	if err != nil {
		result.Error = err.Error()
		return
	}

	verification, level, err := remote.Sandbox(ctx, connection, machine, remote.Execution{
		AgentID:            record.ID,
		ProjectID:          project.ID,
		Workspace:          project.Directory,
		TemporaryDirectory: temporary,

		Command: "python3 -I -c " + remote.Quote(task.verify),
		Tooling: true,
	})

	result.Sandbox = level

	if err == nil {
		output, verifyError := remote.Run(ctx, connection, verification)
		err = verifyError
		lines := strings.Split(strings.TrimSpace(output), "\n")
		if err == nil && lines[len(lines)-1] != "PASS" {
			err = errors.New("verifier did not produce its success receipt")
		}
	}

	if err != nil {
		result.Error = "verification failed: " + err.Error()
		return
	}

	if task.requiredTool != "" && result.ToolCalls[task.requiredTool] == 0 {
		result.Error = "required tool was not used: " + task.requiredTool
		return
	}
	if task.requiredChildReport {
		reported, err := completedChildReport(store, record, agents)
		if err != nil {
			result.Error = err.Error()
			return
		}
		if !reported {
			result.Error = "no completed read-only explorer report was delivered"
			return
		}
	}

	result.Passed = true

	return
}

func addUsage(total *domain.UsageSummary, usage domain.UsageSummary) {
	total.InputTokens += usage.InputTokens
	total.OutputTokens += usage.OutputTokens
	total.CachedTokens += usage.CachedTokens
	total.CacheInputTokens += usage.CacheInputTokens
	total.CacheReadTokens += usage.CacheReadTokens
	total.CacheWriteTokens += usage.CacheWriteTokens
	total.UnknownTokenCounts += usage.UnknownTokenCounts
	total.UnknownCacheWrites += usage.UnknownCacheWrites
	total.RealCost += usage.RealCost
	total.FictionalCost += usage.FictionalCost
	total.UnknownPrices += usage.UnknownPrices
	total.RequestCount += usage.RequestCount
	total.Estimated = total.Estimated || usage.Estimated
}

func completedChildReport(store *datastore.Instance, record domain.Agent, agents []map[string]any) (bool, error) {
	children := map[string]bool{}
	for _, entry := range agents {
		if entry["role"] == "subagent" && entry["parentId"] == record.ID && entry["agentType"] == "explorer" {
			id, _ := entry["id"].(string)
			children[id] = true
		}
	}
	messages, err := store.MessageExcerpts(record.ID, "", "subagent_result", 50, 1800)
	if err != nil {
		return false, err
	}
	for _, message := range messages {
		var event struct {
			Kind, AgentID, MessageID string
		}
		text, _ := message["content"].(string)
		if message["role"] == "event" && json.Unmarshal([]byte(text), &event) == nil &&
			event.Kind == "subagent_result" && children[event.AgentID] && event.MessageID != "" {
			return true, nil
		}
	}
	return false, nil
}
