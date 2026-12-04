package appserver

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"os"
	"slices"
	"strings"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

const skillSelectionReason = "Reattaches the thread with skill filters. Earlier skill instructions stay in history. A first run's choice must ride the open message."

func readSkillChoice(request protocol.MessageSubmitRequest) ([]string, error) {
	if request.SkillChoice == nil {
		return nil, nil
	}
	if !request.AllowsDegraded(protocol.FeatureSkillSelection) {
		return nil, &adapter.DegradedControlError{Feature: protocol.FeatureSkillSelection}
	}
	names := slices.Clone(request.SkillChoice.Disallowed)
	slices.Sort(names)
	return slices.Compact(names), nil
}

func skillConfig(ctx context.Context, client Client, cwd string, base map[string]any, excluded []string) (map[string]any, error) {
	if len(excluded) == 0 {
		return base, nil
	}
	ctx, cancel := context.WithTimeout(ctx, selectionTimeout)
	defer cancel()
	var reply struct {
		Config *struct {
			Skills struct {
				Config []map[string]json.RawMessage
			}
		}
	}
	params := map[string]string{}
	if cwd != "" {
		params["cwd"] = cwd
	}
	if err := queryCall(client)(ctx, "config/read", params, &reply); err != nil || reply.Config == nil {
		return nil, errors.New("Codex could not read the base skill filters")
	}
	entries := make([]any, 0, len(reply.Config.Skills.Config)+len(excluded))
	for _, entry := range reply.Config.Skills.Config {
		var name string
		_ = json.Unmarshal(entry["name"], &name)
		if !slices.Contains(excluded, name) {
			entries = append(entries, entry)
		}
	}
	for _, name := range excluded {
		entries = append(entries, map[string]any{"name": name, "enabled": false})
	}
	config := make(map[string]any, len(base)+1)
	maps.Copy(config, base)
	config["skills"] = map[string]any{"config": entries}
	return config, nil
}

func (session *session) Skills(ctx context.Context, request protocol.SkillsListRequest) (adapter.SkillCatalog, error) {
	session.listMu.Lock()
	defer session.listMu.Unlock()
	session.opMu.Lock()
	defer session.opMu.Unlock()
	state, err := session.State(ctx)
	if err != nil {
		return adapter.SkillCatalog{}, err
	}
	if request.SessionID != state.SessionID {
		return adapter.SkillCatalog{}, adapter.ErrRunNotFound
	}
	cwd := session.skillDirectory
	if cwd == "" {
		cwd, err = os.Getwd()
		if err != nil {
			return adapter.SkillCatalog{}, errors.New("Codex could not identify the session directory")
		}
	}
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	var reply struct {
		Data []struct {
			Skills []protocol.SkillDescriptor
			Errors []json.RawMessage
		}
	}
	if err := queryCall(session.client)(ctx, "skills/list", map[string][]string{"cwds": {cwd}}, &reply); err != nil ||
		len(reply.Data) != 1 || reply.Data[0].Skills == nil || len(reply.Data[0].Errors) != 0 {
		return adapter.SkillCatalog{}, errors.New("Codex could not list the session's skills")
	}

	session.mu.Lock()
	defer session.mu.Unlock()
	if session.closed {
		return adapter.SkillCatalog{}, adapter.ErrSessionClosed
	}
	var excluded []string
	if run := session.active; run != nil && run.started && !run.terminal {
		excluded = run.blockedSkills
	}
	byName := make(map[string]protocol.SkillDescriptor)
	for _, skill := range reply.Data[0].Skills {
		if skill.Name == "" {
			return adapter.SkillCatalog{}, errors.New("Codex listed an unnamed skill")
		}
		if previous, found := byName[skill.Name]; found {
			previous.Enabled = previous.Enabled || skill.Enabled
			skill = previous
		}
		skill.Enabled = skill.Enabled && !slices.Contains(excluded, skill.Name)
		byName[skill.Name] = skill
	}
	skills := slices.Collect(maps.Values(byName))
	if skills == nil {
		skills = []protocol.SkillDescriptor{}
	}
	slices.SortFunc(skills, func(a, b protocol.SkillDescriptor) int { return strings.Compare(a.Name, b.Name) })
	return adapter.SkillCatalog{Revision: session.revision, Skills: protocol.SkillsListResponse{SessionID: request.SessionID, Skills: skills}}, nil
}
