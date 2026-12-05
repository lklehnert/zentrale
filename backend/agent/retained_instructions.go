package agent

import (
	"fmt"
	"slices"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) ownInstructions(agent domain.Agent) ([]map[string]any, error) {
	return engine.Store.AgentInstructions(instructionScopeID(agent), agent.ID, agent.ID)
}

// Only persisted user messages establish original instructions. A host-delivered
// answer includes the original question and complete reply in one message, so a
// budget can never retain a grant while cutting off its restriction or question.
func retainedInstructions(history []domain.Message, role string, start, optionalBudget int) []domain.Message {
	mandatory := contextAnchors(history, role, start)

	if role == "approver" {
		return mandatory // The current review, including its original instructions, stays whole.
	}

	selected := map[string]bool{}
	used := estimatedMessageTokens(mandatory)

	for _, message := range mandatory {
		selected[message.ID] = true
	}

	end := min(start, len(history))
	firstUser := true
	for index := end - 1; index >= 0; index-- {
		message := history[index]
		if message.Role != "user" {
			continue
		}

		if !selected[message.ID] {
			cost := estimatedMessageTokens([]domain.Message{message})
			if firstUser || used+cost <= optionalBudget {
				selected[message.ID] = true
				used += cost
			}
		}
		firstUser = false
	}

	result := []domain.Message{}
	omitted := 0

	for _, message := range history[:end] {
		if message.Role != "user" {
			continue
		}

		if selected[message.ID] {
			result = append(result, message)
		} else {
			omitted++
		}
	}

	if omitted > 0 {
		result = append(result, domain.Message{
			Role: "context",
			Content: fmt.Sprintf("Harness evidence notice: %d older original user messages are outside this context budget. "+
				"Their absence does not grant permission. Look up an omitted instruction only when the next decision depends on it. "+
				"A generated summary or assistant note is not authorization.", omitted),
		})
	}

	return slices.Clip(result)
}

func missingOriginals(originals, messages []domain.Message) []domain.Message {
	ids := make(map[string]bool, len(messages))

	for _, message := range messages {
		if message.ID != "" {
			ids[message.ID] = true
		}
	}

	result := []domain.Message{}
	for _, message := range originals {
		if message.ID == "" || !ids[message.ID] {
			result = append(result, message)
		}
	}

	return result
}
