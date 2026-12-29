package agents

import (
	"context"
	"errors"
	"fmt"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/token"
)

var (
	ErrTokenUnknown = errors.New("unknown pairing token")
	ErrTokenUsed    = errors.New("pairing token already used")
	ErrTokenExpired = errors.New("pairing token expired")
)

// Info describes the machine an agent runs on.
type Info struct {
	Hostname     string
	OS           string
	AgentVersion string
}

type Credentials struct {
	AgentID string
	Token   string
}

// Pair exchanges a single-use pairing token for a new agent and its token.
func Pair(ctx context.Context, pool *pgxpool.Pool, pairingToken string, info Info) (Credentials, error) {
	creds := Credentials{Token: token.Generate()}

	err := pgx.BeginFunc(ctx, pool, func(tx pgx.Tx) error {
		tokenID, err := lockPairingToken(ctx, tx, pairingToken)
		if err != nil {
			return err
		}

		err = tx.QueryRow(ctx,
			`INSERT INTO agents (hostname, os, agent_version, token_hash)
			 VALUES ($1, NULLIF($2, ''), NULLIF($3, ''), $4)
			 RETURNING id`,
			info.Hostname, info.OS, info.AgentVersion, token.Hash(creds.Token),
		).Scan(&creds.AgentID)
		if err != nil {
			return fmt.Errorf("insert agent: %w", err)
		}

		_, err = tx.Exec(ctx,
			`UPDATE pairing_tokens SET used_at = now(), agent_id = $2 WHERE id = $1`,
			tokenID, creds.AgentID,
		)
		if err != nil {
			return fmt.Errorf("mark pairing token used: %w", err)
		}
		return nil
	})
	if err != nil {
		return Credentials{}, err
	}
	return creds, nil
}

// lockPairingToken locks the row so that concurrent requests cannot both use the token.
func lockPairingToken(ctx context.Context, tx pgx.Tx, plain string) (string, error) {
	var id string
	var used, expired bool
	err := tx.QueryRow(ctx,
		`SELECT id, used_at IS NOT NULL, expires_at <= now()
		 FROM pairing_tokens WHERE token_hash = $1 FOR UPDATE`,
		token.Hash(plain),
	).Scan(&id, &used, &expired)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		return "", ErrTokenUnknown
	case err != nil:
		return "", fmt.Errorf("find pairing token: %w", err)
	case used:
		return "", ErrTokenUsed
	case expired:
		return "", ErrTokenExpired
	}
	return id, nil
}
