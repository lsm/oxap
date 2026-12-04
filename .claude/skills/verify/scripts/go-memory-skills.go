package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"slices"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

func main() {
	if err := run(context.Background()); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run(ctx context.Context) error {
	const sessionID = "verify-skills"
	memory := adapter.NewMemory(adapter.Config{})
	descriptor, err := memory.Probe(ctx)
	if err != nil {
		return err
	}
	if descriptor.Capabilities.Features[protocol.FeatureSkillsList].Level != protocol.SupportEmulated ||
		descriptor.Capabilities.Features[protocol.FeatureSkillSelection].Scope != protocol.ScopeRun {
		return errors.New("the memory adapter did not advertise skills")
	}
	session, err := memory.Open(ctx, adapter.OpenRequest{SessionID: sessionID, Participant: protocol.Participant{ID: "verify"}})
	if err != nil {
		return err
	}
	defer session.Close(ctx)
	list := func(stage string, enabled bool) error {
		catalog, err := session.(adapter.SkillLister).Skills(ctx, protocol.SkillsListRequest{SessionID: sessionID})
		if err != nil {
			return err
		}
		skills := catalog.Skills.Skills
		if catalog.Revision != descriptor.CapabilityRevision || catalog.Skills.SessionID != sessionID ||
			len(skills) != 2 || !slices.ContainsFunc(skills, func(skill protocol.SkillDescriptor) bool {
			return skill.Name == "scripted_skill" && skill.Enabled == enabled
		}) || !slices.ContainsFunc(skills, func(skill protocol.SkillDescriptor) bool {
			return skill.Name == "inactive_skill" && !skill.Enabled
		}) {
			return fmt.Errorf("%s: unexpected catalog %+v", stage, catalog)
		}
		fmt.Printf("%s: skills=%d scripted_skill.enabled=%t inactive_skill.enabled=false revision=%s\n", stage, len(skills), enabled, catalog.Revision)
		return nil
	}
	if err := list("idle", true); err != nil {
		return err
	}
	var open protocol.OpenMessage
	if err := json.Unmarshal([]byte(`{"messages":[{"role":"user","content":"verify skills"}],"delivery":"auto","skill_choice":{"disallowed":["scripted_skill","unknown"]}}`), &open); err != nil {
		return err
	}
	request := open.Submit(sessionID)
	admitted, _, err := session.Submit(ctx, adapter.SubmitRequest{Request: request})
	if err != nil {
		return err
	}
	if admitted.Admission != protocol.AdmissionStarted {
		return fmt.Errorf("compound message submission: %+v", admitted)
	}
	if err := list("started", false); err != nil {
		return err
	}
	request.Delivery, request.TargetRunID = protocol.DeliverySteer, admitted.RunID
	_, _, err = session.Submit(ctx, adapter.SubmitRequest{Request: request})
	var refusal *adapter.UnsupportedControlError
	if !errors.As(err, &refusal) || refusal.Feature != protocol.FeatureSkillSelection || refusal.Reason != adapter.ControlUnsatisfiable {
		return fmt.Errorf("steer: unexpected refusal %v", err)
	}
	fmt.Printf("steer: %s %s\n", refusal.Feature, refusal.Reason)
	if _, err := session.Cancel(ctx, admitted.RunID); err != nil {
		return err
	}
	if err := list("settled", true); err != nil {
		return err
	}
	fmt.Println("PASS memory skills: 3 catalogs, 1 refusal")
	return nil
}
