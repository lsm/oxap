package validation

import (
	"slices"

	"github.com/lsm/oxap/go/protocol"
)

func (s *state) skillsListResponse(i, line int, e protocol.Envelope) {
	var p protocol.SkillsListResponse
	_ = e.DecodePayload(&p)
	s.checkScope(i, line, e, p.SessionID, "")
	if pending := s.pendingLists[e.InReplyTo]; pending != nil && pending.expectation != nil {
		s.addExpected(pending.expectation.diagnostic, i, line, e, "/payload", pending.expectation.message, "a typed refusal naming "+protocol.FeatureSkillsList, "a served catalog", string(e.InReplyTo))
	}
	var disallowed []string
	if track := s.sessions[p.SessionID]; track != nil && track.skillChoice != nil {
		disallowed = slices.Clone(track.skillChoice.Disallowed)
	}
	for _, run := range s.runs {
		if run.session == p.SessionID && run.started && !run.terminal && run.controls.skillChoice != nil {
			disallowed = append(disallowed, run.controls.skillChoice.Disallowed...)
		}
	}
	names := make(map[string]bool, len(p.Skills))
	for _, skill := range p.Skills {
		if names[skill.Name] {
			s.addExpected(CodeDuplicateSkillName, i, line, e, "/payload/skills", "a catalog lists two skills with one name", "one skill per name", skill.Name)
		}
		names[skill.Name] = true
		if skill.Enabled && slices.Contains(disallowed, skill.Name) {
			s.addExpected(CodeUnappliedControl, i, line, e, "/payload/skills", "the listing enables an excluded skill", "disabled", "enabled", skill.Name)
		}
	}
}
