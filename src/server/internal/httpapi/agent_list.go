package httpapi

import (
	"log"
	"net/http"
	"time"

	"epishield/server/internal/agents"
)

type agentResponse struct {
	ID           string     `json:"id"`
	Hostname     string     `json:"hostname"`
	OS           *string    `json:"os"`
	AgentVersion *string    `json:"agent_version"`
	Online       bool       `json:"online"`
	LastSeenAt   *time.Time `json:"last_seen_at"`
	EnrolledAt   time.Time  `json:"enrolled_at"`
	RevokedAt    *time.Time `json:"revoked_at"`
}

type agentListResponse struct {
	Agents []agentResponse `json:"agents"`
}

func (s *Server) listAgents(w http.ResponseWriter, r *http.Request) {
	list, err := agents.List(r.Context(), s.db)
	if err != nil {
		log.Printf("list agents failed: %v", err)
		writeError(w, http.StatusInternalServerError, "internal error")
		return
	}

	resp := agentListResponse{Agents: make([]agentResponse, 0, len(list))}
	for _, a := range list {
		resp.Agents = append(resp.Agents, agentResponse(a))
	}
	writeJSON(w, http.StatusOK, resp)
}
