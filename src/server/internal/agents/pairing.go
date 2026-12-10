package agents

import (
	"context"
	"fmt"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/token"
)

const pairingTokenTTLMinutes = 15

type PairingToken struct {
	Token     string
	ExpiresAt time.Time
}

func CreatePairingToken(ctx context.Context, pool *pgxpool.Pool, createdBy string) (PairingToken, error) {
	plain := token.Generate()

	var expiresAt time.Time
	err := pool.QueryRow(ctx,
		`INSERT INTO pairing_tokens (token_hash, created_by, expires_at)
		 VALUES ($1, $2, now() + make_interval(mins => $3))
		 RETURNING expires_at`,
		token.Hash(plain), createdBy, pairingTokenTTLMinutes,
	).Scan(&expiresAt)
	if err != nil {
		return PairingToken{}, fmt.Errorf("insert pairing token: %w", err)
	}
	return PairingToken{Token: plain, ExpiresAt: expiresAt}, nil
}
