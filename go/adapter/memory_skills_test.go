package adapter_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/adaptertest"
	"github.com/lsm/oxap/go/protocol"
)

func TestMemorySkillChoiceTracksTheStartedRun(t *testing.T) {
	ctx := context.Background()
	session := newTestSession(t, 64)
	lister := session.(adapter.SkillLister)
	query := protocol.SkillsListRequest{SessionID: plainSubmit.SessionID}
	check := func(enabled bool) {
		t.Helper()
		catalog, err := lister.Skills(ctx, query)
		if err != nil || catalog.Revision != testDescriptor(t).CapabilityRevision || len(catalog.Skills.Skills) == 0 || catalog.Skills.Skills[0].Name != "scripted_skill" || catalog.Skills.Skills[0].Enabled != enabled {
			t.Fatalf("listing = %+v, %v; scripted_skill enabled = %v expected", catalog, err, enabled)
		}
	}
	check(true)
	first, firstStream := submitAdmission(t, session)
	queued := plainSubmit
	queued.Delivery = protocol.DeliveryQueue
	queued.SkillChoice = &protocol.SkillChoice{Disallowed: []string{"scripted_skill", "absent"}}
	second, stream, err := session.Submit(ctx, adapter.SubmitRequest{Request: queued})
	if err != nil || second.Admission != protocol.AdmissionQueued {
		t.Fatalf("queue = %+v, %v", second, err)
	}
	check(true)
	if _, err := session.Cancel(ctx, first.RunID); err != nil {
		t.Fatal(err)
	}
	events := adaptertest.Drain(t, firstStream, time.Second)
	for {
		event := adaptertest.Next(t, stream, time.Second)
		events = append(events, event)
		if event.Type == protocol.TypeRunStarted {
			break
		}
	}
	check(false)
	steer := queued
	steer.Delivery, steer.TargetRunID = protocol.DeliverySteer, second.RunID
	_, _, err = session.Submit(ctx, adapter.SubmitRequest{Request: steer})
	var refusal *adapter.UnsupportedControlError
	if !errors.As(err, &refusal) || refusal.Feature != protocol.FeatureSkillSelection || refusal.Reason != adapter.ControlUnsatisfiable {
		t.Fatalf("steer refusal = %v", err)
	}
	check(false)
	if _, err := session.Cancel(ctx, second.RunID); err != nil {
		t.Fatal(err)
	}
	check(true)
	events = append(events, adaptertest.Drain(t, stream, time.Second)...)
	adaptertest.AssertProtocolValidQueued(t, []adaptertest.QueuedSubmission{
		{Request: plainSubmit, Admission: first, Cancelled: true},
		{Request: queued, Admission: second, Cancelled: true},
	}, testDescriptor(t), events, adaptertest.Opened(userOpen))
}
