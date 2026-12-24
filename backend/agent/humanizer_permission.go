package agent

/*
#include "libzentrale_engine.h"
unsigned char zentrale_humanizer(_GoString_ text, _GoString_ context, _GoString_ question, _GoString_ denial);
*/
import "C"

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const humanizerDenial = "Humanizer use is not authorized for this request. No text was sent. Continue without it and respect any refusal"

const humanizerResumeHint = "[Zentrale] User authorized humanize_text for this goal. Continue pending batches with network=true unless later instructions supersede this."

type humanizerPermission uint8

const (
	humanizerUnspecified humanizerPermission = iota
	humanizerAllowed
	humanizerWithheld
	humanizerNeedsContext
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
	inputs, err := turn.engine.Store.ActiveGoalInputs(turn.record.ID)
	if err != nil {
		return humanizerUnspecified, err
	}
	for _, input := range slices.Backward(inputs) {
		// CancelInput only cancels undelivered prompts. Recovery also closes
		// delivered receipts as "cancelled" to prevent replay. Their user
		// instructions, including withdrawals, still apply to this active goal.
		if input.DeliveredAt.IsZero() {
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
	var ids []string
	for _, answer := range answers {
		if humanizerAnswerPermission(answer) != humanizerUnspecified {
			ids = append(ids, questionAnswerPrefix+answer.ID)
		}
	}
	inputs, err := turn.engine.Store.InputReceipts(turn.record.ID, ids)
	if err != nil {
		return err
	}
	if len(inputs) != len(ids) || slices.ContainsFunc(inputs, func(v domain.AgentInput) bool { return v.DeliveredAt.IsZero() }) {
		return errors.New("invalid Humanizer answer receipt")
	}
	slices.SortStableFunc(inputs, func(a, b domain.AgentInput) int { return a.DeliveredAt.Compare(b.DeliveredAt) })
	for _, input := range inputs {
		turn.humanizerPermission = humanizerPromptPermission(input)
		turn.inputIDs = append(turn.inputIDs, input.ID)
	}
	return nil
}

func classifyHumanizer(text, context, question string) humanizerPermission {
	return humanizerPermission(C.zentrale_humanizer(text, context, question, humanizerDenial))
}

func humanizerAnswerPermission(q domain.Question) humanizerPermission {
	if q.Status != "answered" || q.ApproverUserID != "" {
		return humanizerUnspecified
	}
	return classifyHumanizer(q.Answer, "answer", q.Title)
}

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
	return classifyHumanizer(input.Text, "prompt", "")
}

func (turn *codexTurnProjection) humanizerInputPermission(input domain.AgentInput) humanizerPermission {
	permission := humanizerPromptPermission(input)
	if permission != humanizerNeedsContext {
		return permission
	}
	// A standalone reply refers only to the message preceding this receipt.
	if input.ID == "" || input.AgentID != turn.record.ID {
		return humanizerUnspecified
	}
	messages, err := turn.engine.Store.MessagesBefore(input.AgentID, 1, input.ID)
	if err != nil || len(messages) == 0 {
		return humanizerUnspecified
	}
	previous := messages[0]
	content, _ := previous["content"].(string)
	if previous["role"] == "assistant" {
		return classifyHumanizer(input.Text, "assistant", content)
	}
	var result struct{ Error string }
	if previous["role"] == "tool" && previous["toolName"] == humanizerAction &&
		json.Unmarshal([]byte(content), &result) == nil && result.Error == humanizerDenial {
		return classifyHumanizer(input.Text, "denied", "")
	}
	return humanizerUnspecified
}
