package main

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/config"
)

func runCreateAdmin(ctx context.Context, cfg config.Config, pool *pgxpool.Pool, args []string) error {
	return errors.New("create-admin: not implemented yet")
}

func runPairingToken(ctx context.Context, cfg config.Config, pool *pgxpool.Pool, args []string) error {
	return errors.New("pairing-token: not implemented yet")
}
