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
		return errors.New("Humanizer use is not authorized for this request. No text was sent. Continue without it and respect any refusal")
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
		if input.AgentID != turn.record.ID || input.DeliveredAt.IsZero() || input.Status == "cancelled" {
			continue
		}
		if permission := humanizerPromptPermission(input); permission != humanizerUnspecified {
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
	humanizerToolName = `(?:humanizer|humanize_text)\b`
	humanizerObject   = `(?:(?:den|dem|das|the) )?(?:(?:konfigurierten|configured) )?(?:(?:externen|external) )?` + humanizerToolName
	humanizerUseVerb  = `(?:nutzen|verwenden|benutzen|einsetzen)`
	humanizerVia      = `(?:durch|mit|an|via|through|using|with|to) ` + humanizerObject
	humanizerPassVerb = `(?:jagen|schicken|senden|laufen lassen|überarbeiten|umschreiben)\b`
)

var (
	humanizerName     = regexp.MustCompile(`\b` + humanizerToolName)
	humanizerBoundary = regexp.MustCompile(`[.!;]+(?:\s+|$)`)
	humanizerLead     = regexp.MustCompile(`^(?:(?:ja|yes|ok|okay|bitte|please|jetzt|nun|nochmal|nochmals|dann|danach|anschließend|dafür|dazu|auch|gerne|ruhig|und|now|then|also|and),? )+`)
	humanizerLimit    = regexp.MustCompile(`\b(?:nein|nicht|kein(?:e|en|er|es|em)?|nie|niemals|ohne|stopp?|abbrechen|widerrufe|verboten|wenn|falls|sofern|außer|aber|no|not|never|don't|without|cancel|revoke|if|unless|but|instead|oder|or)\b`)
	humanizerPleaseDE = regexp.MustCompile(`^(?:kannst|könntest|würdest) du bitte `)
	humanizerPleaseEN = regexp.MustCompile(`^(?:can|could|would) you please `)
	humanizerCommands = []*regexp.Regexp{
		// Use the tool directly or pass text through it.
		regexp.MustCompile(`^(?:nutze?|verwende|benutze?|use|run|invoke|call) (?:(?:bitte|nochmal|nochmals|dafür|dazu|jetzt|auch|gerne|ruhig|please) )*` + humanizerObject),
		regexp.MustCompile(`^(?:haue?|jage?|schicke?|sende|lasse?|ziehe?|gib|bearbeite|überarbeite|formuliere|run|put|pass|send|feed|rewrite|process) (?:[^:]* )?` + humanizerVia),
		regexp.MustCompile(`^(?:den|das|die|diesen|diese|dieses|alles) [^:,]*\b` + humanizerVia + ` ` + humanizerPassVerb + `$`),
		regexp.MustCompile(`^` + humanizerObject + ` (?:bitte )?` + humanizerUseVerb + `$`),
		// Explicit permission, including German verb-final constructions.
		regexp.MustCompile(`^(?:du (?:darfst|kannst|sollst)|ich (?:erlaube|gestatte) (?:es )?dir) [^:,]*\b` + humanizerToolName + `[^:]*\b` + humanizerUseVerb + `\b`),
		regexp.MustCompile(`^du (?:darfst|kannst|sollst) [^:,]*\b` + humanizerVia + `[^:]*\b` + humanizerPassVerb),
		regexp.MustCompile(`^(?:ich (?:erlaube|genehmige) (?:dir )?(?:die (?:nutzung|verwendung) (?:des |von )?)?|you (?:can|may) use |i (?:allow|authorize|approve) (?:the use of |you to use )?)` + humanizerObject),
		regexp.MustCompile(`^(?:der )?` + humanizerObject + ` (?:ist |is )?(?:erlaubt|genehmigt|freigegeben|approved|allowed)\b`),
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

func humanizerInstruction(text string) humanizerPermission {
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
	switch answer {
	case "ja", "ja bitte", "ja, bitte", "ja gerne", "ja, gerne", "gerne", "ja, mach das", "ja, darfst du", "darfst du",
		"yes", "yes please", "yes, please", "ok", "okay", "humanizer", "den humanizer", "ja, humanizer",
		"senden", "bitte senden", "freigeben", "genehmigt", "freigegeben", "send", "please send", "approve", "i approve", "go ahead":
		return humanizerAllowed
	}
	return humanizerWithheld
}
