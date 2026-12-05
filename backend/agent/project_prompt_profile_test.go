package agent

import (
	"context"
	"fmt"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestSmallProjectModelKeepsTaskAndUsableRuntimeContext(t *testing.T) {
	engine, record := testEngine(t, nil)
	const task = "Inspect the body of the migration report and identify the next step."
	if err := engine.appendMessage(record.ID, "user", task, "", "", ""); err != nil {
		t.Fatal(err)
	}
	for index := range 12 {
		source := domain.Source{
			ID: "source-" + fmt.Sprint(index), ProjectID: record.ProjectID,
			Name: "module-" + fmt.Sprint(index), URL: "https://example.test/" + strings.Repeat("long-segment/", 150),
		}
		if err := engine.Store.Save("source", source.ID, record.ProjectID, source); err != nil {
			t.Fatal(err)
		}
	}
	configuration := inferenceConfig{Model: domain.LanguageModel{ContextWindow: 4096}}
	tools := engine.agentToolsForModel(record, configuration.Model)
	system := engine.projectSystemPrompt(record, configuration.Model)
	overhead := estimatedPromptTokens(system, tools)
	prompt := &projectPrompt{start: -1}
	ctx := context.WithValue(t.Context(), projectPromptKey{}, prompt)

	_, messages, err := engine.prepareContext(ctx, record, configuration, false, overhead)
	if err != nil {
		t.Fatal(err)
	}
	context := JSON(messages)
	if !strings.Contains(context, task) || !strings.Contains(context, "/srv/projects/test") ||
		!strings.Contains(context, "outside the input budget") || strings.Contains(context, "long-segment") ||
		estimatedMessageTokens(messages)+overhead > configuration.Model.ContextWindow*70/100 {
		t.Fatal("small-model request lost the task or exceeded its workable budget")
	}
	stored, err := engine.Store.RuntimeContextHistory(t.Context(), record.ID, "")
	if err != nil || len(stored) == 0 || !strings.Contains(stored[len(stored)-1].Content, "long-segment") {
		t.Fatal("preparing a small-model prompt discarded the original runtime snapshot", err)
	}
	full := estimatedPromptTokens(engine.buildSystemPrompt(record), tools)
	if overhead >= full/2 {
		t.Fatalf("the compact profile still spends %d of %d estimated prompt tokens", overhead, full)
	}
	t.Logf("estimated system and tool overhead at 4K context: %d → %d tokens", full, overhead)
}
