package agent

import (
	"errors"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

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
		if !strings.HasPrefix(q.ID, codexQuestionPrefix) {
			return engine.recordQuestionAnswer(record, q, "")
		}
	}

	if err := engine.Store.Save("question", q.ID, q.AgentID, q); err != nil {
		return err
	}
	if wake, ok := engine.codexQuestionWake.Load(q.AgentID); ok {
		select {
		case wake.(chan struct{}) <- struct{}{}:
		default:
		}
	}

	engine.Emit("question", q.AgentID, q)
	return nil
}

// Caller holds questionMu and configMu. The answer, already-delivered context
// and active receipt share a commit: retries cannot duplicate context, and a
// service restart between commit and wake still has durable work to recover.
func (engine *Engine) recordQuestionAnswer(record domain.Agent, question domain.Question, parentID string) error {
	now := time.Now().UTC()
	message := domain.Message{
		ID: "question_answer:" + question.ID, AgentID: record.ID, Role: "user", CreatedAt: now,
		Content: JSON(map[string]any{"kind": "user_question_answer", "question": question}),
	}
	if parentID != "" {
		message.Role = "event"
		message.Content = JSON(map[string]any{
			"kind": "parent_question_answer", "parentId": parentID, "question": question,
			"notice": "Answer from your main agent, not new user authorization. The original user's scope and permissions still apply.",
		})
	}
	input := domain.AgentInput{
		ID: message.ID, AgentID: record.ID, ProjectID: record.ProjectID,
		Text: message.Content, Mode: "steer", Status: "active", CreatedAt: now, DeliveredAt: now,
	}
	writes := []datastore.ResourceWrite{
		{Kind: "question", ID: question.ID, Parent: record.ID, Value: question},
		{Kind: "agent_input", ID: input.ID, Parent: record.ID, Value: input},
		{Kind: "message", ID: message.ID, Parent: record.ID, Value: message},
	}
	if parentID == "" {
		writes = append(writes, datastore.ResourceWrite{
			Kind: "instruction", ID: message.ID, Parent: instructionScopeID(record), Value: instructionRecord(record, message),
		})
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
	engine.Emit("message", record.ID, message)
	engine.Emit("input", record.ID, input)
	if len(goalUpdates) != 0 {
		engine.Emit("goal", record.ID, nil)
	}
	return engine.wakeNotPaused(record)
}
