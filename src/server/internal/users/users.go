package users

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/password"
)

type Role string

const (
	RoleAdmin   Role = "admin"
	RoleAnalyst Role = "analyst"
)

const minPasswordLen = 12

var (
	ErrInvalidEmail = errors.New("invalid email address")
	ErrWeakPassword = fmt.Errorf("password must be at least %d characters", minPasswordLen)
	ErrEmailTaken   = errors.New("email already in use")
)

const pgUniqueViolation = "23505"

func Create(ctx context.Context, pool *pgxpool.Pool, email, plain string, role Role) (string, error) {
	email = strings.TrimSpace(email)
	if !strings.Contains(email, "@") {
		return "", ErrInvalidEmail
	}
	if len(plain) < minPasswordLen {
		return "", ErrWeakPassword
	}

	hash, err := password.Hash(plain)
	if err != nil {
		return "", fmt.Errorf("hash password: %w", err)
	}

	var id string
	err = pool.QueryRow(ctx,
		`INSERT INTO users (email, password_hash, role) VALUES ($1, $2, $3) RETURNING id`,
		email, hash, role,
	).Scan(&id)
	if err != nil {
		var pgErr *pgconn.PgError
		if errors.As(err, &pgErr) && pgErr.Code == pgUniqueViolation {
			return "", ErrEmailTaken
		}
		return "", fmt.Errorf("insert user: %w", err)
	}
	return id, nil
}
