package datastore

import (
	"context"
	"database/sql"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

// UsageReportFilter uses the UTC day interval [From, To). Nonempty UserID and
// ProjectID are exact filters; callers must authorize the requested scope.
type UsageReportFilter struct {
	From                time.Time
	To                  time.Time
	UserID              string
	ProjectID           string
	SharedProvidersOnly bool
}

// AccountUsage returns just the counters needed for a new reservation.
func (i *Instance) AccountUsage(ctx context.Context, userID string, from, to time.Time) (tokens int64, cost float64, err error) {
	if i == nil || i.Closed() {
		return 0, 0, errClosed
	}
	err = i.readDB().QueryRowContext(ctx, layout.Usage.Monthly,
		sql.Named("from_day", from.UTC().Format(time.DateOnly)), sql.Named("to_day", to.UTC().Format(time.DateOnly)),
		sql.Named("user_filter", userID), sql.Named("initial_user", domain.InitialUserID)).Scan(&tokens, &cost)
	return
}

// UsageReport groups every matching row, not just the current activity page.
func (instance *Instance) UsageReport(ctx context.Context, filter UsageReportFilter) ([]domain.UsageReportRow, error) {
	if instance == nil || instance.Closed() {
		return nil, errClosed
	}

	query := layout.Usage.Report
	if filter.SharedProvidersOnly {
		query = layout.Usage.Shared
	}
	rows, err := instance.readDB().QueryContext(ctx, query,
		sql.Named("from_day", filter.From.UTC().Format(time.DateOnly)),
		sql.Named("to_day", filter.To.UTC().Format(time.DateOnly)),
		sql.Named("initial_user", domain.InitialUserID),
		sql.Named("user_filter", filter.UserID), sql.Named("project_filter", filter.ProjectID),
	)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	result := []domain.UsageReportRow{}
	for rows.Next() {
		var row domain.UsageReportRow
		err := rows.Scan(
			&row.Day, &row.ProviderID, &row.ModelID, &row.UserID, &row.ProjectID, &row.Purpose,
			&row.InputTokens, &row.CachedTokens, &row.UncachedTokens, &row.OutputTokens, &row.CacheWriteTokens, &row.CacheWriteLongTokens,
			&row.RealCost, &row.FictionalCost, &row.UnknownPrices, &row.EstimatedCosts,
			&row.UnknownTokenCounts, &row.UnknownCacheReads, &row.UnknownCacheWrites, &row.RequestCount,
		)
		if err != nil {
			return nil, err
		}
		result = append(result, row)
	}

	return result, rows.Err()
}
