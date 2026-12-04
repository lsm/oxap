package main

import (
	"context"
	"fmt"
	"os"
	"reflect"
	"time"

	"github.com/lsm/oxap/go/client"
	"github.com/lsm/oxap/go/protocol"
)

func main() {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	if err := verify(ctx, os.Args[1]); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func verify(ctx context.Context, address string) error {
	hub := client.New(address)
	session, err := hub.Open(ctx, "memory", "go-client-skills")
	if err != nil {
		return err
	}
	defer session.Close(ctx)

	list := func(enabled bool) error {
		catalog, err := session.Skills(ctx, client.AllowDegradedSkills(protocol.FeatureSkillsList))
		if err != nil {
			return err
		}
		skills := map[string]bool{}
		for _, skill := range catalog.Skills.Skills {
			skills[skill.Name] = skill.Enabled
		}
		if catalog.Revision != "reference-memory-v20" || catalog.Skills.SessionID != session.ID() ||
			len(catalog.Skills.Skills) != 2 || !reflect.DeepEqual(skills, map[string]bool{"scripted_skill": enabled, "inactive_skill": false}) {
			return fmt.Errorf("unexpected skill catalog: %+v", catalog)
		}
		return nil
	}

	if err := list(true); err != nil {
		return err
	}
	admitted, err := session.Submit(ctx, protocol.MessageSubmitRequest{
		Delivery:    protocol.DeliveryAuto,
		Messages:    []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("List my skills")}},
		SkillChoice: &protocol.SkillChoice{Disallowed: []string{"scripted_skill"}},
	})
	if err != nil {
		return err
	}
	if err := list(false); err != nil {
		return err
	}
	if _, err := session.Cancel(ctx, admitted.RunID); err != nil {
		return err
	}
	if err := list(true); err != nil {
		return err
	}
	fmt.Println("Session.Skills: 3 catalogs, scripted skill disabled in-run and restored after cancellation")
	return nil
}
