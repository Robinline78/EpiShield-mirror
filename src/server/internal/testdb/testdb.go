// Package testdb provides isolated PostgreSQL schemas for tests.
package testdb

import (
	"context"
	"net/url"
	"os"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/database"
	"epishield/server/internal/token"
)

const urlEnv = "TEST_DATABASE_URL"

// New returns a pool on a freshly migrated schema, dropped when the test ends.
// Without TEST_DATABASE_URL the test is skipped, except in CI where it fails.
func New(t *testing.T) *pgxpool.Pool {
	t.Helper()

	rawURL := os.Getenv(urlEnv)
	if rawURL == "" {
		if os.Getenv("CI") != "" {
			t.Fatalf("%s is not set", urlEnv)
		}
		t.Skipf("%s is not set (run make test)", urlEnv)
	}

	ctx := context.Background()
	schema := "test_" + strings.ToLower(token.Generate())

	admin, err := database.Connect(ctx, rawURL)
	if err != nil {
		t.Fatalf("connect: %v", err)
	}
	t.Cleanup(admin.Close)
	if _, err := admin.Exec(ctx, "CREATE SCHEMA "+schema); err != nil {
		t.Fatalf("create schema: %v", err)
	}
	t.Cleanup(func() {
		if _, err := admin.Exec(ctx, "DROP SCHEMA "+schema+" CASCADE"); err != nil {
			t.Errorf("drop schema: %v", err)
		}
	})

	u, err := url.Parse(rawURL)
	if err != nil {
		t.Fatalf("parse %s: %v", urlEnv, err)
	}
	q := u.Query()
	q.Set("search_path", schema)
	u.RawQuery = q.Encode()

	pool, err := database.Connect(ctx, u.String())
	if err != nil {
		t.Fatalf("connect to schema: %v", err)
	}
	t.Cleanup(pool.Close)
	if err := database.Migrate(pool); err != nil {
		t.Fatalf("migrate: %v", err)
	}
	return pool
}
