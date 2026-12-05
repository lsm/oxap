package pi

import (
	"encoding/json"
	"reflect"
	"slices"
	"strings"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

func selectionRefusal(detail, tool string) error {
	return &base.UnsupportedControlError{Feature: protocol.FeatureSessionToolSelection,
		Reason: base.ControlUnsatisfiable, Detail: detail, Tool: tool}
}

func openingChoice(req base.OpenRequest, bound sessionBinding) (json.RawMessage, error) {
	if !req.Reopen {
		return req.ToolChoice, nil
	}
	if req.ToolChoice != nil {
		requested, err := protocol.ParseToolChoice(req.ToolChoice)
		if err != nil {
			return nil, selectionRefusal(err.Error(), "")
		}
		retained, err := protocol.ParseToolChoice(bound.ToolChoice)
		if err != nil {
			return nil, selectionRefusal(err.Error(), "")
		}
		if !reflect.DeepEqual(requested, retained) {
			return nil, selectionRefusal("a reopen retains its original tool choice", "")
		}
	}
	return bound.ToolChoice, nil
}

func (a *Adapter) toolFlags(raw json.RawMessage) ([]string, error) {
	policy, err := protocol.ParseToolChoice(raw)
	if err != nil {
		return nil, selectionRefusal(err.Error(), "")
	}
	if policy == nil {
		return nil, nil
	}
	if a.config.Factory != nil {
		return nil, selectionRefusal("Pi tool selection needs a configurable process launch", "")
	}
	for _, arg := range a.config.Args {
		switch strings.SplitN(arg, "=", 2)[0] {
		case "--tools", "-t", "--exclude-tools", "-xt", "--no-tools", "-nt", "--no-builtin-tools", "-nbt":
			return nil, selectionRefusal("Pi launch arguments already select tools", "")
		}
	}
	flag, names := "--exclude-tools", policy.Disallowed
	if policy.Allowed != nil {
		flag, names = "--tools", policy.Allowed
	}
	for _, name := range names {
		if name == "" || strings.TrimSpace(name) != name || strings.ContainsAny(name, ",*\x00") || strings.HasPrefix(name, "+") || strings.HasPrefix(name, "-") {
			return nil, selectionRefusal("the name is not a literal Pi tool selector", name)
		}
	}
	selection := strings.Join(names, ",")
	if policy.Allowed != nil && len(names) > 0 && !slices.ContainsFunc(names, func(name string) bool {
		return strings.HasPrefix(name, "mcp__")
	}) {
		selection += ",mcp__"
	}
	return []string{flag, selection}, nil
}
