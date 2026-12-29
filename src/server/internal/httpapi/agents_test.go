package httpapi

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/agents"
	"epishield/server/internal/testdb"
	"epishield/server/internal/token"
)

const refusedBody = `{"error":"invalid or expired pairing token"}`

func newPairingToken(t *testing.T, pool *pgxpool.Pool) string {
	t.Helper()
	ctx := context.Background()

	var adminID string
	err := pool.QueryRow(ctx,
		`INSERT INTO users (email, password_hash, role) VALUES ('admin@example.test', 'x', 'admin') RETURNING id`,
	).Scan(&adminID)
	if err != nil {
		t.Fatalf("insert admin: %v", err)
	}
	pt, err := agents.CreatePairingToken(ctx, pool, adminID)
	if err != nil {
		t.Fatalf("create pairing token: %v", err)
	}
	return pt.Token
}

func pairBody(t *testing.T, pairingToken string) string {
	t.Helper()
	b, err := json.Marshal(map[string]string{
		"pairing_token": pairingToken,
		"hostname":      "poste-01",
		"os":            "Debian GNU/Linux 12",
		"agent_version": "0.1.0",
	})
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func postPair(h http.Handler, body string) *httptest.ResponseRecorder {
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPost, "/api/v1/agents/pair", strings.NewReader(body)))
	return rec
}

func countAgents(t *testing.T, pool *pgxpool.Pool) int {
	t.Helper()
	var n int
	if err := pool.QueryRow(context.Background(), `SELECT count(*) FROM agents`).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func assertRefused(t *testing.T, rec *httptest.ResponseRecorder) {
	t.Helper()
	if rec.Code != http.StatusUnauthorized {
		t.Errorf("status = %d, want 401", rec.Code)
	}
	if got := strings.TrimSpace(rec.Body.String()); got != refusedBody {
		t.Errorf("body = %s, want %s", got, refusedBody)
	}
}

func TestPairCreatesAgent(t *testing.T) {
	pool := testdb.New(t)
	pairingToken := newPairingToken(t, pool)

	rec := postPair(New(pool).Routes(), pairBody(t, pairingToken))
	if rec.Code != http.StatusCreated {
		t.Fatalf("status = %d, body = %s", rec.Code, rec.Body)
	}
	var resp pairResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
		t.Fatal(err)
	}

	var hostname, os, version, hash string
	var linked bool
	err := pool.QueryRow(context.Background(),
		`SELECT a.hostname, a.os, a.agent_version, a.token_hash, p.used_at IS NOT NULL
		 FROM agents a JOIN pairing_tokens p ON p.agent_id = a.id
		 WHERE a.id = $1 AND p.token_hash = $2`,
		resp.AgentID, token.Hash(pairingToken),
	).Scan(&hostname, &os, &version, &hash, &linked)
	if err != nil {
		t.Fatalf("find paired agent: %v", err)
	}
	if hostname != "poste-01" || os != "Debian GNU/Linux 12" || version != "0.1.0" {
		t.Errorf("stored info = %q, %q, %q", hostname, os, version)
	}
	if resp.AgentToken == "" || hash != token.Hash(resp.AgentToken) {
		t.Error("agent token must be returned in clear and stored hashed")
	}
	if !linked {
		t.Error("pairing token not marked as used")
	}
}

func TestPairRefusesUnknownToken(t *testing.T) {
	pool := testdb.New(t)

	assertRefused(t, postPair(New(pool).Routes(), pairBody(t, "unknown")))
	if n := countAgents(t, pool); n != 0 {
		t.Errorf("agents = %d, want 0", n)
	}
}

func TestPairRefusesExpiredToken(t *testing.T) {
	pool := testdb.New(t)
	pairingToken := newPairingToken(t, pool)
	if _, err := pool.Exec(context.Background(),
		`UPDATE pairing_tokens SET expires_at = now() - interval '1 second'`); err != nil {
		t.Fatal(err)
	}

	assertRefused(t, postPair(New(pool).Routes(), pairBody(t, pairingToken)))
	if n := countAgents(t, pool); n != 0 {
		t.Errorf("agents = %d, want 0", n)
	}
}

func TestPairRefusesUsedToken(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	body := pairBody(t, newPairingToken(t, pool))

	if rec := postPair(h, body); rec.Code != http.StatusCreated {
		t.Fatalf("first pairing: status = %d", rec.Code)
	}
	assertRefused(t, postPair(h, body))
	if n := countAgents(t, pool); n != 1 {
		t.Errorf("agents = %d, want 1", n)
	}
}

func TestPairConcurrentRequestsCreateOneAgent(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	body := pairBody(t, newPairingToken(t, pool))

	const requests = 8
	codes := make([]int, requests)
	start := make(chan struct{})
	var wg sync.WaitGroup
	for i := range requests {
		wg.Go(func() {
			<-start
			codes[i] = postPair(h, body).Code
		})
	}
	close(start)
	wg.Wait()

	created := 0
	for _, code := range codes {
		switch code {
		case http.StatusCreated:
			created++
		case http.StatusUnauthorized:
		default:
			t.Errorf("unexpected status %d", code)
		}
	}
	if created != 1 {
		t.Errorf("created = %d, want 1", created)
	}
	if n := countAgents(t, pool); n != 1 {
		t.Errorf("agents = %d, want 1", n)
	}
}

// Invalid requests are rejected before any database access, hence the nil pool.
func TestPairRejectsInvalidRequests(t *testing.T) {
	h := New(nil).Routes()
	long := strings.Repeat("a", 256)

	tests := []struct {
		name string
		body string
		want int
	}{
		{"empty body", ``, http.StatusBadRequest},
		{"malformed JSON", `{"pairing_token":`, http.StatusBadRequest},
		{"trailing data", `{"pairing_token":"t","hostname":"h"} {}`, http.StatusBadRequest},
		{"wrong type", `{"pairing_token":1,"hostname":"h"}`, http.StatusBadRequest},
		{"missing token", `{"hostname":"h"}`, http.StatusBadRequest},
		{"missing hostname", `{"pairing_token":"t"}`, http.StatusBadRequest},
		{"blank hostname", `{"pairing_token":"t","hostname":"  "}`, http.StatusBadRequest},
		{"token too long", `{"pairing_token":"` + long + `","hostname":"h"}`, http.StatusBadRequest},
		{"hostname too long", `{"pairing_token":"t","hostname":"` + long + `"}`, http.StatusBadRequest},
		{"os too long", `{"pairing_token":"t","hostname":"h","os":"` + long + `"}`, http.StatusBadRequest},
		{"version too long", `{"pairing_token":"t","hostname":"h","agent_version":"` + long + `"}`, http.StatusBadRequest},
		{"NUL in hostname", `{"pairing_token":"t","hostname":"a\u0000b"}`, http.StatusBadRequest},
		{"body too large", `{"pairing_token":"` + strings.Repeat("a", maxAgentBody) + `"}`, http.StatusRequestEntityTooLarge},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if rec := postPair(h, tt.body); rec.Code != tt.want {
				t.Errorf("status = %d, want %d (body %s)", rec.Code, tt.want, rec.Body)
			}
		})
	}
}
