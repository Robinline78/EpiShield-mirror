package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/config"
	"epishield/server/internal/users"
)

const adminPasswordEnv = "EPISHIELD_ADMIN_PASSWORD"

func runCreateAdmin(ctx context.Context, cfg config.Config, pool *pgxpool.Pool, args []string) error {
	if len(args) != 1 {
		return fmt.Errorf("usage: server create-admin <email> (password in %s)", adminPasswordEnv)
	}
	email := args[0]

	plain := os.Getenv(adminPasswordEnv)
	if plain == "" {
		return fmt.Errorf("%s is not set", adminPasswordEnv)
	}

	id, err := users.Create(ctx, pool, email, plain, users.RoleAdmin)
	if err != nil {
		return fmt.Errorf("create admin: %w", err)
	}
	log.Printf("admin %s created (id %s)", email, id)
	return nil
}

func runPairingToken(ctx context.Context, cfg config.Config, pool *pgxpool.Pool, args []string) error {
	return errors.New("pairing-token: not implemented yet")
}
