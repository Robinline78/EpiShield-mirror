package httpapi

import (
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"time"

	"epishield/server/internal/events"
)

const (
	maxEventsBody  = 1 << 20
	maxEventsBatch = 500
)

type eventsRequest struct {
	// Decoded one by one, so that a malformed event does not reject the batch.
	Events []json.RawMessage `json:"events"`
}

type eventsResponse struct {
	Accepted   int             `json:"accepted"`
	Duplicates int             `json:"duplicates"`
	Rejected   []rejectedEvent `json:"rejected"`
}

type rejectedEvent struct {
	Index int    `json:"index"`
	Error string `json:"error"`
}

func (s *Server) ingestEvents(w http.ResponseWriter, r *http.Request, agentID string) {
	var req eventsRequest
	if !readJSON(w, r, maxEventsBody, &req) {
		return
	}
	if len(req.Events) == 0 || len(req.Events) > maxEventsBatch {
		writeError(w, http.StatusBadRequest, fmt.Sprintf("events must contain 1 to %d items", maxEventsBatch))
		return
	}

	now := time.Now()
	valid := make([]events.Event, 0, len(req.Events))
	rejected := []rejectedEvent{}
	for i, raw := range req.Events {
		e, err := parseEvent(raw, now)
		if err != nil {
			rejected = append(rejected, rejectedEvent{Index: i, Error: err.Error()})
			continue
		}
		valid = append(valid, e)
	}

	accepted, err := events.Insert(r.Context(), s.db, agentID, valid)
	if err != nil {
		log.Printf("event ingestion failed for agent %s: %v", agentID, err)
		writeError(w, http.StatusInternalServerError, "internal error")
		return
	}
	if len(rejected) > 0 {
		log.Printf("agent %s: %d of %d events rejected, first at index %d: %s",
			agentID, len(rejected), len(req.Events), rejected[0].Index, rejected[0].Error)
	}
	writeJSON(w, http.StatusOK, eventsResponse{
		Accepted:   accepted,
		Duplicates: len(valid) - accepted,
		Rejected:   rejected,
	})
}
