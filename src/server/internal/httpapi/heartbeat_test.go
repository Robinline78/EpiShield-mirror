package httpapi

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/agents"
	"epishield/server/internal/testdb"
)

const heartbeatBody = `{"hostname":"poste-02","os":"Debian GNU/Linux 13","agent_version":"0.2.0"}`

func pairTestAgent(t *testing.T, pool *pgxpool.Pool) agents.Credentials {
	t.Helper()
	creds, err := agents.Pair(context.Background(), pool, newPairingToken(t, pool),
		agents.Info{Hostname: "poste-01", OS: "Debian GNU/Linux 12", AgentVersion: "0.1.0"})
	if err != nil {
		t.Fatalf("pair agent: %v", err)
	}
	return creds
}

func postHeartbeat(h http.Handler, authorization, body string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(http.MethodPost, "/api/v1/agents/heartbeat", strings.NewReader(body))
	if authorization != "" {
		req.Header.Set("Authorization", authorization)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func getAgents(t *testing.T, h http.Handler) []agentResponse {
	t.Helper()
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/v1/agents", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("list agents: status = %d, body = %s", rec.Code, rec.Body)
	}
	var resp agentListResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
		t.Fatal(err)
	}
	return resp.Agents
}

func getOnlyAgent(t *testing.T, h http.Handler) agentResponse {
	t.Helper()
	list := getAgents(t, h)
	if len(list) != 1 {
		t.Fatalf("agents = %d, want 1", len(list))
	}
	return list[0]
}

func mustExec(t *testing.T, pool *pgxpool.Pool, sql string) {
	t.Helper()
	if _, err := pool.Exec(context.Background(), sql); err != nil {
		t.Fatal(err)
	}
}

func TestHeartbeatUpdatesAgent(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	if a := getOnlyAgent(t, h); a.Online || a.LastSeenAt != nil {
		t.Errorf("before heartbeat: online = %v, last_seen_at = %v", a.Online, a.LastSeenAt)
	}

	rec := postHeartbeat(h, "Bearer "+creds.Token, heartbeatBody)
	if rec.Code != http.StatusNoContent || rec.Body.Len() != 0 {
		t.Fatalf("status = %d, body = %q", rec.Code, rec.Body)
	}

	a := getOnlyAgent(t, h)
	if a.ID != creds.AgentID || !a.Online || a.LastSeenAt == nil {
		t.Errorf("after heartbeat: %+v", a)
	}
	if a.Hostname != "poste-02" || *a.OS != "Debian GNU/Linux 13" || *a.AgentVersion != "0.2.0" {
		t.Errorf("info = %q, %q, %q", a.Hostname, *a.OS, *a.AgentVersion)
	}
}

func TestHeartbeatKeepsMissingFields(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	if rec := postHeartbeat(h, "Bearer "+creds.Token, `{"hostname":"poste-01"}`); rec.Code != http.StatusNoContent {
		t.Fatalf("status = %d, body = %s", rec.Code, rec.Body)
	}
	a := getOnlyAgent(t, h)
	if a.OS == nil || *a.OS != "Debian GNU/Linux 12" || a.AgentVersion == nil || *a.AgentVersion != "0.1.0" {
		t.Errorf("os and agent_version must be kept: %+v", a)
	}
}

func TestHeartbeatRefusesBadToken(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	assertAgentRefused := func(t *testing.T, authorization string) {
		t.Helper()
		rec := postHeartbeat(h, authorization, heartbeatBody)
		if rec.Code != http.StatusUnauthorized {
			t.Errorf("status = %d, want 401", rec.Code)
		}
		if got := strings.TrimSpace(rec.Body.String()); got != `{"error":"invalid agent token"}` {
			t.Errorf("body = %s", got)
		}
		if a := getOnlyAgent(t, h); a.LastSeenAt != nil {
			t.Error("refused heartbeat must not update last_seen_at")
		}
	}

	for name, authorization := range map[string]string{
		"missing":      "",
		"empty bearer": "Bearer ",
		"wrong scheme": "Basic " + creds.Token,
		"unknown":      "Bearer unknown",
	} {
		t.Run(name, func(t *testing.T) { assertAgentRefused(t, authorization) })
	}

	mustExec(t, pool, `UPDATE agents SET revoked_at = now()`)
	t.Run("revoked", func(t *testing.T) { assertAgentRefused(t, "Bearer "+creds.Token) })
}

func TestHeartbeatRejectsInvalidBody(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	for name, tt := range map[string]struct {
		body string
		want int
	}{
		"empty body":       {``, http.StatusBadRequest},
		"missing hostname": {`{"os":"Debian"}`, http.StatusBadRequest},
		"body too large":   {`{"hostname":"` + strings.Repeat("a", maxAgentBody) + `"}`, http.StatusRequestEntityTooLarge},
	} {
		t.Run(name, func(t *testing.T) {
			if rec := postHeartbeat(h, "Bearer "+creds.Token, tt.body); rec.Code != tt.want {
				t.Errorf("status = %d, want %d", rec.Code, tt.want)
			}
		})
	}
}

func TestListAgentsState(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()

	if list := getAgents(t, h); list == nil || len(list) != 0 {
		t.Errorf("without agents: %v, want an empty array", list)
	}

	// A few seconds of margin around the 90 s limit keep the test stable.
	mustExec(t, pool, `
		INSERT INTO agents (hostname, token_hash, last_seen_at, revoked_at) VALUES
			('never-seen', 'a', NULL, NULL),
			('recent', 'b', now() - interval '80 seconds', NULL),
			('silent', 'c', now() - interval '91 seconds', NULL),
			('revoked', 'd', now(), now())`)

	want := map[string]bool{"never-seen": false, "recent": true, "silent": false, "revoked": false}
	list := getAgents(t, h)
	if len(list) != len(want) {
		t.Fatalf("agents = %d, want %d", len(list), len(want))
	}
	for _, a := range list {
		if a.Online != want[a.Hostname] {
			t.Errorf("%s: online = %v, want %v", a.Hostname, a.Online, want[a.Hostname])
		}
	}
}
