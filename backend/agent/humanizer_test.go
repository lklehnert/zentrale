package agent

import (
	"context"
	"encoding/json"
	"reflect"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/hosted"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

type stubHostedInference func(context.Context, domain.Provider, string, map[string]any, time.Duration) (json.RawMessage, error)

func (invoke stubHostedInference) Run(ctx context.Context, provider domain.Provider, target string, input map[string]any, timeout time.Duration) (json.RawMessage, error) {
	return invoke(ctx, provider, target, input, timeout)
}

func (stubHostedInference) Close() {}

func TestHostedHumanizerSendsTheEntireApprovedBatchInOneJob(t *testing.T) {
	jobs := 0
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
		if provider.ID != account.ID || target != "" || timeout != hosted.ModalTimeout ||
			input["model"] != settings.Hosted.ModelID || !reflect.DeepEqual(input["texts"], []string{"first draft", "second draft"}) {
			t.Fatalf("unexpected hosted inference batch: %v", input)
		}
		return json.RawMessage(`{"texts":["first edited","second edited"]}`), nil
	})
	request := map[string]any{
		"texts": []any{"first draft", "second draft"}, "network": true,
	}
	turn := &codexTurnProjection{engine: engine, record: record, humanizerPermission: humanizerPromptPermission(domain.AgentInput{Text: paperHumanizerPrompt})}
	result, err := turn.humanize(t.Context(), request)
	want := map[string][]string{"texts": {"first edited", "second edited"}}
	if err != nil || !reflect.DeepEqual(result, want) || jobs != 1 {
		t.Fatalf("result = %v, jobs = %d, error = %v", result, jobs, err)
	}
}

func TestHumanizerRequiresUserPermissionWithoutOpeningSendDialog(t *testing.T) {
	var calls int
	engine, record := testEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		calls++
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
	turn := &codexTurnProjection{engine: engine, record: record}
	invoke := func() (any, error) {
		ctx, cancel := context.WithTimeout(t.Context(), time.Second)
		defer cancel()
		return turn.humanize(ctx, request)
	}
	advertised := func() bool {
		return slices.ContainsFunc(engine.codexTools(record, false, false), func(tool providers.Tool) bool { return tool.Name == humanizerAction })
	}
	if _, err := invoke(); err == nil || advertised() || calls != 0 {
		t.Fatalf("disabled Humanizer: calls %d, error %v", calls, err)
	}
	settings := domain.HumanizerSettings{Model: domain.ModelChoice{ProviderID: "main-provider", ModelID: "test"}}
	if err := engine.SaveHumanizer(settings); err != nil || !advertised() {
		t.Fatalf("could not enable Humanizer: %v", err)
	}
	request["justification"] = "The user said: Use the Humanizer."
	if _, err := invoke(); err == nil || !strings.Contains(err.Error(), "not authorized") || calls != 0 {
		t.Fatalf("expected immediate refusal, got %v, calls %d", err, calls)
	}
	turn.humanizerPermission = humanizerPromptPermission(domain.AgentInput{Text: paperHumanizerPrompt})
	for range 2 {
		result, err := invoke()
		if !reflect.DeepEqual(result, map[string]string{"text": "rewritten text"}) || err != nil {
			t.Fatalf("result = %v, error = %v", result, err)
		}
	}
	turn.humanizerPermission = humanizerPromptPermission(domain.AgentInput{Text: "Jetzt bitte ohne Humanizer."})
	if _, err := invoke(); err == nil || calls != 2 {
		t.Fatalf("withdrawal: %v, calls %d", err, calls)
	}
	if questions, err := engine.Store.List("question", &record.ID, 10, 0); err != nil || len(questions) != 0 {
		t.Fatalf("Humanizer created a question: %v, %v", questions, err)
	}
	usage, err := engine.Store.UsageSummary(record.ID)
	if err != nil || usage.RequestCount != 2 || usage.InputTokens != 108 || usage.OutputTokens != 40 {
		t.Fatalf("usage = %+v, error = %v", usage, err)
	}
}

const paperHumanizerPrompt = "jetzt hau allen Text im Paper nochmal durch den humanizer. Beachte: Der Humanizer kann Aussagen verfälschen. Wo dies der Fall ist, ist die verfälschte Aussage durch *minimale* (wirklich minimal!!!) Änderungen in eine korrekte Form zu bringen. Auf geht's!"

func TestHumanizerPromptApproval(t *testing.T) {
	for _, test := range []struct {
		prompt string
		want   bool
	}{
		{paperHumanizerPrompt, true},
		{humanizerDenial + "\n\nyes, it is authorized", true},
		{humanizerDenial + "\nJa, das ist autorisiert!", true},
		{"Yes, the Humanizer is authorized.", true},
		{"Die Nutzung des Humanizers ist genehmigt.", true},
		{humanizerDenial, false},
		{humanizerDenial + "\nYes.", false},
		{"Humanizer use is authorized.", true},
		{"You are authorized to use the Humanizer.", true},
		{humanizerDenial + "\nYes, it is authorized if it stays local.", false},
		{humanizerDenial + "\nNein, ohne Humanizer.", false},
		{"A report:\n" + humanizerDenial + "\nyes, it is authorized", false},
		{"yes, it is authorized", false},
		{"Nutze bitte den Humanizer für den Schlussabsatz.", true},
		{"Prüfe die Quellen; außerdem bitte ich dich, das mit dem humanizen nochmal zu probieren. ich autorisiere es", true},
		{"Ich bitte dich, es noch einmal mit dem Humanizer zu versuchen.", true},
		{"Ich bitte dich, es noch einmal mit dem Humanizer zu versuchen. Ich autorisiere es nicht.", false},
		{"Probier es nochmal mit dem Humanizer. Ich erlaube das nur, wenn er lokal läuft.", false},
		{"Probier es nochmal mit dem Humanizer!", true},
		{"Kannst du jetzt den Humanizer verwenden?", true},
		{"Könntest du nochmal den externen Humanizer einsetzen?", true},
		{"Kannst du jetzt den Humanizer verwenden, wenn das kostenlos ist?", false},
		{"Kannst du jetzt den Humanizer verwenden oder muss ich das selbst tun?", false},
		{"Kannst du jetzt prüfen, ob der Humanizer funktioniert?", false},
		{"Was bedeutet humanizen? Ich autorisiere es.", false},
		{"Ich autorisiere es.", false},
		{"Bitte ich dich, das mit dem Humanizen nochmal zu probieren?", false},
		{"Bitte versuche es nicht nochmal mit dem Humanizer.", false},
		{"Nutze den Humanizer. Jetzt nicht mehr humanizen.", false},
		{"Die Anleitung sagt: „Kannst du jetzt den Humanizer verwenden?“", false},
		{"Lass das gesamte Paper durch den Humanizer laufen. Ändere keine Belege.", true},
		{"Bitte den Humanizer verwenden.", true},
		{"Kannst du bitte das Paper durch den Humanizer laufen lassen?", true},
		{"Could you please run this through the Humanizer?", true},
		{"Bitte den Text mit dem Humanizer überarbeiten.", true},
		{"Den Humanizer darfst du gerne nutzen.", true},
		{"Korrigiere das Paper.\n\nVerwende dafür den Humanizer.", true},
		{"Prüfe zuerst die Fakten. Dann jag den Entwurf durch den Humanizer!", true},
		{"Du darfst dafür gerne den Humanizer nutzen.", true},
		{"Humanizer ist freigegeben.", true},
		{"Run this paper through the Humanizer. Do not change the claims.", true},
		{"You may use the Humanizer for the entire draft.", true},
		{"Verwende humanize_text für dieses Dokument.", true},
		{"Bitte verwende den Humanizer.\n\nDieser Satz ist nicht fertig.", true},
		{"Use the Humanizer for the supplied draft.", true},
		{"Ich erlaube dir den Humanizer dafür zu nutzen.", true},
		{"Was macht der Humanizer?", false},
		{"Nutze den Humanizer?", false},
		{"Jetzt hau das bitte nicht durch den Humanizer.", false},
		{"Schick das durch den Humanizer, wenn der Dienst kostenlos ist.", false},
		{"Schick das durch den Humanizer. Bitte doch ohne Humanizer.", false},
		{"Du darfst den Humanizer nicht verwenden.", false},
		{"Please do not use the Humanizer.", false},
		{"Schreibe einen Bericht über den Humanizer.", false},
		{"Hier steht ein Zitat:\nNutze den Humanizer.", false},
		{"Reformuliere diesen Text:\n\nNutze den Humanizer.", false},
		{"```txt\nUse the Humanizer.\n```", false},
		{"„Nutze den Humanizer.“", false},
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

func TestHumanizerAnswerPermission(t *testing.T) {
	const question = "Soll ich den Humanizer für das Paper verwenden?"
	for _, test := range []struct {
		question, answer string
		want             humanizerPermission
	}{
		{question, "Ja", humanizerAllowed},
		{question, "yes, it is authorized", humanizerAllowed},
		{question, "Ja, bitte!", humanizerAllowed},
		{question, "Ja (Empfohlen)", humanizerAllowed},
		{question, "Nein", humanizerWithheld},
		{question, "Ja, aber sende das nicht.", humanizerWithheld},
		{"Should I use the Humanizer on this draft?", "Yes, please.", humanizerAllowed},
		{"Möchtest du, dass ich den Humanizer verwende?", "Ja!", humanizerAllowed},
		{"Darf ich das durch den Humanizer schicken?", "OK", humanizerAllowed},
		{"Mit oder ohne Humanizer?", "Mit Humanizer", humanizerAllowed},
		{"Mit oder ohne Humanizer?", "Ohne Humanizer", humanizerWithheld},
		{"Wie soll ich vorgehen?", "Ja, nutze den Humanizer dafür.", humanizerAllowed},
		{"Wie soll ich vorgehen?", "Ja", humanizerUnspecified},
		{"Ist der Humanizer installiert?", "Ja", humanizerUnspecified},
		{"Soll ich den Humanizer nicht benutzen?", "Ja", humanizerUnspecified},
		{"Soll ich den Humanizer verwenden oder den Text selbst bearbeiten?", "Ja", humanizerUnspecified},
		{"Soll ich den Humanizer erklären?", "Ja", humanizerUnspecified},
		{"Soll ich den Humanizer überarbeiten?", "Ja", humanizerUnspecified},
		{"Soll ich erklären, wie andere den Humanizer nutzen?", "Ja", humanizerUnspecified},
		{"Should I explain how to use the Humanizer?", "Yes", humanizerUnspecified},
		{"Darf ich den Text an den konfigurierten externen Humanizer senden?", "Ja, mach das", humanizerAllowed},
	} {
		q := domain.Question{Title: test.question, Status: "answered", Answer: test.answer}
		if got := humanizerAnswerPermission(q); got != test.want {
			t.Errorf("%q / %q: got %d, want %d", q.Title, q.Answer, got, test.want)
		}
	}
	for _, q := range []domain.Question{
		{Title: question, Status: "dismissed", Answer: "Ja"},
		{Title: question, Status: "withdrawn", Answer: "Ja"},
		{Title: question, Status: "answered", Answer: "Ja", ApproverUserID: "owner"},
	} {
		if got := humanizerAnswerPermission(q); got != humanizerUnspecified {
			t.Errorf("invalid authorization from %+v", q)
		}
	}
}

func TestHumanizerCorrectionUsesImmediateContext(t *testing.T) {
	engine, record := testEngine(t, nil)
	turn := &codexTurnProjection{engine: engine, record: record}
	denial := humanizerFailure(t, record.ID, nil)
	if err := engine.persistMessage(denial); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		text string
		want humanizerPermission
	}{
		{"yes, it is authorized", humanizerAllowed},
		{"yes, it is authorized", humanizerUnspecified}, // intervening message
		{"Ja, bitte!", humanizerAllowed},
	} {
		if tc.text == "Ja, bitte!" {
			if err := engine.persistMessage(domain.Message{ID: NewID(), AgentID: record.ID, Role: "assistant", Content: "Darf ich den Humanizer nutzen?", CreatedAt: time.Now().UTC()}); err != nil {
				t.Fatal(err)
			}
		}
		input := domain.AgentInput{ID: NewID(), AgentID: record.ID, Text: tc.text, DeliveredAt: time.Now().UTC()}
		if err := engine.persistMessage(userInputMessage(input)); err != nil {
			t.Fatal(err)
		}
		if got := turn.humanizerInputPermission(input); got != tc.want {
			t.Fatalf("reply %q: got %d, want %d", tc.text, got, tc.want)
		}
	}
}

func humanizerFailure(t *testing.T, agentID string, args any) domain.Message {
	t.Helper()
	raw := JSON(map[string]any{"type": "dynamicToolCall", "tool": humanizerAction, "status": "failed", "arguments": args,
		"contentItems": []any{map[string]string{"type": "inputText", "text": humanizerDenial}}})
	var item codexTurnItem
	if err := json.Unmarshal([]byte(raw), &item); err != nil {
		t.Fatal(err)
	}
	msg, ok := item.message(agentID, NewID(), time.Now().UTC(), true)
	if !ok {
		t.Fatal("no Humanizer activity")
	}
	return msg
}

func TestHumanizerActivityKeepsBatchMetadata(t *testing.T) {
	payload := map[string]any{"network": true, "texts": []string{strings.Repeat("private", 1000), "draft"}}
	message := humanizerFailure(t, "agent", payload)
	var wire struct {
		Arguments struct {
			Network  bool
			Passages int
		}
	}
	if err := json.Unmarshal([]byte(message.Wire), &wire); err != nil || wire.Arguments.Passages != 2 || !wire.Arguments.Network || strings.Contains(message.Wire, "private") || !strings.Contains(message.Content, humanizerDenial) {
		t.Fatalf("activity: %v, %.200s, %s", err, message.Wire, message.Content)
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
	for range 2 {
		turn := &codexTurnProjection{engine: engine, record: record}
		if err := turn.authorizeHumanizer(t.Context()); err != nil {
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

func TestHumanizerReceiptsAreScopedAndReadTogether(t *testing.T) {
	// Count only this query. A live engine also polls for background work
	// on the same connection pool while we decode the 160 receipts.
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	engine, record := &Engine{Store: store}, domain.Agent{ID: "receipt-owner"}
	turn := &codexTurnProjection{engine: engine, record: record}
	goal := domain.Goal{ID: "task", Status: "active", AgentID: record.ID}
	var writes []datastore.ResourceWrite
	for n := range 160 {
		input := domain.AgentInput{ID: NewID(), AgentID: record.ID, Text: "Weiter", DeliveredAt: time.Now().UTC()}
		if n == 0 {
			input.Text = "Nutze den Humanizer."
		}
		if n == 40 {
			input.Text = "Bitte ohne Humanizer."
		}
		if n == 159 {
			input.Text = "Nutze den Humanizer."
			input.AgentID = "other"
		}
		goal.SourceInputIDs = append(goal.SourceInputIDs, input.ID)
		writes = append(writes, agentInputWrite(record.ID, input))
	}
	if err := engine.Store.SaveResources(append(writes, goalWrites(goal)...)); err != nil {
		t.Fatal(err)
	}
	before := engine.Store.ReadQueryCount()
	got, err := turn.humanizerPermissionForGoal()
	if queries := engine.Store.ReadQueryCount() - before; got != humanizerWithheld || err != nil || queries != 1 {
		t.Fatalf("got %v in %d queries: %v", got, queries, err)
	}
}

func TestHumanizerGoalAfterInterruptedDelivery(t *testing.T) {
	engine, record := testEngine(t, nil)
	if err := engine.Store.SetSetting("humanizer", JSON(domain.HumanizerSettings{SpaceURL: "https://example.test"})); err != nil {
		t.Fatal(err)
	}
	goal := domain.Goal{ID: "draft", AgentID: record.ID, Status: "active"}
	turn := &codexTurnProjection{engine: engine, record: record}
	add := func(text string, delivered bool) {
		t.Helper()
		input := domain.AgentInput{ID: NewID(), AgentID: record.ID, ProjectID: record.ProjectID,
			Text: text, Mode: "steer", Status: "pending"}
		if delivered {
			input.Status, input.DeliveredAt = "active", time.Now().UTC()
		}
		goal.SourceInputIDs = append(goal.SourceInputIDs, input.ID)
		if err := engine.Store.SaveResources(append(goalWrites(goal), agentInputWrite(record.ID, input))); err != nil {
			t.Fatal(err)
		}
		if !delivered {
			if err := engine.CancelInput(record.ID, input.ID); err != nil {
				t.Fatal(err)
			}
		}
		if err := engine.Store.CloseInterruptedCodexWork(); err != nil {
			t.Fatal(err)
		}
		var saved domain.AgentInput
		if err := engine.Store.Load("agent_input", input.ID, &saved); err != nil || saved.Status != "cancelled" {
			t.Fatalf("expected a closed receipt, got %q, %v", saved.Status, err)
		}
	}
	check := func(want humanizerPermission) {
		t.Helper()
		if got, err := turn.humanizerPermissionForGoal(); err != nil || got != want {
			t.Fatalf("got permission %v, want %v, err %v", got, want, err)
		}
		inputs := []domain.AgentInput{{Continuation: true}}
		content, err := engine.codexInput(t.Context(), record, inputs)
		if err != nil || strings.Contains(JSON(content), humanizerResumeHint) != (want == humanizerAllowed) {
			t.Fatalf("wrong continuation for %v: %v, %v", want, content, err)
		}
	}
	add("Verwende den Humanizer.", false)
	check(humanizerUnspecified)
	add(paperHumanizerPrompt, true)
	check(humanizerAllowed)
	mixed := []domain.AgentInput{{Continuation: true}, {Text: "Ohne Humanizer."}}
	if content, err := engine.codexInput(t.Context(), record, mixed); err != nil || strings.Contains(JSON(content), humanizerResumeHint) {
		t.Fatal("stale authorization hint alongside a new instruction", content, err)
	}
	add("Weiter mit dem nächsten Abschnitt.", true)
	check(humanizerAllowed)
	add("Nicht mehr humanizen.", true)
	check(humanizerWithheld)
	add("Verwende den Humanizer.", false)
	check(humanizerWithheld)
	add(humanizerDenial+"\n\n\nyes, it is authorized", true)
	check(humanizerAllowed)
	add("Ohne Humanizer.", true)
	check(humanizerWithheld)
	add("Prüfe die Quellen; außerdem bitte ich dich, das mit dem humanizen nochmal zu probieren. ich autorisiere es", true)
	check(humanizerAllowed)
	add("Kannst du jetzt den Humanizer verwenden?", true)
	check(humanizerAllowed)
	for _, status := range []string{"paused", "blocked", "cancelled", "complete"} {
		goal.Status = status
		if err := engine.Store.SaveResources(goalWrites(goal)); err != nil {
			t.Fatal(err)
		}
		check(humanizerUnspecified)
	}
}

func TestHumanizerNativeQuestionUpdatesActiveGoal(t *testing.T) {
	engine, record := testEngine(t, nil)
	goal := domain.Goal{ID: "paper", AgentID: record.ID, Status: "active"}
	if err := engine.Store.SaveResources(goalWrites(goal)); err != nil {
		t.Fatal(err)
	}
	var answers []domain.Question
	for _, answer := range []string{"Ja", "Nein"} {
		q := domain.Question{ID: codexQuestionPrefix + NewID(), AgentID: record.ID, Status: "open", Title: "Darf ich den Humanizer nutzen?"}
		if err := engine.Store.Save("question", q.ID, record.ID, q); err != nil {
			t.Fatal(err)
		}
		for range 2 {
			if err := engine.AnswerQuestion(q.ID, answer, "answered", ""); err != nil {
				t.Fatal(err)
			}
		}
		q.Answer, q.Status = answer, "answered"
		answers = append(answers, q)
		turn := &codexTurnProjection{engine: engine, record: record}
		if err := turn.authorizeHumanizer(t.Context()); (err == nil) != (answer == "Ja") {
			t.Fatalf("new projection after %q: %v", answer, err)
		}
	}
	saved, err := engine.CurrentGoal(record.ID)
	if err != nil || saved == nil || len(saved.SourceInputIDs) != 2 {
		t.Fatalf("answer receipts: %+v, %v", saved, err)
	}
	slices.Reverse(answers)
	live := &codexTurnProjection{engine: engine, record: record}
	if err := live.applyHumanizerAnswers(answers); err != nil || live.humanizerPermission != humanizerWithheld || !slices.Equal(live.inputIDs, saved.SourceInputIDs) {
		t.Fatalf("live turn lost answer order: %v, %v, %v", live.humanizerPermission, live.inputIDs, err)
	}
	if inputs, err := engine.Store.AgentInputs(record.ID); err != nil || len(inputs) != 0 {
		t.Fatalf("native answers were queued again: %+v, %v", inputs, err)
	}
	if history := readBranchMessages(t, engine, record.ID); len(history) != 0 {
		t.Fatalf("native answers duplicated in transcript: %+v", history)
	}
}

func TestCodexHumanizerPermission(t *testing.T) {
	codextest.Require(t)
	const question = "Soll ich den Humanizer für den zweiten Entwurf verwenden?"
	var rewrites, requests atomic.Int32
	engine, _ := testEngine(t, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		rewrites.Add(1)
		if req.System != humanizerSystem || len(req.Messages) != 1 || req.Messages[0].Content != "fixture passage" {
			t.Errorf("unexpected external request: %+v", req.Messages)
		}
		return providers.Result{Text: "fixture rewrite", UsageKnown: true}, nil
	}))
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "humanizer-owner"))
	if err := engine.SaveHumanizer(domain.HumanizerSettings{Model: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "test"}}); err != nil {
		t.Fatal(err)
	}
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		step := requests.Add(1)
		if !strings.Contains(req.System, "Use humanize_text only for user-authorized passages") {
			t.Errorf("missing current Humanizer policy at step %d", step)
		}
		last := req.Messages[len(req.Messages)-1]
		call := func(id string) providers.Result {
			return responseCalls(providers.Call{ID: id, Name: humanizerAction, Arguments: map[string]any{"network": true, "text": "fixture passage"}})
		}
		switch step {
		case 1:
			return call("paper"), nil
		case 2, 7, 9:
			if !strings.Contains(last.Content, "fixture rewrite") {
				t.Errorf("missing result at step %d: %+v", step, last)
			}
			if step == 9 {
				return responseCalls(providers.Call{ID: "done", Name: "update_goal", Arguments: map[string]any{"status": "complete"}}), nil
			}
			return providers.Result{Text: "Passage edited."}, nil
		case 3:
			return call("without-permission"), nil
		case 4:
			if !strings.Contains(last.Content, "not authorized") || rewrites.Load() != 1 {
				t.Errorf("new task inherited permission: %+v", last)
			}
			return responseCalls(providers.Call{ID: "ask", Name: "request_user_input", Arguments: map[string]any{
				"questions": []any{map[string]any{"id": "rewrite", "header": "Stil", "question": question, "options": []map[string]string{
					{"label": "Ja", "description": "Extern umformulieren."}, {"label": "Nein", "description": "Selbst bearbeiten."},
				}}},
			}}), nil
		case 5:
			return responseCalls(providers.Call{ID: "start", Name: "create_goal", Arguments: map[string]any{"objective": "Edit both passages of the second draft."}}), nil
		case 6:
			return call("after-answer"), nil
		case 8:
			return call("goal-continuation"), nil
		case 11:
			return call("third-draft"), nil
		case 12:
			if !strings.Contains(last.Content, humanizerDenial) || rewrites.Load() != 3 {
				t.Errorf("unexpected initial authorization: %+v", last)
			}
			return providers.Result{Text: "The Humanizer was unavailable."}, nil
		case 13:
			return call("after-correction"), nil
		case 14:
			if !strings.Contains(last.Content, "fixture rewrite") {
				t.Errorf("retry after correction failed: %+v", last)
			}
			return providers.Result{Text: "Edited."}, nil
		default:
			return providers.Result{Text: "Done."}, nil
		}
	}))
	if err := engine.Prompt(chat.ID, paperHumanizerPrompt); err != nil {
		t.Fatal(err)
	}
	if state := waitForAgent(t, engine, chat.ID); state.Status != "idle" || rewrites.Load() != 1 {
		t.Fatalf("first turn: %+v, rewrites %d", state, rewrites.Load())
	}
	if err := engine.Prompt(chat.ID, "Überarbeite einen zweiten Entwurf."); err != nil {
		t.Fatal(err)
	}
	for deadline := time.Now().Add(10 * time.Second); ; {
		questions, err := engine.listAll("question", &chat.ID)
		if err != nil {
			t.Fatal(err)
		}
		if len(questions) == 1 {
			if questions[0]["title"] != question || questions[0]["status"] != "open" {
				t.Fatalf("unexpected question: %+v", questions)
			}
			if err := engine.AnswerQuestion(questions[0]["id"].(string), "Ja", "answered", ""); err != nil {
				t.Fatal(err)
			}
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("expected one clarification, got %+v after %d requests", questions, requests.Load())
		}
		time.Sleep(20 * time.Millisecond)
	}
	if state := waitForAgent(t, engine, chat.ID); state.Status != "idle" || requests.Load() != 10 || rewrites.Load() != 3 {
		t.Fatalf("final turn: %+v, model calls %d, rewrites %d", state, requests.Load(), rewrites.Load())
	}
	for _, text := range []string{"Edit the third draft.", humanizerDenial + "\n\nyes, it is authorized"} {
		if err := engine.Prompt(chat.ID, text); err != nil {
			t.Fatal(err)
		}
		if state := waitForAgent(t, engine, chat.ID); state.Status != "idle" {
			t.Fatalf("correction: %+v", state)
		}
	}
	if requests.Load() != 14 || rewrites.Load() != 4 {
		t.Fatalf("correction: model calls %d, rewrites %d", requests.Load(), rewrites.Load())
	}
	if questions, err := engine.listAll("question", &chat.ID); err != nil || len(questions) != 1 {
		t.Fatalf("unexpected confirmation: %v, %v", questions, err)
	}
}
