package agent

import (
	"context"
	"errors"
	"strings"
	"sync/atomic"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// loop runs until the model has no more tool calls. Lifecycle code checks the
// returned input revision before marking the agent idle, so input cannot be lost.
func (engine *Engine) loop(ctx context.Context, agentID string) (uint64, error) {
	var processedRevision uint64
	consecutiveCommentary := 0
	firstRound := true
	var turnContext context.Context
	var projectContext *projectPrompt
	defer func() { providers.CloseResponsesTurn(turnContext) }()
	var turnRevision uint64
	var turnModel domain.ModelChoice

	for {
		if err := ctx.Err(); err != nil {
			return processedRevision, err
		}

		// Admit queued input only at the boundary between complete tool batches.
		engine.configMu.Lock()
		_, inputError := engine.deliverInputs(agentID, firstRound)
		if inputError == nil {
			inputError = engine.questionGate(agentID)
		}
		firstRound = false
		engine.mu.Lock()
		processedRevision = engine.inputRevisions[agentID]

		if wake := engine.wake[agentID]; wake != nil {
			select {
			case <-wake:
			default:
			}
		}

		engine.mu.Unlock()
		engine.configMu.Unlock()

		if inputError != nil {
			return processedRevision, inputError
		}

		var agentRecord domain.Agent
		if err := engine.Store.Load("agent", agentID, &agentRecord); err != nil {
			return processedRevision, err
		}

		shortChat := agentRecord.ChatOwnerID != ""
		if shortChat {
			if err := engine.activeChatOwner(agentRecord); err != nil {
				return processedRevision, err
			}
		} else {
			// Project inference sees the prepared workspace and current VM state.
			if err := engine.requireConnection(ctx, agentID); err != nil {
				return processedRevision, err
			}
			if err := engine.Store.Load("agent", agentID, &agentRecord); err != nil {
				return processedRevision, err
			}
		}

		configuration, err := engine.inferenceConfiguration(ctx, agentRecord)
		if err != nil {
			return processedRevision, err
		}
		choice := domain.ModelChoice{
			ProviderID: configuration.Provider.ID, ModelID: configuration.Model.ID, ReasoningLevel: configuration.ReasoningLevel,
		}
		if turnContext == nil || turnRevision != processedRevision || turnModel != choice {
			providers.CloseResponsesTurn(turnContext)
			turnContext = withTurnImages(withToolFeedback(providers.WithResponsesTurn(ctx)), agentID)
			if shortChat {
				memoryTurn := &shortChatMemoryTurn{chatID: agentID, inputRevision: processedRevision}
				turnContext = context.WithValue(turnContext, shortChatMemoryKey{}, memoryTurn)
			} else {
				if projectContext == nil {
					projectContext = engine.newProjectPrompt(agentID, choice)
				} else if turnModel != choice {
					projectContext = &projectPrompt{start: -1}
				} else {
					// Steering appends to this transcript. Keep its window
					// while giving the new user input its own retry budget.
					projectContext.limit = 0
				}
				turnContext = context.WithValue(turnContext, projectPromptKey{}, projectContext)
			}
			turnRevision, turnModel = processedRevision, choice
		}

		roundContext := withConversationModelSnapshot(turnContext, agentRecord)
		if !shortChat && (!projectContext.workspaceInstructionsLoaded ||
			projectContext.workspaceMachine != agentRecord.MachineID || projectContext.workspaceRevision != processedRevision) {
			projectContext.workspaceInstructions = engine.rootWorkspaceInstructions(roundContext, agentRecord, configuration.Model.ContextWindow)
			projectContext.workspaceMachine = agentRecord.MachineID
			projectContext.workspaceRevision = processedRevision
			projectContext.workspaceInstructionsLoaded = true
		}
		engine.setRunState(agentID, "model", nil)
		var system string
		var tools []providers.Tool
		var mailTurn bool
		if shortChat {
			system, tools = shortChatPrompt, engine.shortChatTools(agentID)
			inputs, err := engine.Store.AgentInputs(agentID)
			if err != nil {
				return processedRevision, err
			}
			for _, input := range inputs {
				if input.Status == "active" && strings.HasPrefix(input.ID, shortChatEmailInputPrefix) {
					mailTurn = true
					system += "\nKeep the final answer concise and use the user's language."
					break
				}
			}
			recall, writable, err := engine.shortChatRecall(roundContext, agentRecord, configuration.Model.ContextWindow)
			if err != nil {
				return processedRevision, err
			}
			system += recall
			if writable {
				tools = append(tools, shortChatMemoryTool())
			}
			additional, err := engine.ShortChatSystemPrompt()
			if err != nil {
				return processedRevision, err
			}
			if additional != "" {
				system += "\n\nAdditional instructions from the administrator\n" + additional
			}
		} else {
			system, tools = freeHandSurface(agentRecord)
		}
		overhead := estimatedPromptTokens(system, tools)
		if !shortChat && canManageSubagents(agentRecord) {
			// Reports already committed are included by context preparation.
			// Reports arriving after this point can interrupt a later wait_agent.
			engine.clearPendingChildReports(agentID)
		}
		agentRecord, messages, err := engine.prepareContext(roundContext, agentRecord, configuration, false, overhead)
		if errors.Is(err, errConversationModelChanged) {
			continue
		}
		if err != nil {
			return processedRevision, err
		}

		if len(messages) == 0 {
			messages = []domain.Message{
				{
					Role:    "user",
					Content: "Continue the pending task from your summary.",
				},
			}
		}

		samplingContext, finishSampling, admitted := engine.beginSampling(roundContext, agentID, processedRevision)
		if !admitted {
			continue
		}

		published := false
		result, assistant, err := engine.completeVisible(samplingContext, agentID, providers.Request{
			Config:         configuration.Provider,
			ReasoningLevel: configuration.ReasoningLevel,

			Model:    configuration.Model,
			System:   system,
			Messages: messages,

			Tools:    tools,
			CacheKey: agentRecord.ID,
			OnText:   func(text string) { published = published || text != "" },
		})
		samplingCause := context.Cause(samplingContext)
		finishSampling()
		if ctx.Err() == nil && (errors.Is(err, errSamplingSteered) ||
			(errors.Is(err, context.Canceled) && errors.Is(samplingCause, errSamplingSteered))) {
			continue
		}
		if errors.Is(err, errConversationModelChanged) {
			continue
		}
		if err != nil {
			if projectContext != nil && projectContext.limit == 0 && !published && result.Text == "" && len(result.Calls) == 0 && providers.IsContextLimitError(err) {
				projectContext.limit = max(1, estimatedMessageTokens(messages)*2/3)
				continue
			}
			return processedRevision, err
		}

		if err := engine.recordUsage(agentRecord, configuration, result, messages, estimatedPromptTokens(system, tools)); err != nil {
			return processedRevision, err
		}

		// Serialize the final freshness check with accepted input. The committed
		// assistant message is also the admission receipt for its tool batch.
		engine.configMu.Lock()
		if engine.samplingSuperseded(samplingContext) {
			engine.configMu.Unlock()
			continue
		}
		if mailTurn && len(result.Calls) == 0 && (result.Phase != "commentary" || consecutiveCommentary >= 2) {
			err = engine.persistFinalResponseLocked(agentRecord, assistant)
		} else {
			err = engine.persistMessage(assistant, nil, nil)
		}
		engine.configMu.Unlock()
		if err != nil {
			return processedRevision, err
		}

		// Commentary may continue; a final response must also pass the goal audit.
		if len(result.Calls) == 0 {
			if result.Phase == "commentary" {
				consecutiveCommentary++

				if consecutiveCommentary < 3 {
					continue
				}
			}

			if shortChat {
				return processedRevision, nil
			}

			completed, err := engine.checkGoalCompletion(ctx, agentRecord, processedRevision, assistant)
			if err != nil {
				return processedRevision, err
			}

			if completed {
				return processedRevision, nil
			}

			consecutiveCommentary = 0
			continue
		}

		consecutiveCommentary = 0
		engine.setRunState(agentID, "tools", nil)

		if err := engine.executeCalls(turnContext, agentRecord, result.Calls); err != nil {
			return processedRevision, err
		}
	}
}

func (engine *Engine) executeCalls(
	ctx context.Context,
	agentRecord domain.Agent,
	calls []providers.Call,
) error {
	ctx = context.WithValue(ctx, toolBatchKey{}, &atomic.Bool{})
	lastToolMessageID := ""
	for _, call := range calls {
		if err := ctx.Err(); err != nil {
			return err
		}

		messageID := NewID()
		callContext := context.WithValue(ctx, toolMessageIDKey{}, messageID)
		var result any
		var toolError error
		if toolBatchInterrupted(ctx) {
			toolError = errToolWaitInterrupted
		} else if agentRecord.ChatOwnerID != "" {
			result, toolError = engine.shortChatTool(callContext, agentRecord, call)
		} else {
			result, toolError = engine.dispatch(callContext, agentRecord, call)
		}
		changes, err := extractFileChanges(result)
		if err != nil {
			return err
		}

		var activities []domain.ToolActivity

		if values, ok := result.(map[string]any); ok && values["_activities"] != nil {
			if err := decode(JSON(values["_activities"]), &activities); err != nil {
				return err
			}

			delete(values, "_activities")
		}

		content := JSON(map[string]any{"result": result})

		if toolError != nil {
			content = JSON(map[string]any{"error": toolError.Error(), "result": result})
		}

		message := domain.Message{
			ID:      messageID,
			AgentID: agentRecord.ID,
			Role:    "tool",
			Content: content,

			CallID:    call.ID,
			ToolName:  call.Name,
			CreatedAt: time.Now().UTC(),
		}
		if delivery, ok := result.(domain.FileDelivery); ok && toolError == nil {
			message.Attachments = []domain.Attachment{delivery.Attachment}
		}

		if err := engine.persistMessage(message, changes, activities); err != nil {
			return err
		}
		lastToolMessageID = message.ID
		if len(changes) > 0 {
			resetProjectObservations(ctx)
		}

		var connectionFailure *ProjectConnectionError
		if errors.As(toolError, &connectionFailure) {
			if !retryablePreparationFailure(connectionFailure) {
				return toolError
			}
			// The failed call may already have had effects (including earlier
			// actions inside code_mode). Keep its recorded failure and repair only
			// the environment before starting the remaining, unexecuted calls.
			engine.releaseConnection(agentRecord.ID)
			if err := engine.requireConnection(ctx, agentRecord.ID); err != nil {
				return err
			}
		}
	}

	anchorProjectObservation(ctx, lastToolMessageID)
	return nil
}

func extractFileChanges(result any) ([]domain.FileChange, error) {
	values, ok := result.(map[string]any)
	if !ok {
		return nil, nil
	}

	changes := []domain.FileChange{}

	if values["_change"] != nil {
		var change domain.FileChange
		if err := decode(JSON(values["_change"]), &change); err != nil {
			return nil, err
		}

		delete(values, "_change")
		changes = append(changes, change)
	}

	if values["_changes"] != nil {
		if err := decode(JSON(values["_changes"]), &changes); err != nil {
			return nil, err
		}

		delete(values, "_changes")
	}

	return changes, nil
}
