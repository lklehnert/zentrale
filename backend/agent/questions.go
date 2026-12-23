package agent

import (
	"errors"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

const questionAnswerPrefix = "question_answer:"

func (engine *Engine) AnswerQuestion(id, answer, status, owner string) error {
	engine.questionMu.Lock()
	defer engine.questionMu.Unlock()
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	var q domain.Question
	if err := engine.Store.Load("question", id, &q); err != nil {
		return err
	}

	if owner != "" && q.AgentID != owner {
		return errors.New("question belongs to another agent")
	}

	if q.Status != "open" {
		if owner == "" && q.Status == status && q.Answer == answer {
			return nil // A retried human answer must not append context or wake twice.
		}
		return errors.New("question is already closed")
	}

	if status != "answered" && status != "dismissed" && status != "withdrawn" {
		return errors.New("invalid question state")
	}

	if status == "answered" && strings.TrimSpace(answer) == "" {
		return errors.New("answer is required")
	}

	if len(answer) > 100000 || strings.ContainsRune(answer, 0) {
		return errors.New("answer must contain at most 100000 bytes without NUL")
	}

	q.Status = status
	q.Answer = answer
	if owner == "" {
		var record domain.Agent
		if err := engine.Store.Load("agent", q.AgentID, &record); err != nil {
			return err
		}
		if record.Role != "main" || record.ParentID != "" {
			return errors.New("human answers must target a main agent")
		}
		if !strings.HasPrefix(q.ID, codexQuestionPrefix) || humanizerAnswerPermission(q) != humanizerUnspecified {
			return engine.recordQuestionAnswer(record, q)
		}
	}

	if err := engine.Store.Save("question", q.ID, q.AgentID, q); err != nil {
		return err
	}
	engine.wakeCodexQuestion(q.AgentID)
	engine.Emit("question", q.AgentID, q)
	return nil
}

func (engine *Engine) wakeCodexQuestion(agentID string) {
	if wake, ok := engine.codexQuestionWake.Load(agentID); ok {
		select {
		case wake.(chan struct{}) <- struct{}{}:
		default:
		}
	}
}

// Caller holds questionMu and configMu. The answer, already-delivered context
// and active receipt share a commit: retries cannot duplicate context, and a
// service restart between commit and wake still has durable work to recover.
func (engine *Engine) recordQuestionAnswer(record domain.Agent, question domain.Question) error {
	now := time.Now().UTC()
	message := domain.Message{
		ID: questionAnswerPrefix + question.ID, AgentID: record.ID, Role: "user", CreatedAt: now,
		Content: JSON(map[string]any{"kind": "user_question_answer", "question": question}),
	}
	input := domain.AgentInput{
		ID: message.ID, AgentID: record.ID, ProjectID: record.ProjectID,
		Text: message.Content, Mode: "steer", Status: "active", CreatedAt: now, DeliveredAt: now,
	}
	// Codex delivers its own answers. Keep a completed receipt for goal authorization
	// without enqueueing the text or duplicating it in the transcript.
	native := strings.HasPrefix(question.ID, codexQuestionPrefix)
	if native {
		input.Status = "completed"
	}
	writes := []datastore.ResourceWrite{
		{Kind: "question", ID: question.ID, Parent: record.ID, Value: question},
		agentInputWrite(record.ID, input),
	}
	if !native {
		writes = append(writes, datastore.ResourceWrite{Kind: "message", ID: message.ID, Parent: record.ID, Value: message})
	}
	goalUpdates, err := engine.goalInputWrites(record.ID, []string{input.ID})
	if err != nil {
		return err
	}
	writes = append(writes, goalUpdates...)
	if err := engine.Store.SaveResources(writes); err != nil {
		return err
	}

	engine.Emit("question", record.ID, question)
	if len(goalUpdates) != 0 {
		engine.Emit("goal", record.ID, nil)
	}
	if native {
		engine.wakeCodexQuestion(record.ID)
		return nil
	}
	engine.Emit("message", record.ID, message)
	engine.Emit("input", record.ID, input)
	return engine.wakeNotPaused(record)
}
