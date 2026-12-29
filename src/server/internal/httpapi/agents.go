package httpapi

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"strings"

	"epishield/server/internal/agents"
)

const (
	maxAgentBody       = 4 << 10
	maxPairingTokenLen = 128
	maxHostnameLen     = 255
	maxOSLen           = 255
	maxAgentVersionLen = 64
)

type agentInfo struct {
	Hostname     string `json:"hostname"`
	OS           string `json:"os"`
	AgentVersion string `json:"agent_version"`
}

type pairRequest struct {
	PairingToken string `json:"pairing_token"`
	agentInfo
}

type pairResponse struct {
	AgentID    string `json:"agent_id"`
	AgentToken string `json:"agent_token"`
}

func (s *Server) pairAgent(w http.ResponseWriter, r *http.Request) {
	var req pairRequest
	if !readJSON(w, r, maxAgentBody, &req) {
		return
	}
	if err := req.validate(); err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}

	creds, err := agents.Pair(r.Context(), s.db, req.PairingToken, agents.Info(req.agentInfo))
	switch {
	case errors.Is(err, agents.ErrTokenUnknown),
		errors.Is(err, agents.ErrTokenUsed),
		errors.Is(err, agents.ErrTokenExpired):
		log.Printf("pairing refused for host %q from %s: %v", req.Hostname, r.RemoteAddr, err)
		writeError(w, http.StatusUnauthorized, "invalid or expired pairing token")
		return
	case err != nil:
		log.Printf("pairing failed for host %q: %v", req.Hostname, err)
		writeError(w, http.StatusInternalServerError, "internal error")
		return
	}

	log.Printf("agent %s paired (host %q)", creds.AgentID, req.Hostname)
	w.Header().Set("Cache-Control", "no-store")
	writeJSON(w, http.StatusCreated, pairResponse{AgentID: creds.AgentID, AgentToken: creds.Token})
}

func (req pairRequest) validate() error {
	if req.PairingToken == "" {
		return errors.New("pairing_token is required")
	}
	if err := checkText("pairing_token", req.PairingToken, maxPairingTokenLen); err != nil {
		return err
	}
	return req.agentInfo.validate()
}

func (i agentInfo) validate() error {
	if strings.TrimSpace(i.Hostname) == "" {
		return errors.New("hostname is required")
	}
	return errors.Join(
		checkText("hostname", i.Hostname, maxHostnameLen),
		checkText("os", i.OS, maxOSLen),
		checkText("agent_version", i.AgentVersion, maxAgentVersionLen),
	)
}

func checkText(field, value string, maxLen int) error {
	if len(value) > maxLen {
		return fmt.Errorf("%s must be at most %d bytes", field, maxLen)
	}
	// PostgreSQL text columns cannot store NUL.
	if strings.ContainsRune(value, 0) {
		return fmt.Errorf("%s contains an invalid character", field)
	}
	return nil
}

// readJSON decodes a single JSON value into v. On failure it writes the error
// response and returns false.
func readJSON(w http.ResponseWriter, r *http.Request, maxBytes int64, v any) bool {
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxBytes))
	err := dec.Decode(v)
	if err == nil {
		// Anything after the value must be the end of the body.
		if _, err = dec.Token(); err == io.EOF {
			return true
		}
	}

	var tooLarge *http.MaxBytesError
	if errors.As(err, &tooLarge) {
		writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
		return false
	}
	writeError(w, http.StatusBadRequest, "invalid JSON body")
	return false
}
