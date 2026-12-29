package httpapi

import (
	"log"
	"net/http"

	"epishield/server/internal/agents"
)

func (s *Server) heartbeat(w http.ResponseWriter, r *http.Request, agentID string) {
	var req agentInfo
	if !readJSON(w, r, maxAgentBody, &req) {
		return
	}
	if err := req.validate(); err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}

	if err := agents.Heartbeat(r.Context(), s.db, agentID, agents.Info(req)); err != nil {
		log.Printf("heartbeat failed for agent %s: %v", agentID, err)
		writeError(w, http.StatusInternalServerError, "internal error")
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
