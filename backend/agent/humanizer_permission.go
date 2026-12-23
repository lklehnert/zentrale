package agent

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"regexp"
	"slices"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const humanizerInstructions = `Use humanize_text only when the user explicitly requests or permits the external Humanizer in a message or an answer to a clarification. That permission covers the requested passages and batches for this turn or active goal until withdrawn. Do not ask again or display a send preview. Without permission, work without the Humanizer. If clarification is necessary, ask a normal, brief question about using the Humanizer, without including the text.`

const humanizerDenial = "Humanizer use is not authorized for this request. No text was sent. Continue without it and respect any refusal"

const humanizerResumeHint = "[Zentrale] The user's messages for this active goal currently authorize humanize_text within their requested scope. If requested rewrites are still pending after an earlier permission denial, call humanize_text with network=true on the next unfinished batch now. Do not infer a current outage from an old denial, repeat successful batches or override later user instructions."

type humanizerPermission uint8

const (
	humanizerUnspecified humanizerPermission = iota
	humanizerAllowed
	humanizerWithheld
)

func (turn *codexTurnProjection) authorizeHumanizer(ctx context.Context) error {
	permission := turn.humanizerPermission
	if permission == humanizerUnspecified {
		var err error
		permission, err = turn.humanizerPermissionForGoal()
		if err != nil {
			return err
		}
	}
	if permission != humanizerAllowed {
		return errors.New(humanizerDenial)
	}
	return ctx.Err()
}

func (turn *codexTurnProjection) humanizerPermissionForGoal() (humanizerPermission, error) {
	goal, err := turn.engine.CurrentGoal(turn.record.ID)
	if err != nil || goal == nil || goal.Status != "active" {
		return humanizerUnspecified, err
	}
	// The sources are durable receipts for admitted user messages, in order.
	// An agent-authored goal or a continuation cannot grant permission.
	for _, id := range slices.Backward(goal.SourceInputIDs) {
		var input domain.AgentInput
		if err := turn.engine.Store.Load("agent_input", id, &input); err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				continue
			}
			return humanizerUnspecified, err
		}
		// CancelInput only cancels undelivered prompts. Recovery also closes
		// delivered receipts as "cancelled" to prevent replay. Their user
		// instructions, including withdrawals, still apply to this active goal.
		if input.AgentID != turn.record.ID || input.DeliveredAt.IsZero() {
			continue
		}
		if permission := turn.humanizerInputPermission(input); permission != humanizerUnspecified {
			return permission, nil
		}
	}
	return humanizerUnspecified, nil
}

// Codex expects answers in display order. Authorization follows the order in
// which the user answered, including for a goal created after this question.
func (turn *codexTurnProjection) applyHumanizerAnswers(answers []domain.Question) error {
	var inputs []domain.AgentInput
	for _, answer := range answers {
		if humanizerAnswerPermission(answer) == humanizerUnspecified {
			continue
		}
		var input domain.AgentInput
		if err := turn.engine.Store.Load("agent_input", questionAnswerPrefix+answer.ID, &input); err != nil {
			return err
		}
		if input.AgentID != turn.record.ID || input.DeliveredAt.IsZero() {
			return errors.New("invalid Humanizer answer receipt")
		}
		inputs = append(inputs, input)
	}
	slices.SortStableFunc(inputs, func(a, b domain.AgentInput) int { return a.DeliveredAt.Compare(b.DeliveredAt) })
	for _, input := range inputs {
		turn.humanizerPermission = humanizerPromptPermission(input)
		turn.inputIDs = append(turn.inputIDs, input.ID)
	}
	return nil
}

// Match an action and the named tool in the same instruction. A mention in
// surrounding prose or an affirmative answer to another question isn't enough.
const (
	humanizerToolName = `(?:humanizers?|humanizen|humanize_text)\b`
	humanizerObject   = `(?:(?:den|dem|das|the) )?(?:(?:konfigurierten|configured) )?(?:(?:externen|external) )?` + humanizerToolName
	humanizerUseVerb  = `(?:nutzen|verwenden|benutzen|einsetzen)`
	humanizerVia      = `(?:durch|mit|an|via|through|using|with|to) ` + humanizerObject
	humanizerPassVerb = `(?:jagen|schicken|senden|laufen lassen|überarbeiten|umschreiben)\b`
	humanizerAgainDE  = `(?:noch ?mals?|noch einmal|erneut|wieder)`
)

var (
	humanizerName     = regexp.MustCompile(`\b` + humanizerToolName)
	humanizerBoundary = regexp.MustCompile(`[.!;]+(?:\s+|$)`)
	humanizerLead     = regexp.MustCompile(`^(?:(?:ja|yes|ok|okay|bitte|please|jetzt|nun|nochmal|nochmals|dann|danach|anschließend|dafür|dazu|auch|gerne|ruhig|und|now|then|also|and),? )+`)
	humanizerLimit    = regexp.MustCompile(`\b(?:nein|nicht|kein(?:e|en|er|es|em)?|nie|niemals|ohne|stopp?|abbrechen|widerrufe|verboten|wenn|falls|sofern|außer|aber|no|not|never|don't|without|cancel|revoke|if|unless|but|instead|oder|or)\b`)
	humanizerPleaseDE = regexp.MustCompile(`^(?:kannst|könntest|würdest) du bitte `)
	humanizerPleaseEN = regexp.MustCompile(`^(?:can|could|would) you please `)
	// Require a concrete action. A general question about availability or
	// an unrelated "ich autorisiere es" cannot authorize a transfer.
	humanizerTimedRequestDE = regexp.MustCompile(`^(?:kannst|könntest|würdest) du (?:jetzt|nun|` + humanizerAgainDE +
		`) (?:bitte )?` + humanizerObject + ` ` + humanizerUseVerb + `\??$`)
	humanizerRetryDE = regexp.MustCompile(`^(?:(?:außerdem|ausserdem|zusätzlich|auch|dann) )?(?:ich bitte dich|bitte ich dich),? ` +
		`(?:das |es )?(?:` + humanizerAgainDE + ` )?mit ` + humanizerObject + ` (?:` + humanizerAgainDE + ` )?zu (?:probieren|versuchen)$`)
	humanizerPermissionDE = regexp.MustCompile(`^(?:ich (?:autorisiere|erlaube|genehmige) (?:es|das)|(?:das|es) ist (?:nicht )?(?:autorisiert|erlaubt|genehmigt))\b`)
	humanizerCommands     = []*regexp.Regexp{
		// Use the tool directly or pass text through it.
		regexp.MustCompile(`^(?:nutze?|verwende|benutze?|use|run|invoke|call) (?:(?:bitte|nochmal|nochmals|dafür|dazu|jetzt|auch|gerne|ruhig|please) )*` + humanizerObject),
		regexp.MustCompile(`^(?:probiere?|versuche?) (?:es |das )?(?:` + humanizerAgainDE + ` )?mit ` + humanizerObject + `(?: ` + humanizerAgainDE + `)?$`),
		regexp.MustCompile(`^(?:haue?|jage?|schicke?|sende|lasse?|ziehe?|gib|bearbeite|überarbeite|formuliere|run|put|pass|send|feed|rewrite|process) (?:[^:]* )?` + humanizerVia),
		regexp.MustCompile(`^(?:den|das|die|diesen|diese|dieses|alles) [^:,]*\b` + humanizerVia + ` ` + humanizerPassVerb + `$`),
		regexp.MustCompile(`^` + humanizerObject + ` (?:bitte )?` + humanizerUseVerb + `$`),
		// Explicit permission, including German verb-final constructions.
		regexp.MustCompile(`^(?:du (?:darfst|kannst|sollst)|ich (?:erlaube|gestatte) (?:es )?dir) [^:,]*\b` + humanizerToolName + `[^:]*\b` + humanizerUseVerb + `\b`),
		regexp.MustCompile(`^du (?:darfst|kannst|sollst) [^:,]*\b` + humanizerVia + `[^:]*\b` + humanizerPassVerb),
		regexp.MustCompile(`^(?:ich (?:erlaube|genehmige|autorisiere) (?:dir )?(?:die (?:nutzung|verwendung) (?:des |von )?)?|you (?:can|may|are authori[sz]ed to) use |i (?:allow|authori[sz]e|approve) (?:the use of |you to use )?)` + humanizerObject),
		regexp.MustCompile(`^(?:der |die (?:nutzung|verwendung) (?:des |von )?|(?:the )?use of )?` + humanizerObject + ` (?:use )?(?:ist |is )?(?:erlaubt|genehmigt|freigegeben|autorisiert|approved|allowed|authori[sz]ed)\b`),
		regexp.MustCompile(`^` + humanizerObject + ` (?:darfst|kannst|sollst) du (?:[^:]* )?` + humanizerUseVerb + `\b`),
	}
)

func humanizerPromptPermission(input domain.AgentInput) humanizerPermission {
	if input.Continuation || shortChatEmailInput(input) {
		return humanizerUnspecified
	}
	// Only server-created answer receipts have this reserved ID format. Never
	// interpret a question or an options list pasted into a prompt as consent.
	if id, ok := strings.CutPrefix(input.ID, questionAnswerPrefix); ok {
		var receipt struct {
			Kind     string
			Question domain.Question
		}
		if json.Unmarshal([]byte(input.Text), &receipt) != nil || receipt.Kind != "user_question_answer" ||
			receipt.Question.ID != id || receipt.Question.AgentID != input.AgentID {
			return humanizerUnspecified
		}
		return humanizerAnswerPermission(receipt.Question)
	}
	return humanizerInstruction(input.Text)
}

// A standalone reply needs an unambiguous antecedent. Use the message directly
// before this particular user receipt, even when replaying an active goal.
func (turn *codexTurnProjection) humanizerInputPermission(input domain.AgentInput) humanizerPermission {
	permission := humanizerPromptPermission(input)
	if permission != humanizerUnspecified || input.Continuation || shortChatEmailInput(input) ||
		strings.HasPrefix(input.ID, questionAnswerPrefix) || input.ID == "" || input.AgentID != turn.record.ID ||
		!humanizerConfirmation(input.Text) && !humanizerRefusal(input.Text) {
		return permission
	}
	messages, err := turn.engine.Store.MessagesBefore(input.AgentID, 1, input.ID)
	if err != nil || len(messages) == 0 {
		return humanizerUnspecified
	}
	previous := messages[0]
	content, _ := previous["content"].(string)
	if previous["role"] == "assistant" && asksToUseHumanizer(content) {
		if humanizerRefusal(input.Text) {
			return humanizerWithheld
		}
		return humanizerAllowed
	}
	var result struct{ Error string }
	if previous["role"] == "tool" && previous["toolName"] == humanizerAction &&
		json.Unmarshal([]byte(content), &result) == nil && result.Error == humanizerDenial {
		return humanizerCorrection(input.Text)
	}
	return humanizerUnspecified
}

func humanizerReply(text string) string {
	answer := strings.ToLower(strings.Join(strings.Fields(text), " "))
	return strings.ReplaceAll(strings.TrimRight(answer, ".!"), ", ", " ")
}

func humanizerRefusal(text string) bool {
	switch humanizerReply(text) {
	case "nein", "nein danke", "doch nicht", "nicht senden", "no", "no thanks", "don't send":
		return true
	}
	return false
}

func humanizerConfirmation(text string) bool {
	switch humanizerReply(text) {
	case "ja", "ja bitte", "ja gerne", "gerne", "ja mach das", "ja darfst du", "darfst du",
		"yes", "yes please", "ok", "okay", "humanizer", "den humanizer", "ja humanizer",
		"senden", "bitte senden", "send", "please send", "go ahead":
		return true
	}
	return humanizerCorrection(text) == humanizerAllowed
}

// A bare yes after a negative diagnostic could also agree with the refusal.
// Require the correction itself to contain explicit permission.
func humanizerCorrection(text string) humanizerPermission {
	switch humanizerReply(text) {
	case "freigeben", "genehmigt", "freigegeben", "approve", "i approve",
		"yes it is authorized", "yes it is authorised", "it is authorized", "it is authorised", "authorized", "authorised",
		"yes i authorize it", "i authorize it", "ja das ist autorisiert", "ja ist autorisiert", "ist autorisiert", "autorisiert",
		"ja das ist genehmigt", "ja das ist erlaubt", "ja ist erlaubt", "ja ist freigegeben":
		return humanizerAllowed
	}
	if humanizerRefusal(text) {
		return humanizerWithheld
	}
	return humanizerUnspecified
}

func humanizerInstruction(text string) humanizerPermission {
	// Users sometimes copy the server's rejection above their correction. Only
	// strip that exact diagnostic, never an arbitrary negative instruction.
	if reply, ok := strings.CutPrefix(strings.TrimSpace(text), humanizerDenial); ok {
		text = strings.TrimSpace(strings.TrimPrefix(reply, "."))
		if permission := humanizerCorrection(text); permission != humanizerUnspecified {
			return permission
		}
	}
	// Keep quoted material, code and pasted text following an introduction out
	// of the decision. A constraint on a separate sentence (e.g. "Do not change
	// citations") need not negate the instruction to rewrite.
	text = strings.ToLower(strings.ReplaceAll(text, "’", "'"))
	if !humanizerName.MatchString(text) {
		return humanizerUnspecified
	}
	permission := humanizerUnspecified
	for line := range strings.SplitSeq(text, "\n") {
		line = strings.Join(strings.Fields(line), " ")
		if strings.HasPrefix(line, "```") || strings.HasPrefix(line, "~~~") || strings.HasPrefix(line, ">") {
			break
		}
		for _, sentence := range humanizerBoundary.Split(line, -1) {
			if !humanizerName.MatchString(sentence) {
				// A qualification can follow a request in a separate sentence.
				if permission == humanizerAllowed && humanizerPermissionDE.MatchString(sentence) && humanizerLimit.MatchString(sentence) {
					return humanizerWithheld
				}
				continue
			}
			if humanizerLimit.MatchString(sentence) {
				return humanizerWithheld
			}
			if humanizerCommand(sentence) {
				permission = humanizerAllowed
			}
		}
		if strings.HasSuffix(line, ":") {
			break
		}
	}
	return permission
}

func humanizerCommand(sentence string) bool {
	if humanizerRetryDE.MatchString(sentence) || humanizerTimedRequestDE.MatchString(sentence) {
		return true
	}
	command := humanizerLead.ReplaceAllString(sentence, "")
	if prefix := humanizerPleaseDE.FindString(command); prefix != "" {
		command = "du darfst " + strings.TrimSuffix(strings.TrimPrefix(command, prefix), "?")
	} else if prefix := humanizerPleaseEN.FindString(command); prefix != "" {
		command = strings.TrimSuffix(strings.TrimPrefix(command, prefix), "?")
	}
	if strings.ContainsAny(command, "?\"„“”«»`") {
		return false
	}
	return slices.ContainsFunc(humanizerCommands, func(pattern *regexp.Regexp) bool {
		return pattern.MatchString(command)
	})
}

var (
	humanizerQuestionDE = regexp.MustCompile(`^(?:(?:soll|darf|kann) ich|(?:möchtest|willst) du(?:,? dass ich)?|sollen wir) `)
	humanizerQuestionEN = regexp.MustCompile(`^(?:should i|may i|can i|would you like me to|do you want me to) `)
	humanizerChoice     = regexp.MustCompile(`^(?:(?:ja|yes),? )?(?:mit|with) ` + humanizerObject + `(?: bitte)?$`)
)

// Interpret a short answer only for a single positive question about the
// action itself. Use the same command grammar as for a direct instruction.
func asksToUseHumanizer(title string) bool {
	question := strings.TrimSuffix(strings.ToLower(strings.Join(strings.Fields(title), " ")), "?")
	if !humanizerName.MatchString(question) || humanizerLimit.MatchString(question) || strings.ContainsAny(question, ".!;?") {
		return false
	}
	if prefix := humanizerQuestionDE.FindString(question); prefix != "" {
		action := strings.TrimPrefix(question, prefix)
		if strings.HasSuffix(prefix, "dass ich ") && strings.HasSuffix(action, "e") {
			action += "n" // "dass ich … nutze" → "du darfst … nutzen"
		}
		return humanizerCommand("du darfst " + action)
	}
	if prefix := humanizerQuestionEN.FindString(question); prefix != "" {
		return humanizerCommand(strings.TrimPrefix(question, prefix))
	}
	return false
}

func humanizerAnswerPermission(q domain.Question) humanizerPermission {
	if q.Status != "answered" || q.ApproverUserID != "" {
		return humanizerUnspecified
	}
	answer := strings.ToLower(strings.TrimSpace(q.Answer))
	answer = strings.TrimRight(answer, ".! ")
	answer = strings.TrimSuffix(strings.TrimSuffix(answer, " (recommended)"), " (empfohlen)")
	if permission := humanizerInstruction(answer); permission != humanizerUnspecified {
		return permission
	}
	if humanizerChoice.MatchString(answer) {
		return humanizerAllowed
	}
	if !asksToUseHumanizer(q.Title) {
		return humanizerUnspecified
	}
	if humanizerConfirmation(answer) {
		return humanizerAllowed
	}
	return humanizerWithheld
}
