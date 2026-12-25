package agent

/*
#include "libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
typedef struct { double input,cached,output; bool known,billed; } Rates;
typedef struct { int64_t input,output,cached,writes,long_writes; double cost; bool actual,known; } Meter;
typedef struct { int64_t tokens; double cost; } Amount;
typedef enum { Admitted, OverTokens, OverCost, UnknownPrice } QuotaResult;
typedef struct { Amount amount; int64_t output; QuotaResult error; } Reservation;
Meter zentrale_meter(_GoString_,Rates,Meter);
Reservation zentrale_reserve(_GoString_,Rates,Amount,Amount,int64_t,int64_t);
*/
import "C"

import (
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func rates(provider domain.Provider, model domain.LanguageModel) C.Rates {
	return C.Rates{input: C.double(model.InputPrice), cached: C.double(model.CachedPrice), output: C.double(model.OutputPrice), known: C.bool(model.PricesKnown), billed: C.bool(usesRealInferenceCost(provider))}
}

func inferenceQuotaEstimate(account domain.User, request providers.Request, used quotaAmount) (quotaAmount, int, error) {
	input := estimatedMessageTokens(request.Messages) + inferencePromptEstimate(request)
	limit := C.Amount{tokens: C.int64_t(account.MonthlyTokenLimit), cost: C.double(account.MonthlyCostLimit)}
	spent := C.Amount{tokens: C.int64_t(used.tokens), cost: C.double(used.cost)}
	plan := C.zentrale_reserve(request.Config.Kind, rates(request.Config, request.Model), limit, spent, C.int64_t(input), C.int64_t(request.MaxOutputTokens))
	switch plan.error {
	case C.Admitted:
		return quotaAmount{int64(plan.amount.tokens), float64(plan.amount.cost)}, int(plan.output), nil
	case C.OverTokens:
		return quotaAmount{}, 0, errMonthlyTokens
	case C.OverCost:
		return quotaAmount{}, 0, errMonthlyCost
	default:
		return quotaAmount{}, 0, errUnknownPrice
	}
}

func estimatedMessageTokens(messages []domain.Message) int {
	count := 0
	for _, message := range messages {
		size := len(message.Content)
		if len(message.Attachments) != 0 {
			size += len(JSON(message.Attachments))
		}
		count += (size + 3) / 4
	}
	return count
}

func (engine *Engine) recordCodexUsage(record domain.Agent, configuration inferenceConfig, result providers.Result) error {
	return engine.persistInferenceUsage(record, inferenceUsage(record, configuration, result, nil))
}

func inferenceUsage(agentRecord domain.Agent, configuration inferenceConfig, result providers.Result, messages []domain.Message, promptTokens ...int) domain.Usage {
	var m C.Meter
	if result.UsageKnown {
		m.input, m.output = C.int64_t(result.InputTokens), C.int64_t(result.OutputTokens)
		m.cached, m.writes, m.long_writes = C.int64_t(result.CachedTokens), C.int64_t(result.CacheWriteTokens), C.int64_t(result.CacheWriteLongTokens)
	} else {
		m.input = C.int64_t(estimatedMessageTokens(messages))
		if len(promptTokens) > 0 {
			m.input += C.int64_t(promptTokens[0])
		}
		m.output = C.int64_t((len(result.Text) + 3) / 4)
	}
	if result.Cost != nil {
		m.actual, m.cost = true, C.double(*result.Cost)
	}
	prices := rates(configuration.Provider, configuration.Model)
	m = C.zentrale_meter(configuration.Provider.Kind, prices, m)
	usage := domain.Usage{
		TraceID: result.TraceID, Purpose: result.Purpose, ID: NewID(), AgentID: agentRecord.ID,
		ProviderID: configuration.Provider.ID, ModelID: configuration.Model.ID,
		InputTokens: int(m.input), OutputTokens: int(m.output), CachedTokens: int(m.cached),
		CacheWriteTokens: int(m.writes), CacheWriteLongTokens: int(m.long_writes),
		TokensKnown: result.UsageKnown, CacheReadKnown: result.UsageKnown && result.CacheReadKnown,
		CacheWriteKnown: result.UsageKnown && result.CacheWriteKnown, CostKnown: bool(m.known), Estimated: !bool(m.actual),
	}
	if prices.billed {
		usage.RealCost = float64(m.cost)
	} else {
		usage.FictionalCost = float64(m.cost)
	}
	return usage
}

func (engine *Engine) persistInferenceUsage(agentRecord domain.Agent, usage domain.Usage) error {
	if err := engine.Store.SaveUsage(usage, agentRecord); err != nil {
		return err
	}
	engine.Emit("usage", agentRecord.ID, usage)

	return nil
}
