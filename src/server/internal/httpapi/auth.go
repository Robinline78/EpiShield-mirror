package httpapi

import (
	"errors"
	"log"
	"net/http"
	"strings"

	"epishield/server/internal/agents"
)

type agentHandler func(w http.ResponseWriter, r *http.Request, agentID string)

// requireAgent only calls next for requests carrying a valid agent token.
// The token is checked on every request so that a revocation applies immediately.
func (s *Server) requireAgent(next agentHandler) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		agentToken, ok := bearerToken(r)
		if !ok {
			refuseAgent(w, r, errors.New("missing bearer token"))
			return
		}

		id, err := agents.Authenticate(r.Context(), s.db, agentToken)
		switch {
		case errors.Is(err, agents.ErrAgentUnknown), errors.Is(err, agents.ErrAgentRevoked):
			refuseAgent(w, r, err)
			return
		case err != nil:
			log.Printf("agent authentication failed: %v", err)
			writeError(w, http.StatusInternalServerError, "internal error")
			return
		}
		next(w, r, id)
	}
}

func refuseAgent(w http.ResponseWriter, r *http.Request, reason error) {
	log.Printf("agent refused on %s from %s: %v", r.URL.Path, r.RemoteAddr, reason)
	w.Header().Set("WWW-Authenticate", "Bearer")
	writeError(w, http.StatusUnauthorized, "invalid agent token")
}

func bearerToken(r *http.Request) (string, bool) {
	scheme, value, _ := strings.Cut(r.Header.Get("Authorization"), " ")
	value = strings.TrimSpace(value)
	return value, strings.EqualFold(scheme, "Bearer") && value != ""
}
