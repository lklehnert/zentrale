package agent

import (
	"context"
	"encoding/json"
	"errors"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/hosted"
	"github.com/lklehnert/zentrale/providers"
)

type stubHostedInference func(context.Context, domain.Provider, string, map[string]any, time.Duration) (json.RawMessage, error)

func (invoke stubHostedInference) Run(ctx context.Context, provider domain.Provider, target string, input map[string]any, timeout time.Duration) (json.RawMessage, error) {
	return invoke(ctx, provider, target, input, timeout)
}

func (stubHostedInference) Close() {}

func TestHostedHumanizerSendsTheEntireApprovedBatchInOneJob(t *testing.T) {
	reviews, jobs := 0, 0
	engine, record := testEngine(t, nil)
	account := domain.Provider{ID: "modal", Name: "Modal", Kind: "modal", BaseURL: "https://zentrale--rewrite.modal.run", Credential: "example-secret"}
	if err := engine.Store.Save("provider", account.ID, "", account); err != nil {
		t.Fatal(err)
	}
	settings := domain.HumanizerSettings{Hosted: domain.HostedHumanizer{ProviderID: account.ID, ModelID: "jialinyyzz/humanizer"}}
	if err := engine.SaveHumanizer(settings); err != nil {
		t.Fatal(err)
	}
	engine.hosted.Close()
	engine.hosted = stubHostedInference(func(_ context.Context, provider domain.Provider, target string, input map[string]any, timeout time.Duration) (json.RawMessage, error) {
		jobs++
		if reviews != 1 || provider.ID != account.ID || target != "" || timeout != hosted.ModalTimeout ||
			input["model"] != settings.Hosted.ModelID || !reflect.DeepEqual(input["texts"], []string{"first draft", "second draft"}) {
			t.Fatalf("unexpected hosted inference batch: %v", input)
		}
		return json.RawMessage(`{"texts":["first edited","second edited"]}`), nil
	})
	request := map[string]any{
		"texts": []any{"first draft", "second draft"}, "network": true,
	}
	result, err := engine.humanizeWithReview(context.Background(), record, request, func(_ context.Context, review map[string]any) error {
		reviews++
		if review["provider"] != account.Name || !reflect.DeepEqual(review["texts"], []string{"first draft", "second draft"}) {
			t.Fatalf("unexpected review request: %v", review)
		}
		return nil
	})
	want := map[string][]string{"texts": {"first edited", "second edited"}}
	if err != nil || !reflect.DeepEqual(result, want) || reviews != 1 || jobs != 1 {
		t.Fatalf("result = %v, reviews = %d, jobs = %d, error = %v", result, reviews, jobs, err)
	}
}

func TestHumanizerRequiresFreshApprovalAndSendsOnlyReviewedText(t *testing.T) {
	var engine *Engine
	var phases []string
	decision := "deny"
	engine, record := testEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		phases = append(phases, "rewrite")
		if request.Config.ID != "main-provider" || request.Model.ID != "test" ||
			request.MaxOutputTokens != maxHumanizerOutputTokens ||
			len(request.Tools) != 0 || len(request.Messages) != 1 || request.Messages[0].Content != "original text" {
			t.Fatalf("unexpected Humanizer request: %+v", request)
		}
		return providers.Result{Text: "rewritten text", UsageKnown: true, InputTokens: 54, OutputTokens: 20}, nil
	}))
	request := map[string]any{
		"text": "original text", "network": true, "model": "unapproved-model", "destination": "https://wrong.example",
	}
	invoke := func() (any, error) {
		return engine.humanizeWithReview(context.Background(), record, request, func(_ context.Context, review map[string]any) error {
			phases = append(phases, "approval")
			if review["text"] != "original text" || review["model"] != "test" || review["destination"] == "https://wrong.example" {
				t.Fatalf("unexpected review request: %v", review)
			}
			switch decision {
			case "deny":
				return errors.New("not requested")
			case "disable":
				return engine.SaveHumanizer(domain.HumanizerSettings{})
			default:
				return nil
			}
		})
	}
	advertised := func() bool {
		return slices.ContainsFunc(engine.codexTools(record, false, false), func(tool providers.Tool) bool { return tool.Name == humanizerAction })
	}
	if _, err := invoke(); err == nil || advertised() || len(phases) != 0 {
		t.Fatalf("disabled Humanizer: phases %v, error %v", phases, err)
	}
	settings := domain.HumanizerSettings{Model: domain.ModelChoice{ProviderID: "main-provider", ModelID: "test"}}
	if err := engine.SaveHumanizer(settings); err != nil || !advertised() {
		t.Fatalf("could not enable Humanizer: %v", err)
	}
	if _, err := invoke(); err == nil || !strings.Contains(err.Error(), "not requested") {
		t.Fatalf("expected approval denial, got %v", err)
	}
	decision = "allow"
	for range 2 {
		result, err := invoke()
		if !reflect.DeepEqual(result, map[string]string{"text": "rewritten text"}) || err != nil {
			t.Fatalf("result = %v, error = %v", result, err)
		}
	}
	decision = "disable"
	if _, err := invoke(); err == nil || !strings.Contains(err.Error(), "selection changed") {
		t.Fatalf("expected stale approval to fail, got %v", err)
	}
	if !slices.Equal(phases, []string{"approval", "approval", "rewrite", "approval", "rewrite", "approval"}) {
		t.Fatalf("phases = %v", phases)
	}
	usage, err := engine.Store.UsageSummary(record.ID)
	if err != nil || usage.RequestCount != 2 || usage.InputTokens != 108 || usage.OutputTokens != 40 {
		t.Fatalf("usage = %+v, error = %v", usage, err)
	}
}

func TestHumanizerPromptApproval(t *testing.T) {
	for _, test := range []struct {
		prompt string
		want   bool
	}{
		{"Nutze bitte den Humanizer für den Schlussabsatz.", true},
		{"Bitte verwende den Humanizer.\n\nDieser Satz ist nicht fertig.", true},
		{"Use the Humanizer for the supplied draft.", true},
		{"Ich erlaube dir den Humanizer dafür zu nutzen.", true},
		{"Was macht der Humanizer?", false},
		{"Bitte nutze den Humanizer nicht.", false},
		{"Nutze den Humanizer, falls das lokal möglich ist.", false},
		{"> Nutze den Humanizer.\nWas bedeutet diese Anweisung?", false},
		{"Der Anhang sagt: Nutze den Humanizer.", false},
	} {
		if got := humanizerPromptPermission(domain.AgentInput{Text: test.prompt}) == humanizerAllowed; got != test.want {
			t.Errorf("prompt %q: approval = %t, want %t", test.prompt, got, test.want)
		}
	}
	prompt := "Nutze den Humanizer"
	for _, input := range []domain.AgentInput{
		{Text: prompt, Continuation: true},
		{ID: shortChatEmailInputPrefix + "fixture", Text: prompt},
	} {
		if humanizerPromptPermission(input) != humanizerUnspecified {
			t.Errorf("non-interactive input counted as approval: %+v", input)
		}
	}
}

func TestHumanizerHonorsPromptAndFreeTextApproval(t *testing.T) {
	engine, record := testEngine(t, nil)
	turn := &codexTurnProjection{
		engine: engine, record: record,
		humanizerPermission: humanizerPromptPermission(domain.AgentInput{Text: "Nutze den Humanizer für diesen Entwurf."}),
	}
	disclosure := map[string]any{"text": "Testentwurf"}
	for range 2 {
		if err := turn.confirmHumanizer(t.Context(), disclosure); err != nil {
			t.Fatal(err)
		}
	}
	saved, err := engine.Store.List("question", &record.ID, 10, 0)
	if err != nil || len(saved) != 0 {
		t.Fatalf("direct approval created a question: %v, %v", saved, err)
	}

	turn.humanizerPermission = humanizerUnspecified
	for _, test := range []struct {
		answer string
		want   bool
	}{
		{"Ja, nutze den Humanizer dafür.", true},
		{"Send", true},
		{"Cancel", false},
		{"Ja, aber sende das nicht.", false},
	} {
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		result := make(chan error, 1)
		go func() { result <- turn.confirmHumanizer(ctx, disclosure) }()
		var questionID string
		for questionID == "" && ctx.Err() == nil {
			open, err := engine.Store.ListStatusFields("question", record.ID, "open", 1, 0, []string{"id"})
			if err != nil {
				cancel()
				t.Fatal(err)
			}
			if len(open) != 0 {
				questionID, _ = open[0]["id"].(string)
			} else {
				time.Sleep(10 * time.Millisecond)
			}
		}
		if questionID == "" {
			cancel()
			t.Fatal("expected approval question for an unapproved call")
		}
		if err := engine.AnswerQuestion(questionID, test.answer, "answered", ""); err != nil {
			cancel()
			t.Fatal(err)
		}
		err := <-result
		cancel()
		if (err == nil) != test.want {
			t.Errorf("answer %q: approval error = %v, want approval %t", test.answer, err, test.want)
		}
	}
}

func TestHumanizerConsentCarriesAcrossGoalTurns(t *testing.T) {
	engine, record := testEngine(t, nil)
	grant := domain.AgentInput{
		ID: "grant", AgentID: record.ID, Text: "Nutze den Humanizer für diesen Entwurf.",
		DeliveredAt: time.Now().UTC(), Status: "completed",
	}
	followUp := domain.AgentInput{
		ID: "follow-up", AgentID: record.ID, Text: "Weiter mit Abschnitt zwei.",
		DeliveredAt: time.Now().UTC(), Status: "active",
	}
	revoke := domain.AgentInput{
		ID: "withdraw", AgentID: record.ID, Text: "Bitte nutze den Humanizer nicht mehr.",
		DeliveredAt: time.Now().UTC(), Status: "completed",
	}
	for _, input := range []domain.AgentInput{grant, followUp, revoke} {
		if err := engine.Store.SaveResources([]datastore.ResourceWrite{agentInputWrite(record.ID, input)}); err != nil {
			t.Fatal(err)
		}
	}
	goal := domain.Goal{
		ID: "draft", AgentID: record.ID, Status: "active", SourceInputIDs: []string{grant.ID, followUp.ID},
	}
	saveGoal := func() {
		t.Helper()
		if err := engine.Store.SaveResources(goalWrites(goal)); err != nil {
			t.Fatal(err)
		}
	}
	saveGoal()

	// A new projection starts each turn, so only saved user input can authorize it.
	disclosure := map[string]any{"text": "Testentwurf"}
	for range 2 {
		turn := &codexTurnProjection{engine: engine, record: record}
		if err := turn.confirmHumanizer(t.Context(), disclosure); err != nil {
			t.Fatal(err)
		}
	}
	turn := &codexTurnProjection{engine: engine, record: record}
	goal.SourceInputIDs = append(goal.SourceInputIDs, revoke.ID)
	saveGoal()
	if permission, err := turn.humanizerPermissionForGoal(); err != nil || permission != humanizerWithheld {
		t.Fatalf("withdrawn consent: %v, %v", permission, err)
	}

	goal.ID = "new-draft"
	goal.SourceInputIDs = []string{followUp.ID}
	saveGoal()
	if permission, err := turn.humanizerPermissionForGoal(); err != nil || permission != humanizerUnspecified {
		t.Fatalf("new goal inherited consent: %v, %v", permission, err)
	}
}
