package agent

import (
	"context"
	"errors"
	"slices"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

const maximumSideExchanges = 64

type SideExchange struct {
	ID        string    `json:"id"`
	Question  string    `json:"question"`
	Answer    string    `json:"answer"`
	CreatedAt time.Time `json:"createdAt"`
}

type attachedSideThread struct {
	ID        string    `json:"id"`
	OwnerID   string    `json:"ownerId"`
	AgentID   string    `json:"agentId"`
	ProjectID string    `json:"projectId"`
	UpdatedAt time.Time `json:"updatedAt"`

	Inherited []map[string]any `json:"inherited"`
	Exchanges []SideExchange   `json:"exchanges"`
}

func (engine *Engine) sideThreadAccess(ownerID string, focus domain.Agent, write bool) error {
	var project domain.Project
	if ownerID == "" || focus.ChatOwnerID != "" || focus.ProjectID == "" ||
		engine.Store.Load("project", focus.ProjectID, &project) != nil || !project.HasMember(ownerID) ||
		(write && !project.CanWrite(ownerID)) {
		return errors.New("side conversation is unavailable")
	}
	_, err := engine.publicThreadRoot(focus)
	return err
}

// OpenAttachedSide opts into a durable, account-owned side thread. The
// ordinary OpenSide path stays temporary.
func (engine *Engine) OpenAttachedSide(ctx context.Context, ownerID, focusID, threadID string) (*SideSession, error) {
	if ownerID == "" || (threadID != "new" && !inputIDPattern.MatchString(threadID)) {
		return nil, errors.New("a valid owner and side conversation ID are required")
	}
	return engine.openSide(ctx, focusID, ownerID, threadID)
}

func (engine *Engine) loadSideThread(ownerID string, focus domain.Agent, id string) (*attachedSideThread, error) {
	var thread attachedSideThread
	if engine.Store.Load("side_thread", id, &thread) != nil || thread.OwnerID != ownerID ||
		thread.AgentID != focus.ID || thread.ProjectID != focus.ProjectID {
		return nil, errors.New("side conversation is unavailable")
	}
	return &thread, nil
}

func (engine *Engine) ListSideThreads(ownerID, focusID string, limit, offset int) ([]map[string]any, error) {
	var focus domain.Agent
	if err := engine.Store.Load("agent", focusID, &focus); err != nil {
		return nil, err
	}
	if err := engine.sideThreadAccess(ownerID, focus, false); err != nil {
		return nil, err
	}
	if limit < 1 || limit > 50 || offset < 0 || offset > 1000000 {
		return nil, errors.New("invalid side conversation page")
	}
	return engine.Store.SideThreads(ownerID, focusID, limit, offset)
}

func (engine *Engine) SideThreadExchanges(ownerID, focusID, threadID string, limit, offset int) ([]SideExchange, error) {
	var focus domain.Agent
	if err := engine.Store.Load("agent", focusID, &focus); err != nil {
		return nil, err
	}
	if err := engine.sideThreadAccess(ownerID, focus, false); err != nil {
		return nil, err
	}
	thread, err := engine.loadSideThread(ownerID, focus, threadID)
	if err != nil {
		return nil, err
	}
	if limit < 1 || limit > maximumSideExchanges || offset < 0 || offset > maximumSideExchanges {
		return nil, errors.New("invalid side exchange page")
	}
	first := min(offset, len(thread.Exchanges))
	end := min(first+limit, len(thread.Exchanges))
	return thread.Exchanges[first:end], nil
}

func (engine *Engine) DeleteSideThread(ownerID, focusID, threadID string) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	var focus domain.Agent
	if err := engine.Store.Load("agent", focusID, &focus); err != nil {
		return err
	}
	if err := engine.sideThreadAccess(ownerID, focus, false); err != nil {
		return err
	}
	if _, err := engine.loadSideThread(ownerID, focus, threadID); err != nil {
		return err
	}
	if _, active := engine.openSideThreads.Load(threadID); active {
		return errors.New("close this side conversation before removing it")
	}
	return engine.Store.Remove("side_thread", threadID)
}

func (session *SideSession) ThreadID() string {
	if session.attached != nil {
		return session.attached.ID
	}
	return ""
}

func (session *SideSession) RecentExchanges() []SideExchange {
	session.mu.Lock()
	defer session.mu.Unlock()
	if session.attached == nil {
		return nil
	}
	exchanges := session.attached.Exchanges
	return slices.Clone(exchanges[max(0, len(exchanges)-8):])
}

func (session *SideSession) restoreSideHistory() {
	session.history = nil
	for _, exchange := range session.attached.Exchanges {
		session.history = append(session.history, domain.Message{Role: "user", Content: exchange.Question},
			domain.Message{Role: "assistant", Content: exchange.Answer})
	}
}

func (session *SideSession) saveSideExchange(ctx context.Context, focus domain.Agent, requestID, question, answer string) error {
	thread := session.attached
	if err := session.engine.sideThreadAccess(thread.OwnerID, focus, true); err != nil {
		return err
	}
	exchange := SideExchange{ID: requestID, Question: question, Answer: answer, CreatedAt: time.Now().UTC()}
	saved, err := session.engine.Store.AppendSideExchange(ctx, thread.ID, thread.OwnerID, thread.AgentID, len(thread.Exchanges), exchange, exchange.CreatedAt)
	if err != nil || !saved {
		// A canceled write may already have reached SQLite. Reload the
		// receipt so an explicit retry of this ID will not resample it.
		if latest, loadErr := session.engine.loadSideThread(thread.OwnerID, focus, thread.ID); loadErr == nil {
			thread.Exchanges = latest.Exchanges
			session.restoreSideHistory()
		}
		if err != nil {
			return err
		}
		return errors.New("this side conversation changed; retry with the same request ID")
	}
	thread.Exchanges = append(thread.Exchanges, exchange)
	return nil
}
