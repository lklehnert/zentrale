package agent

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

var (
	errMonthlyTokens  = errors.New("account monthly token limit would be exceeded")
	errMonthlyCost    = errors.New("account monthly cost limit would be exceeded")
	errUnknownPrice   = errors.New("model prices are unavailable for an account with a monthly cost limit")
	errOpaqueUsage    = errors.New("this inference endpoint cannot bound usage for the account's monthly limits")
	errUsageUnsettled = errors.New("account inference paused: previous usage could not be recorded")
)

type quotaAmount struct {
	tokens int64
	cost   float64
}

type quotaAccount struct {
	pending      quotaAmount
	blockedUntil time.Time
}

// Pending provider calls count against the same account, even across a UTC
// month boundary, until their usage is persisted or confirmed unavailable.
type usageReservations struct {
	mu       sync.Mutex
	accounts map[string]quotaAccount
}

func (engine *Engine) usageAccount(record domain.Agent) (domain.User, error) {
	owner := record.ChatOwnerID
	if record.ProjectID != "" {
		var project domain.Project
		if err := engine.Store.LoadFields("project", record.ProjectID, &project, []string{"ownerId"}); err != nil {
			return domain.User{}, fmt.Errorf("resolve inference project owner: %w", err)
		}
		owner = project.Owner()
	}

	if owner == "" {
		if record.ID == "" { // Administrative connection test, with no agent.
			return domain.User{}, nil
		}
		return domain.User{}, errors.New("inference agent has no account owner")
	}

	account, err := engine.Store.UserAccount(owner)
	if errors.Is(err, sql.ErrNoRows) && owner == (domain.Project{}).Owner() && record.ProjectID != "" {
		return domain.User{}, nil // Existing installations before account bootstrap.
	}
	if err != nil {
		return domain.User{}, fmt.Errorf("resolve inference account: %w", err)
	}
	if account.Disabled {
		return domain.User{}, errors.New("inference account is disabled")
	}
	return account.User, nil
}

func usesRealInferenceCost(provider domain.Provider) bool {
	return provider.AuthMode != "device" && provider.BillingMode != "fixed"
}

func hasRelevantUsageLimit(account domain.User, provider domain.Provider) bool {
	return account.MonthlyTokenLimit > 0 || (account.MonthlyCostLimit > 0 && usesRealInferenceCost(provider))
}

func (engine *Engine) reserveInferenceUsage(ctx context.Context, record domain.Agent, request *providers.Request, boundsOutput bool) (func(bool), error) {
	account, err := engine.usageAccount(record)
	if err != nil {
		return nil, err
	}
	if !hasRelevantUsageLimit(account, request.Config) {
		return nil, nil
	}
	if !boundsOutput {
		return nil, errOpaqueUsage
	}

	reservations := &engine.usageReservations
	reservations.mu.Lock()
	defer reservations.mu.Unlock()

	now := time.Now()
	active := reservations.accounts[account.ID]
	if now.Before(active.blockedUntil) {
		return nil, errUsageUnsettled
	}
	used, err := engine.monthlyInferenceUsage(ctx, account.ID, now)
	if err != nil {
		return nil, fmt.Errorf("read account monthly usage: %w", err)
	}
	used.tokens += active.pending.tokens
	used.cost += active.pending.cost

	next, output, err := inferenceQuotaEstimate(account, *request, used)
	if err != nil {
		return nil, err
	}
	if reservations.accounts == nil {
		reservations.accounts = make(map[string]quotaAccount)
	}
	active.pending.tokens += next.tokens
	active.pending.cost += next.cost
	reservations.accounts[account.ID] = active
	request.MaxOutputTokens = output

	return func(settled bool) {
		reservations.mu.Lock()
		defer reservations.mu.Unlock()

		active := reservations.accounts[account.ID]
		active.pending.tokens -= next.tokens
		active.pending.cost = max(0, active.pending.cost-next.cost)
		if !settled {
			// Do not admit more potentially billable calls after a write failure.
			active.blockedUntil = quotaMonthStart(time.Now()).AddDate(0, 1, 0)
		}
		if active.pending.tokens == 0 && !time.Now().Before(active.blockedUntil) {
			delete(reservations.accounts, account.ID)
		} else {
			reservations.accounts[account.ID] = active
		}
	}, nil
}

func quotaMonthStart(now time.Time) time.Time {
	now = now.UTC()
	return time.Date(now.Year(), now.Month(), 1, 0, 0, 0, 0, time.UTC)
}

func (engine *Engine) monthlyInferenceUsage(ctx context.Context, userID string, now time.Time) (quotaAmount, error) {
	from := quotaMonthStart(now)
	tokens, cost, err := engine.Store.AccountUsage(ctx, userID, from, from.AddDate(0, 1, 0))
	return quotaAmount{tokens, cost}, err
}

func inferencePromptEstimate(request providers.Request) int {
	return (len(request.System) + 3) / 4
}
