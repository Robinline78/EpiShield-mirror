package httpapi

import (
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/testdb"
)

func eventID(n int) string {
	return fmt.Sprintf("019b69a4-5c1b-7d3e-8f10-%012x", n)
}

// testEvent returns a valid event, with some fields replaced.
func testEvent(n int, overrides map[string]any) map[string]any {
	e := map[string]any{
		"id":          eventID(n),
		"probe":       "file",
		"action":      "modified",
		"occurred_at": "2026-12-29T10:15:30.123Z",
		"username":    "demo",
		"whitelisted": false,
		"details":     map[string]any{"path": "/watched/secret.txt"},
	}
	maps.Copy(e, overrides)
	return e
}

func eventsBody(t *testing.T, list ...map[string]any) string {
	t.Helper()
	b, err := json.Marshal(map[string]any{"events": list})
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func postEvents(h http.Handler, agentToken, body string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(http.MethodPost, "/api/v1/agents/events", strings.NewReader(body))
	req.Header.Set("Authorization", "Bearer "+agentToken)
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func mustIngest(t *testing.T, h http.Handler, agentToken, body string) eventsResponse {
	t.Helper()
	rec := postEvents(h, agentToken, body)
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body = %s", rec.Code, rec.Body)
	}
	var resp eventsResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
		t.Fatal(err)
	}
	return resp
}

func assertCounts(t *testing.T, resp eventsResponse, accepted, duplicates, rejected int) {
	t.Helper()
	if resp.Accepted != accepted || resp.Duplicates != duplicates || len(resp.Rejected) != rejected {
		t.Errorf("response = %+v, want %d accepted, %d duplicates, %d rejected", resp, accepted, duplicates, rejected)
	}
}

func countEvents(t *testing.T, pool *pgxpool.Pool) int {
	t.Helper()
	var n int
	if err := pool.QueryRow(context.Background(), `SELECT count(*) FROM events`).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func TestEventsAreStored(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	// An agent_id in the payload must be ignored.
	body := eventsBody(t, testEvent(1, map[string]any{"agent_id": eventID(99), "whitelisted": true}))
	rec := postEvents(h, creds.Token, body)
	if got := strings.TrimSpace(rec.Body.String()); got != `{"accepted":1,"duplicates":0,"rejected":[]}` {
		t.Fatalf("status = %d, body = %s", rec.Code, got)
	}

	var agentID, probe, action, username, path string
	var occurredAt time.Time
	var whitelisted bool
	err := pool.QueryRow(context.Background(),
		`SELECT agent_id, probe, action, occurred_at, username, whitelisted, details->>'path' FROM events WHERE id = $1`,
		eventID(1),
	).Scan(&agentID, &probe, &action, &occurredAt, &username, &whitelisted, &path)
	if err != nil {
		t.Fatal(err)
	}
	if agentID != creds.AgentID || probe != "file" || action != "modified" ||
		username != "demo" || !whitelisted || path != "/watched/secret.txt" {
		t.Errorf("stored = %s %s %s %s %v %s", agentID, probe, action, username, whitelisted, path)
	}
	if want := time.Date(2026, 12, 29, 10, 15, 30, 123e6, time.UTC); !occurredAt.Equal(want) {
		t.Errorf("occurred_at = %v, want %v", occurredAt, want)
	}
}

func TestEventsOptionalFields(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	missing := testEvent(1, nil)
	null := testEvent(2, nil)
	for _, field := range []string{"username", "whitelisted", "details"} {
		delete(missing, field)
		null[field] = nil
	}
	assertCounts(t, mustIngest(t, h, creds.Token, eventsBody(t, missing, null)), 2, 0, 0)

	var n int
	err := pool.QueryRow(context.Background(),
		`SELECT count(*) FROM events WHERE username IS NULL AND NOT whitelisted AND details = '{}'`).Scan(&n)
	if err != nil {
		t.Fatal(err)
	}
	if n != 2 {
		t.Errorf("events with defaults = %d, want 2", n)
	}
}

func TestEventsIgnoreDuplicates(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	// Same event twice in a batch.
	first := eventsBody(t, testEvent(1, nil), testEvent(2, nil), testEvent(1, nil))
	assertCounts(t, mustIngest(t, h, creds.Token, first), 2, 1, 0)
	// Batch sent again after a lost response, with a new event.
	again := eventsBody(t, testEvent(1, nil), testEvent(2, nil), testEvent(3, nil))
	assertCounts(t, mustIngest(t, h, creds.Token, again), 1, 2, 0)

	if n := countEvents(t, pool); n != 3 {
		t.Errorf("events = %d, want 3", n)
	}
}

func TestEventsAcceptEveryProbeAction(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	var list []map[string]any
	for _, pair := range [][2]string{
		{"usb", "plugged"}, {"usb", "removed"},
		{"file", "created"}, {"file", "modified"}, {"file", "deleted"}, {"file", "copied_to_usb"},
		{"process", "executed"}, {"process", "package_installed"},
	} {
		list = append(list, testEvent(len(list), map[string]any{"probe": pair[0], "action": pair[1]}))
	}
	assertCounts(t, mustIngest(t, h, creds.Token, eventsBody(t, list...)), len(list), 0, 0)
}

// Each invalid event is sent between two valid ones, which must still be stored.
func TestEventsRejectInvalidOnesOnly(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	details := func(raw string) map[string]any { return map[string]any{"details": json.RawMessage(raw)} }
	tests := []struct {
		name      string
		overrides map[string]any
		want      string
	}{
		{"missing id", map[string]any{"id": nil}, "id must be a UUID v7"},
		{"UUID v4", map[string]any{"id": "0b8f8c1e-6c0e-4c3a-9d57-0f3f0a3f6b11"}, "id must be a UUID v7"},
		{"id of wrong type", map[string]any{"id": 12}, "malformed event"},
		{"unknown probe", map[string]any{"probe": "network"}, "invalid probe"},
		{"action of another probe", map[string]any{"action": "plugged"}, "invalid action for probe"},
		{"missing date", map[string]any{"occurred_at": nil}, "occurred_at is required"},
		{"invalid date", map[string]any{"occurred_at": "yesterday"}, "malformed event"},
		{"date in the future", map[string]any{"occurred_at": time.Now().Add(25 * time.Hour)}, "occurred_at is too far in the future"},
		{"username too long", map[string]any{"username": strings.Repeat("a", 256)}, "username must be at most 255 bytes"},
		{"NUL in username", map[string]any{"username": "a\x00b"}, "username contains an invalid character"},
		{"details not an object", details(`[1]`), "details must be an object"},
		{"details too large", details(`{"a":"` + strings.Repeat("a", maxDetailsBytes) + `"}`), "details is too large"},
		{"NUL in details", details(`{"a":[{"b":"x\u0000"}]}`), errDetailsValue.Error()},
		{"NUL in details key", details(`{"a\u0000":1}`), errDetailsValue.Error()},
		{"huge number", details(`{"a":1e400000}`), errDetailsValue.Error()},
		{"tiny number", details(`{"a":1e-400000}`), errDetailsValue.Error()},
	}
	for i, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			n := 10 * (i + 1)
			body := eventsBody(t, testEvent(n, nil), testEvent(n+1, tt.overrides), testEvent(n+2, nil))
			resp := mustIngest(t, h, creds.Token, body)
			assertCounts(t, resp, 2, 0, 1)
			if len(resp.Rejected) == 1 && resp.Rejected[0] != (rejectedEvent{Index: 1, Error: tt.want}) {
				t.Errorf("rejected = %+v, want index 1, %q", resp.Rejected[0], tt.want)
			}
		})
	}
	if n := countEvents(t, pool); n != 2*len(tests) {
		t.Errorf("events = %d, want %d", n, 2*len(tests))
	}
}

// Unusual values that must reach PostgreSQL without making the batch fail.
func TestEventsAcceptUnusualValues(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	depth := (maxDetailsBytes - 10) / 2
	for name, raw := range map[string]string{
		"old date":        `{"id":"` + eventID(1) + `","probe":"usb","action":"plugged","occurred_at":"0001-01-02T00:00:00Z"}`,
		"near future":     `{"id":"` + eventID(2) + `","probe":"usb","action":"plugged","occurred_at":"` + time.Now().Add(23*time.Hour).Format(time.RFC3339) + `"}`,
		"lone surrogate":  `{"id":"` + eventID(3) + `","probe":"usb","action":"plugged","occurred_at":"2026-12-29T10:00:00Z","details":{"name":"\ud800"}}`,
		"invalid UTF-8":   `{"id":"` + eventID(4) + `","probe":"usb","action":"plugged","occurred_at":"2026-12-29T10:00:00Z","username":"` + "\xff" + `","details":{"name":"` + "\xff" + `"}}`,
		"large exponents": `{"id":"` + eventID(5) + `","probe":"usb","action":"plugged","occurred_at":"2026-12-29T10:00:00Z","details":{"a":1e308,"b":1e-308}}`,
		"deep nesting":    `{"id":"` + eventID(6) + `","probe":"usb","action":"plugged","occurred_at":"2026-12-29T10:00:00Z","details":{"a":` + strings.Repeat("[", depth) + strings.Repeat("]", depth) + `}}`,
		"HTML":            `{"id":"` + eventID(7) + `","probe":"usb","action":"plugged","occurred_at":"2026-12-29T10:00:00Z","details":{"name":"<script>"}}`,
	} {
		t.Run(name, func(t *testing.T) {
			assertCounts(t, mustIngest(t, h, creds.Token, `{"events":[`+raw+`]}`), 1, 0, 0)
		})
	}
}

func TestEventsBatchLimits(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)

	list := make([]map[string]any, maxEventsBatch+1)
	for i := range list {
		list[i] = testEvent(i, nil)
	}
	for name, tt := range map[string]struct {
		body string
		want int
	}{
		"malformed JSON": {`{"events":[`, http.StatusBadRequest},
		"missing events": {`{}`, http.StatusBadRequest},
		"empty batch":    {`{"events":[]}`, http.StatusBadRequest},
		"too many":       {eventsBody(t, list...), http.StatusBadRequest},
		"body too large": {`{"events":["` + strings.Repeat("a", maxEventsBody) + `"]}`, http.StatusRequestEntityTooLarge},
	} {
		t.Run(name, func(t *testing.T) {
			if rec := postEvents(h, creds.Token, tt.body); rec.Code != tt.want {
				t.Errorf("status = %d, want %d", rec.Code, tt.want)
			}
		})
	}
	if n := countEvents(t, pool); n != 0 {
		t.Errorf("events = %d, want 0", n)
	}

	assertCounts(t, mustIngest(t, h, creds.Token, eventsBody(t, list[:maxEventsBatch]...)), maxEventsBatch, 0, 0)
}

func TestEventsRefuseRevokedAgent(t *testing.T) {
	pool := testdb.New(t)
	h := New(pool).Routes()
	creds := pairTestAgent(t, pool)
	mustExec(t, pool, `UPDATE agents SET revoked_at = now()`)

	if rec := postEvents(h, creds.Token, eventsBody(t, testEvent(1, nil))); rec.Code != http.StatusUnauthorized {
		t.Errorf("status = %d, want 401", rec.Code)
	}
	if n := countEvents(t, pool); n != 0 {
		t.Errorf("events = %d, want 0", n)
	}
}
