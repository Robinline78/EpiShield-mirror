package httpapi

import (
	"bytes"
	"encoding/json"
	"errors"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"epishield/server/internal/events"
)

const (
	maxUsernameLen  = 255
	maxDetailsBytes = 16 << 10
	maxFutureDrift  = 24 * time.Hour
	maxNumberLen    = 64
	maxExponent     = 308
)

var uuidV7 = regexp.MustCompile(`(?i)^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`)

var errDetailsValue = errors.New("details contains an unsupported value")

type eventPayload struct {
	ID          string          `json:"id"`
	Probe       string          `json:"probe"`
	Action      string          `json:"action"`
	OccurredAt  *time.Time      `json:"occurred_at"`
	Username    string          `json:"username"`
	Whitelisted bool            `json:"whitelisted"`
	Details     json.RawMessage `json:"details"`
}

// parseEvent must refuse anything PostgreSQL would refuse: a single failing row
// would make the whole batch fail, and the agent would resend it forever.
func parseEvent(raw json.RawMessage, now time.Time) (events.Event, error) {
	var p eventPayload
	if err := json.Unmarshal(raw, &p); err != nil {
		return events.Event{}, errors.New("malformed event")
	}

	if !uuidV7.MatchString(p.ID) {
		return events.Event{}, errors.New("id must be a UUID v7")
	}
	allowed := events.Actions(p.Probe)
	if allowed == nil {
		return events.Event{}, errors.New("invalid probe")
	}
	if !slices.Contains(allowed, p.Action) {
		return events.Event{}, errors.New("invalid action for probe")
	}
	if p.OccurredAt == nil {
		return events.Event{}, errors.New("occurred_at is required")
	}
	if p.OccurredAt.After(now.Add(maxFutureDrift)) {
		return events.Event{}, errors.New("occurred_at is too far in the future")
	}
	if err := checkText("username", p.Username, maxUsernameLen); err != nil {
		return events.Event{}, err
	}
	details, err := normalizeDetails(p.Details)
	if err != nil {
		return events.Event{}, err
	}

	return events.Event{
		ID:          p.ID,
		Probe:       p.Probe,
		Action:      p.Action,
		OccurredAt:  *p.OccurredAt,
		Username:    p.Username,
		Whitelisted: p.Whitelisted,
		Details:     details,
	}, nil
}

// normalizeDetails checks that raw is an object jsonb can store and re-encodes it,
// which also replaces invalid UTF-8 and lone surrogates.
func normalizeDetails(raw json.RawMessage) (string, error) {
	if len(raw) == 0 {
		return "{}", nil
	}
	if len(raw) > maxDetailsBytes {
		return "", errors.New("details is too large")
	}

	var object map[string]any
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := dec.Decode(&object); err != nil {
		return "", errors.New("details must be an object")
	}
	if object == nil {
		return "{}", nil
	}
	if !storable(object) {
		return "", errDetailsValue
	}
	out, err := json.Marshal(object)
	if err != nil {
		return "", errDetailsValue
	}
	return string(out), nil
}

// storable reports whether jsonb accepts the value: no NUL character, no huge number.
func storable(v any) bool {
	switch v := v.(type) {
	case string:
		return !strings.ContainsRune(v, 0)
	case json.Number:
		return storableNumber(v.String())
	case []any:
		for _, item := range v {
			if !storable(item) {
				return false
			}
		}
	case map[string]any:
		for key, item := range v {
			if !storable(key) || !storable(item) {
				return false
			}
		}
	}
	return true
}

func storableNumber(n string) bool {
	if len(n) > maxNumberLen {
		return false
	}
	i := strings.IndexAny(n, "eE")
	if i < 0 {
		return true
	}
	exp, err := strconv.Atoi(n[i+1:])
	return err == nil && exp >= -maxExponent && exp <= maxExponent
}
