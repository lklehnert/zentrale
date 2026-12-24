package agent

/*
#include "libzentrale_engine.h"
#include <stdbool.h>
typedef struct { const char *ptr; size_t len; } Prompt;
Prompt zentrale_base(void);
char *zentrale_guidance(_GoString_ names, bool temporary, bool mail, bool web, bool configured);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

const codexQuestionPrefix = "codex-question-"

func codexToolSpec(tool providers.Tool) map[string]any {
	return map[string]any{"name": tool.Name, "description": tool.Description, "inputSchema": tool.Schema}
}

func (engine *Engine) codexTools(record domain.Agent, providerSearch, providerFetch bool) []providers.Tool {
	var tools []providers.Tool
	if record.ChatOwnerID == "" {
		tools = engine.withHumanizerTool([]providers.Tool{{
			Name: "attachment_restore", Description: "Make a historical Zentrale attachment from this conversation readable in the project MicroVM. Returns its current VM path.",
			Schema: objectSchema(map[string]any{"id": textProperty("Historical attachment ID from the conversation")}, "id"),
		}})
	} else {
		tools = engine.shortChatTools(record.ID)
	}
	return append(tools, webTools(providerSearch, providerFetch)...)
}

func webTools(providerSearch, providerFetch bool) []providers.Tool {
	var tools []providers.Tool
	if !providerSearch {
		tools = append(tools, providers.Tool{Name: "web_search", Description: "Search the public web for current information.",
			Schema: objectSchema(map[string]any{
				"query": textProperty(publicSearchQueryHelp),
				"exact": map[string]any{"type": "boolean", "description": publicSearchExactHelp},
			}, "query")})
	}
	if !providerFetch {
		tools = append(tools, providers.Tool{Name: "web_read", Description: "Read text and links from a public web page.",
			Schema: objectSchema(map[string]any{"url": textProperty("Public HTTP(S) URL without passwords, access tokens or private data")}, "url")})
	}
	return tools
}

func (turn *codexTurnProjection) callTool(ctx context.Context, message codexproxy.Message) error {
	var request struct {
		Tool      string
		Namespace *string
		Arguments map[string]any
	}
	if err := json.Unmarshal(message.Params, &request); err != nil {
		return turn.client.Reject(message)
	}
	if request.Namespace != nil && *request.Namespace != "" {
		return turn.client.Reject(message)
	}

	var result any
	var failure error
	if !turn.hasCodexTool(request.Tool) {
		failure = errors.New("that tool is unavailable in this chat")
	} else if request.Tool == "web_search" || request.Tool == "web_read" {
		turn.engine.setRunState(turn.record.ID, request.Tool, nil)
		result, failure = turn.web.call(ctx, request.Tool, request.Arguments)
	} else if request.Tool == humanizerAction {
		result, failure = turn.humanize(ctx, request.Arguments)
	} else if request.Tool == "attachment_restore" {
		attachment, _, err := turn.engine.Store.Attachment(turn.record.ID, stringArg(request.Arguments, "id"))
		if err != nil {
			failure = errors.New("attachment not found in this conversation")
		} else {
			staged, _, err := turn.engine.restoreMessageAttachment(ctx, turn.record, attachment)
			result, failure = staged.Path, err
		}
	} else if turn.record.ChatOwnerID != "" {
		result, failure = turn.engine.shortChatTool(ctx, turn.record, providers.Call{Name: request.Tool, Arguments: request.Arguments})
	}
	turn.engine.setRunState(turn.record.ID, "model", nil)
	text, isText := result.(string)
	if failure != nil {
		text = failure.Error()
	} else if !isText {
		data, err := json.Marshal(result)
		if err != nil {
			return err
		}
		text = string(data)
	}
	return turn.client.Reply(message.ID, map[string]any{
		"success":      failure == nil,
		"contentItems": []map[string]string{{"type": "inputText", "text": text}},
	})
}

func (turn *codexTurnProjection) confirmExternal(ctx context.Context, title string, disclosure map[string]any, owner string) error {
	text, err := json.MarshalIndent(disclosure, "", "  ")
	if err != nil {
		return err
	}
	const approve = "Approve"
	question := domain.Question{
		Title: title + "\n\n" + string(text), ApproverUserID: owner,
		Options: []string{approve, "Cancel"},
	}
	answered, err := turn.waitForAnswers(ctx, []domain.Question{question})
	if err != nil {
		return err
	}
	answer := answered[0]
	if answer.Status != "answered" || answer.Answer != approve {
		return errors.New("the user did not approve the external action")
	}
	return nil
}

func (turn *codexTurnProjection) ask(ctx context.Context, message codexproxy.Message) error {
	var request struct {
		IsBlocking bool
		Questions  []struct {
			ID       string
			Question string
			IsSecret bool
			Options  []struct{ Label string }
		}
	}
	if err := json.Unmarshal(message.Params, &request); err != nil {
		return turn.client.Reject(message)
	}
	if len(request.Questions) == 0 || len(request.Questions) > 10 {
		return turn.client.Reject(message)
	}
	var questions []domain.Question
	for _, source := range request.Questions {
		// Zentrale's question UI persists answers. Codex secret questions
		// require a dedicated transient field instead.
		if source.IsSecret || strings.TrimSpace(source.Question) == "" {
			return turn.client.Reject(message)
		}
		q := domain.Question{Title: source.Question}
		for _, option := range source.Options {
			q.Options = append(q.Options, option.Label)
		}
		questions = append(questions, q)
	}
	answered, err := turn.waitForAnswers(ctx, questions)
	if err != nil {
		return err
	}
	if err := turn.applyHumanizerAnswers(answered); err != nil {
		return err
	}
	answers := make(map[string]map[string][]string, len(answered))
	for index, question := range answered {
		values := []string{}
		if question.Status == "answered" {
			values = append(values, question.Answer)
		}
		answers[request.Questions[index].ID] = map[string][]string{"answers": values}
	}
	return turn.client.Reply(message.ID, map[string]any{"answers": answers})
}

func (turn *codexTurnProjection) waitForAnswers(ctx context.Context, questions []domain.Question) ([]domain.Question, error) {
	engine := turn.engine
	if turn.record.ChatOwnerID != "" {
		if err := engine.suppressShortChatEmail(turn.record.ID); err != nil {
			return nil, err
		}
	}
	unlock, err := engine.questionGates.LockContext(ctx, turn.record.ID)
	if err != nil {
		return nil, err
	}
	defer unlock()
	writes := make([]datastore.ResourceWrite, 0, len(questions))
	for index := range questions {
		question := &questions[index]
		if len(question.Title) > 100000 || !utf8.ValidString(question.Title) {
			return nil, errors.New("Codex question exceeds the supported size")
		}
		question.ID = codexQuestionPrefix + NewID()
		question.AgentID = turn.record.ID
		question.Status = "open"
		question.Mode = domain.QuestionBlocking
		writes = append(writes, datastore.ResourceWrite{
			Kind: "question", ID: question.ID, Parent: question.AgentID, Value: *question,
		})
	}
	wake := make(chan struct{}, 1)
	engine.codexQuestionWake.Store(turn.record.ID, wake)
	defer engine.codexQuestionWake.Delete(turn.record.ID)
	if err := engine.Store.SaveResources(writes); err != nil {
		return nil, err
	}
	for _, question := range questions {
		engine.Emit("question", question.AgentID, question)
	}
	engine.setRunState(turn.record.ID, "waiting_question", nil)
	defer func() {
		for _, question := range questions {
			if question.Status == "open" {
				_ = engine.AnswerQuestion(question.ID, "", "withdrawn", question.AgentID)
			}
		}
		engine.setRunState(turn.record.ID, "model", nil)
	}()
	for {
		open := false
		for index := range questions {
			if questions[index].Status != "open" {
				continue
			}
			if err := engine.Store.Load("question", questions[index].ID, &questions[index]); err != nil {
				return nil, fmt.Errorf("load Codex question answer: %w", err)
			}
			open = open || questions[index].Status == "open"
		}
		if !open {
			return questions, nil
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-wake:
		}
	}
}

func configureSession(settings map[string]any, tools []providers.Tool, temporary, mail, web, configured bool, extra ...string) {
	names := make([]string, len(tools))
	specs := make([]map[string]any, len(tools))
	for i, tool := range tools {
		names[i] = tool.Name
		specs[i] = codexToolSpec(tool)
	}
	base := C.zentrale_base()
	settings["baseInstructions"] = C.GoStringN(base.ptr, C.int(base.len))
	rules := C.zentrale_guidance(strings.Join(names, " "), C.bool(temporary), C.bool(mail), C.bool(web), C.bool(configured))
	defer C.zentrale_free(rules)
	settings["developerInstructions"] = strings.TrimSpace(C.GoString(rules) + "\n" + strings.Join(extra, "\n"))
	settings["dynamicTools"] = specs
}
