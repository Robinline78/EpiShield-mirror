package agents

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/token"
)

// offlineAfterSeconds is the silence after which a machine is offline (ADR-0007).
const offlineAfterSeconds = 90

var (
	ErrAgentUnknown = errors.New("unknown agent token")
	ErrAgentRevoked = errors.New("agent revoked")
)

type Agent struct {
	ID           string
	Hostname     string
	OS           *string
	AgentVersion *string
	Online       bool
	LastSeenAt   *time.Time
	EnrolledAt   time.Time
	RevokedAt    *time.Time
}

// Authenticate returns the ID of the agent owning the token.
func Authenticate(ctx context.Context, pool *pgxpool.Pool, agentToken string) (string, error) {
	var id string
	var revoked bool
	err := pool.QueryRow(ctx,
		`SELECT id, revoked_at IS NOT NULL FROM agents WHERE token_hash = $1`,
		token.Hash(agentToken),
	).Scan(&id, &revoked)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		return "", ErrAgentUnknown
	case err != nil:
		return "", fmt.Errorf("find agent: %w", err)
	case revoked:
		return "", ErrAgentRevoked
	}
	return id, nil
}

// Heartbeat records a sign of life. An empty OS or version keeps the stored value.
func Heartbeat(ctx context.Context, pool *pgxpool.Pool, agentID string, info Info) error {
	_, err := pool.Exec(ctx,
		`UPDATE agents
		 SET last_seen_at = now(),
		     hostname = $2,
		     os = COALESCE(NULLIF($3, ''), os),
		     agent_version = COALESCE(NULLIF($4, ''), agent_version)
		 WHERE id = $1`,
		agentID, info.Hostname, info.OS, info.AgentVersion,
	)
	if err != nil {
		return fmt.Errorf("update agent: %w", err)
	}
	return nil
}

// List returns every agent, revoked ones included, ordered by hostname.
// The state is computed by the database so that a single clock is used.
func List(ctx context.Context, pool *pgxpool.Pool) ([]Agent, error) {
	rows, err := pool.Query(ctx,
		`SELECT id, hostname, os, agent_version,
		        revoked_at IS NULL
		        AND COALESCE(last_seen_at >= now() - make_interval(secs => $1), false),
		        last_seen_at, enrolled_at, revoked_at
		 FROM agents
		 ORDER BY hostname, enrolled_at`,
		offlineAfterSeconds,
	)
	if err != nil {
		return nil, fmt.Errorf("list agents: %w", err)
	}
	list, err := pgx.CollectRows(rows, pgx.RowToStructByPos[Agent])
	if err != nil {
		return nil, fmt.Errorf("list agents: %w", err)
	}
	return list, nil
}
