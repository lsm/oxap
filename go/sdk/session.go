package sdk

import "sync"

type openSession struct {
	declared  string
	reasoning ReasoningLevel
	maxTokens int
	tools     []Tool
	asks      bool
}

type openSessions struct {
	mu   sync.Mutex
	open map[string]openSession
	busy map[string]bool
}

func (s *openSessions) get(id string) (openSession, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	session, ok := s.open[id]
	return session, ok
}

func (s *openSessions) put(id string, session openSession) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.open[id] = session
}

func (s *openSessions) claim(id string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.busy[id] {
		return false
	}
	s.busy[id] = true
	return true
}

func (s *openSessions) release(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.busy, id)
}

func sessionFor(req AgentRequest, opening map[string]any) openSession {
	session := openSession{tools: req.Tools, asks: req.Permit != nil}
	if len(req.Tools) > 0 {
		session.declared = string(mustMarshal(opening["tools"]))
	}
	if req.Options != nil {
		session.reasoning = req.Options.ReasoningEffort
		if req.Options.MaxTokens != nil {
			session.maxTokens = *req.Options.MaxTokens
		}
	}
	return session
}

func (s openSession) reuse(req AgentRequest, wanted openSession) (openSession, error) {
	switch {
	case req.Tools != nil && wanted.declared != s.declared,
		wanted.reasoning != "" && wanted.reasoning != s.reasoning,
		wanted.maxTokens != 0 && wanted.maxTokens != s.maxTokens:
		return s, &ProtocolError{Code: "unsupported_feature", Message: "a session already open keeps the tools, reasoning effort and output limit it was opened with"}
	case wanted.asks && !s.asks:
		return s, &ProtocolError{Code: "unsupported_feature", Message: "a session already open without Permit does not ask for permission"}
	}
	if req.Tools != nil {
		s.tools = req.Tools
	}
	return s, nil
}
