package events

import (
	"context"
	"fmt"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

type Event struct {
	ID          string
	Probe       string
	Action      string
	OccurredAt  time.Time
	Username    string
	Whitelisted bool
	Details     string // JSON object
}

// actions mirrors the CHECK constraint of the events table.
var actions = map[string][]string{
	"usb":     {"plugged", "removed"},
	"file":    {"created", "modified", "deleted", "copied_to_usb"},
	"process": {"executed", "package_installed"},
}

// Actions returns the actions allowed for a probe, nil if the probe is unknown.
func Actions(probe string) []string {
	return actions[probe]
}

// Insert stores the events in a single statement: all of them or none.
// Events already stored are ignored. It returns the number of new events.
func Insert(ctx context.Context, pool *pgxpool.Pool, agentID string, list []Event) (int, error) {
	if len(list) == 0 {
		return 0, nil
	}

	n := len(list)
	ids, probes, acts := make([]string, n), make([]string, n), make([]string, n)
	dates, usernames := make([]time.Time, n), make([]string, n)
	whitelisted, details := make([]bool, n), make([]string, n)
	for i, e := range list {
		ids[i], probes[i], acts[i] = e.ID, e.Probe, e.Action
		dates[i], usernames[i] = e.OccurredAt, e.Username
		whitelisted[i], details[i] = e.Whitelisted, e.Details
	}

	tag, err := pool.Exec(ctx,
		`INSERT INTO events (id, agent_id, probe, action, occurred_at, username, whitelisted, details)
		 SELECT e.id::uuid, $1, e.probe, e.action, e.occurred_at, NULLIF(e.username, ''), e.whitelisted, e.details::jsonb
		 FROM unnest($2::text[], $3::text[], $4::text[], $5::timestamptz[], $6::text[], $7::boolean[], $8::text[])
		      AS e (id, probe, action, occurred_at, username, whitelisted, details)
		 ON CONFLICT (id) DO NOTHING`,
		agentID, ids, probes, acts, dates, usernames, whitelisted, details,
	)
	if err != nil {
		return 0, fmt.Errorf("insert events: %w", err)
	}
	return int(tag.RowsAffected()), nil
}
