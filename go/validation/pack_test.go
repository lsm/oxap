package validation

import (
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func packDir(t *testing.T, names ...string) []string {
	t.Helper()
	dirs := make([]string, 0, len(names))
	for _, name := range names {
		dirs = append(dirs, filepath.Join(repositoryRoot(t), "fixtures", "packs", name))
	}
	return dirs
}

func TestPackLoadRefusals(t *testing.T) {
	cases := []struct {
		dirs  []string
		codes []string
	}{
		{[]string{"bad-unprefixed-name"}, []string{LoadPackUnprefixedName}},
		{[]string{"bad-foreign-prefix"}, []string{LoadPackForeignPrefix}},
		{[]string{"nested-parent", "nested-child"}, []string{LoadPackIDCollision}},
		{[]string{"duplicate-a", "duplicate-b"}, []string{LoadPackIDCollision}},
		{[]string{"bad-branch-undeclared-type"}, []string{LoadPackBranchUndeclaredType}},
		{[]string{"bad-branch-unpinned"}, []string{LoadPackBranchUnpinned}},
		{[]string{"bad-ungated-type"}, []string{LoadPackUngatedType}},
		{[]string{"bad-response-gated"}, []string{LoadPackResponseGated}},
		{[]string{"bad-role-undeclared"}, []string{LoadPackRoleUndeclared}},
		{[]string{"bad-reply-target-unknown"}, []string{LoadPackReplyTargetUnknown}},
		{[]string{"bad-reply-target-ambiguous"}, []string{LoadPackReplyTargetAmbiguous}},
		{[]string{"bad-refusal-undeclared"}, []string{LoadPackRefusalUndeclared}},
		{[]string{"bad-restates-core-member"}, []string{LoadPackRestatesCoreMember}},
		{[]string{"bad-member-target-unknown"}, []string{LoadPackMemberTargetUnknown}},
		{[]string{"bad-member-duplicate"}, []string{LoadPackMemberDuplicate}},
		{[]string{"bad-type-duplicate"}, []string{LoadPackTypeDuplicate}},
		{[]string{"bad-member-on-capabilities-updated"}, []string{LoadPackMemberTargetUnknown}},
		{[]string{"bad-schema-path-escape"}, []string{LoadPackSchemaPathEscape}},
		{[]string{"bad-external-ref"}, []string{LoadPackExternalRef}},
		{[]string{"bad-schema-id-escape"}, []string{LoadPackExternalRef}},
		{[]string{"bad-dependency-missing"}, []string{LoadPackDependencyMissing}},
		{[]string{"bad-fixture-claims-core"}, []string{LoadPackFixtureClaimsCore}},
		{[]string{"bad-ext-claim-without-pack"}, []string{LoadExtClaimWithoutPack}},
	}
	for _, tc := range cases {
		t.Run(strings.Join(tc.dirs, "+"), func(t *testing.T) {
			_, err := LoadPacks(packDir(t, tc.dirs...))
			if err == nil {
				t.Fatalf("pack loaded cleanly, want %v", tc.codes)
			}
			refusal, ok := err.(*PackLoadError)
			if !ok {
				t.Fatalf("refused without a load-error code: %v", err)
			}
			if got := strings.Join(refusal.Codes(), ","); got != strings.Join(tc.codes, ",") {
				t.Fatalf("load errors: got %v want %v (%s)", refusal.Codes(), tc.codes, refusal.Error())
			}
		})
	}
}

func TestPackDependencyIsExactAndDeclared(t *testing.T) {
	if _, err := LoadPacks(packDir(t, "client")); err == nil {
		t.Fatal("a pack loaded without its declared dependency")
	}
	if _, err := LoadPacks(packDir(t, "index", "client")); err != nil {
		t.Fatalf("declared cross-pack reference refused: %v", err)
	}
}

func TestPacksComposeWhenPrefixFree(t *testing.T) {
	packs, err := LoadPacks(packDir(t, "storage", "decoy"))
	if err != nil {
		t.Fatalf("prefix-free packs refused: %v", err)
	}
	set := NewPackSet(packs)
	if set.Type("com.example.storage.objects.read") == nil || set.Type("com.example.decoy.run.started") == nil {
		t.Fatal("a composed set lost one pack's vocabulary")
	}
	if set.Type("run.started") != nil {
		t.Fatal("a pack claimed a core type")
	}
}

func TestCoreClaimUnchangedWithPackLoaded(t *testing.T) {
	manifest := filepath.Join(repositoryRoot(t), "fixtures", "manifest.json")
	packs, err := LoadPacks(packDir(t, "decoy"))
	if err != nil {
		t.Fatal(err)
	}
	withPack, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	m, err := LoadManifest(manifest)
	if err != nil {
		t.Fatal(err)
	}
	bare := MustNew()
	root := filepath.Dir(manifest)
	for _, entry := range m.Fixtures {
		if entry.Kind == KindLoadInvalid || len(entry.Packs) > 0 || entry.Mode != "" {
			continue
		}
		data, err := os.ReadFile(filepath.Join(root, entry.Path))
		if err != nil {
			t.Fatal(err)
		}
		before := bare.ValidateBytes(data, entry.ID)
		after := withPack.ValidateBytes(data, entry.ID)
		if before.Valid() != after.Valid() || len(before.Diagnostics) != len(after.Diagnostics) {
			t.Fatalf("fixture %s changed meaning when a pack was loaded: %v -> %v", entry.ID, before.Diagnostics, after.Diagnostics)
		}
	}
}

func TestPackTurnsToleranceIntoConformance(t *testing.T) {
	data, err := os.ReadFile(filepath.Join(repositoryRoot(t), "fixtures", "valid", "ext-unpacked-type-tolerated.json"))
	if err != nil {
		t.Fatal(err)
	}
	tolerant, err := NewWith(Options{Mode: ModeTolerant})
	if err != nil {
		t.Fatal(err)
	}
	if result := tolerant.ValidateBytes(data, "unpacked"); !result.Valid() {
		t.Fatalf("an unclaimed type was not tolerated: %v", result.Diagnostics)
	}
	packs, err := LoadPacks(packDir(t, "storage"))
	if err != nil {
		t.Fatal(err)
	}
	for _, mode := range []Mode{ModeStrict, ModeTolerant} {
		v, err := NewWith(Options{Mode: mode, Packs: packs})
		if err != nil {
			t.Fatal(err)
		}
		result := v.ValidateBytes(data, "packed")
		if result.Valid() || !result.HasCode(CodeSchemaInvalid) {
			t.Fatalf("%s: a malformed packed envelope was accepted with its pack loaded: %v", mode, result.Diagnostics)
		}
	}
}

func TestPackedRunEventAdvancesTheCursor(t *testing.T) {
	packs, err := LoadPacks(packDir(t, "storage"))
	if err != nil {
		t.Fatal(err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	head := `{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core",`
	trace := "[" + strings.Join([]string{
		head + `"type":"capabilities.request","id":"capq","payload":{}}`,
		head + `"type":"capabilities.response","id":"capr","in_reply_to":"capq","capability_revision":"v1","payload":{"endpoint":{"id":"agent"},"features":{"com.example.storage.objects":{"level":"native"}}}}`,
		head + `"type":"session.message.submit.request","id":"req1","session_id":"s1","payload":{"delivery":"auto","session_id":"s1","messages":[{"role":"user","content":"go"}]}}`,
		head + `"type":"session.message.submit.response","id":"resp1","in_reply_to":"req1","session_id":"s1","payload":{"accepted":true,"admission":"started","effective_delivery":"start","requested_delivery":"auto","run_id":"r1","session_id":"s1","status":"running","submission_id":"sub1"}}`,
		head + `"type":"run.started","id":"ev1","session_id":"s1","run_id":"r1","sequence":1,"payload":{"run_id":"r1","session_id":"s1","status":"running"}}`,
		head + `"type":"com.example.storage.objects.changed","id":"ev2","session_id":"s1","run_id":"r1","sequence":2,"capability_revision":"v1","payload":{"session_id":"s1","key":"q3.csv"}}`,
		head + `"type":"run.completed","id":"ev3","session_id":"s1","run_id":"r1","sequence":3,"payload":{"final_response":{"role":"assistant","content":"ok"},"run_id":"r1","session_id":"s1","stop_reason":"end_turn"}}`,
	}, ",") + "]"
	if result := v.ValidateBytes([]byte(trace), "packed-run-event"); !result.Valid() {
		t.Fatalf("a packed run event broke the run bookkeeping: %v", result.Diagnostics)
	}
}

func TestCoreProjectionKeepsCoreRules(t *testing.T) {
	packs, err := LoadPacks(packDir(t, "storage"))
	if err != nil {
		t.Fatal(err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	valid := `{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core",` +
		`"type":"session.message.submit.request","id":"req1","session_id":"s1","payload":{"delivery":"auto",` +
		`"session_id":"s1","messages":[{"role":"user","content":"go"}],"com.example.storage.workspace":{"bucket":"reports"}}}`

	if result := v.ValidateBytes([]byte(valid), "member"); result.HasCode(CodeSchemaInvalid) {
		t.Fatalf("a declared member was refused: %v", result.Diagnostics)
	}
	strict := MustNew()
	if result := strict.ValidateBytes([]byte(valid), "member"); !result.HasCode(CodeSchemaInvalid) {
		t.Fatal("the closed core payload accepted an undeclared member without the pack")
	}
}

func TestDocumentReferencesFollowSchemaIDs(t *testing.T) {
	p := &Pack{Base: packBaseURI + "com.example.a/1.0.0/"}
	p.Descriptor.ID = "com.example.a"
	doc := map[string]any{"$defs": map[string]any{"x": map[string]any{
		"$id":        packBaseURI + "com.example.b/1.0.0/x.json",
		"properties": map[string]any{"y": map[string]any{"$ref": "y.json"}},
	}}}
	allowed := map[string]bool{p.Base + "types.schema.json": true, p.Base + "y.json": true}
	refusals := checkDocumentReferences(p, p.Base+"types.schema.json", doc, allowed)
	if len(refusals) != 2 {
		t.Fatalf("refusals = %v, want the identifier and the rebased reference", refusals)
	}
	if !strings.Contains(refusals[0].Message, "schema identifier") || !strings.Contains(refusals[1].Message, packBaseURI+"com.example.b/1.0.0/y.json") {
		t.Fatalf("refusals = %v", refusals)
	}

	doc = map[string]any{"$id": "alias.json", "properties": map[string]any{"y": map[string]any{"$ref": "y.json"}}}
	if refusals := checkDocumentReferences(p, p.Base+"types.schema.json", doc, allowed); len(refusals) != 0 {
		t.Fatalf("in-pack identifier refused: %v", refusals)
	}
}

func TestPackFixtureClaimsItsOwnTermOnly(t *testing.T) {
	_, err := LoadPacks(packDir(t, "storage", "bad-fixture-claims-sibling"))
	refusal, ok := err.(*PackLoadError)
	if !ok || !strings.Contains(refusal.Error(), "proves its own term") {
		t.Fatalf("sibling claim was not refused: %v", err)
	}
}

func TestPackedMemberOnCapabilitiesResponseIsJudgedAfterInstall(t *testing.T) {
	packs, err := LoadPacks(packDir(t, "descriptor-member"))
	if err != nil {
		t.Fatal(err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	head := `{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core",`
	trace := func(features string) string {
		return "[" + strings.Join([]string{
			head + `"type":"capabilities.request","id":"capq","payload":{}}`,
			head + `"type":"capabilities.response","id":"capr","in_reply_to":"capq","capability_revision":"v1","payload":{"endpoint":{"id":"agent"},"features":{` + features + `},"com.example.descriptor.region":"eu-west"}}`,
		}, ",") + "]"
	}
	if result := v.ValidateBytes([]byte(trace(`"com.example.descriptor.regions":{"level":"native"}`)), "advertised"); !result.Valid() {
		t.Fatalf("member gated on a key the same response advertises was refused: %v", result.Diagnostics)
	}
	if result := v.ValidateBytes([]byte(trace(``)), "unadvertised"); !result.HasCode(CodeUnavailableCapability) {
		t.Fatalf("member on an unadvertised key passed: %v", result.Diagnostics)
	}
}

func TestDocumentReferencesHaveNoDepthCutoff(t *testing.T) {
	p := &Pack{Base: packBaseURI + "com.example.a/1.0.0/"}
	p.Descriptor.ID = "com.example.a"
	var doc any = map[string]any{"$ref": "https://example.invalid/private.schema.json"}
	for i := 0; i < 100; i++ {
		doc = map[string]any{"properties": map[string]any{"x": doc}}
	}
	refusals := checkDocumentReferences(p, p.Base+"types.schema.json", doc, map[string]bool{})
	if len(refusals) != 1 || refusals[0].Code != LoadPackExternalRef {
		t.Fatalf("deep external reference not refused: %v", refusals)
	}
}

func TestPackFixturePathIsContainedBeforeOpen(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("symlink fixture")
	}
	base, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(base, "outside.json")
	if err := os.WriteFile(outside, []byte("[]"), 0o644); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(base, "pack")
	if err := os.MkdirAll(filepath.Join(dir, "fixtures"), 0o755); err != nil {
		t.Fatal(err)
	}
	write := func(name string, v any) {
		data, err := json.Marshal(v)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, name), data, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write("pack.json", map[string]any{
		"id": "com.example.linked", "version": "1.0.0", "schemas": []string{"types.schema.json"},
		"envelope_types": []any{map[string]any{"type": "com.example.linked.ping", "role": "event", "schema": "types.schema.json#/$defs/ping"}},
		"gates":          []any{map[string]any{"type": "com.example.linked.ping", "ungated": true}},
		"fixtures":       "fixtures/manifest.json",
	})
	write("types.schema.json", map[string]any{"$defs": map[string]any{"ping": map[string]any{"type": "object", "properties": map[string]any{"type": map[string]any{"const": "com.example.linked.ping"}}}}})
	write(filepath.Join("fixtures", "manifest.json"), map[string]any{"version": 1, "fixtures": []any{map[string]any{
		"id": "linked", "path": "trace.json", "kind": "positive", "valid": true, "phase": "", "codes": []any{}, "units": []string{"ext:com.example.linked/1.0.0"}, "provenance": []any{},
	}}})
	if err := os.Symlink(outside, filepath.Join(dir, "fixtures", "trace.json")); err != nil {
		t.Fatal(err)
	}
	packs, err := LoadPacks([]string{dir})
	if err != nil {
		t.Fatalf("pack with a symlinked fixture did not load (the refusal belongs to the run, not the load): %v", err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	_, err = v.validateManifest(packs[0].fixtures, ManifestOptions{Packs: packs, Owner: packs[0]}, false)
	if err == nil || !strings.Contains(err.Error(), "outside the pack root") {
		t.Fatalf("symlinked fixture was opened: %v", err)
	}
}

func writeTempPack(t *testing.T, files map[string]any) string {
	t.Helper()
	dir, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	for name, v := range files {
		data, err := json.Marshal(v)
		if err != nil {
			t.Fatal(err)
		}
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, data, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	return dir
}

func negativeCorpus(unit string, keys ...string) map[string]any {
	var entries []any
	for _, key := range keys {
		for aspect, code := range map[string]string{AspectGate: CodeUnavailableCapability, AspectHonour: CodeUnhonouredCapability} {
			entries = append(entries, map[string]any{
				"id": key + "-" + aspect, "path": key + "-" + aspect + ".json", "kind": KindSemanticInvalid, "valid": false, "phase": PhaseSemantic,
				"codes": []string{code}, "units": []string{unit}, "covers": []any{map[string]any{"capability": key, "aspect": aspect}}, "provenance": []any{},
			})
		}
	}
	return map[string]any{"version": 1, "fixtures": entries}
}

func TestPackKeysAreCheckedWithEmptyCorpus(t *testing.T) {
	dir := writeTempPack(t, map[string]any{
		"pack.json": map[string]any{
			"id": "com.example.empty", "version": "1.0.0", "schemas": []string{"types.schema.json"},
			"capability_keys": []string{"com.example.empty.things"},
			"envelope_types":  []any{map[string]any{"type": "com.example.empty.ping", "role": "event", "schema": "types.schema.json#/$defs/ping"}},
			"gates":           []any{map[string]any{"type": "com.example.empty.ping", "capability": "com.example.empty.things"}},
			"fixtures":        "fixtures/manifest.json",
		},
		"types.schema.json":      map[string]any{"$defs": map[string]any{"ping": map[string]any{"type": "object", "properties": map[string]any{"type": map[string]any{"const": "com.example.empty.ping"}}}}},
		"fixtures/manifest.json": map[string]any{"version": 1, "fixtures": []any{}},
	})
	_, err := LoadPacks([]string{dir})
	if err == nil || !strings.Contains(err.Error(), "no negative gate fixture") {
		t.Fatalf("pack with keys and an empty corpus loaded: %v", err)
	}
}

func TestRefusalSettlesEveryUnadvertisedGateAtOnce(t *testing.T) {
	unit := "ext:com.example.twin/1.0.0"
	dir := writeTempPack(t, map[string]any{
		"pack.json": map[string]any{
			"id": "com.example.twin", "version": "1.0.0", "schemas": []string{"types.schema.json"},
			"capability_keys": []string{"com.example.twin.left", "com.example.twin.right"},
			"envelope_types":  []any{map[string]any{"type": "com.example.twin.ping", "role": "event", "schema": "types.schema.json#/$defs/ping"}},
			"gates": []any{
				map[string]any{"type": "com.example.twin.ping", "ungated": true},
				map[string]any{"payload_type": "session.message.submit.request", "member": "com.example.twin.a", "capability": "com.example.twin.left"},
				map[string]any{"payload_type": "session.message.submit.request", "member": "com.example.twin.b", "capability": "com.example.twin.right"},
			},
			"payload_members": []any{
				map[string]any{"payload_type": "session.message.submit.request", "member": "com.example.twin.a", "schema": map[string]any{"type": "string"}},
				map[string]any{"payload_type": "session.message.submit.request", "member": "com.example.twin.b", "schema": map[string]any{"type": "string"}},
			},
			"fixtures": "fixtures/manifest.json",
		},
		"types.schema.json":      map[string]any{"$defs": map[string]any{"ping": map[string]any{"type": "object", "properties": map[string]any{"type": map[string]any{"const": "com.example.twin.ping"}}}}},
		"fixtures/manifest.json": negativeCorpus(unit, "com.example.twin.left", "com.example.twin.right"),
	})
	packs, err := LoadPacks([]string{dir})
	if err != nil {
		t.Fatal(err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	head := `{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core",`
	trace := func(refused string) string {
		return "[" + strings.Join([]string{
			head + `"type":"capabilities.request","id":"capq","payload":{}}`,
			head + `"type":"capabilities.response","id":"capr","in_reply_to":"capq","capability_revision":"v1","payload":{"endpoint":{"id":"agent"},"features":{}}}`,
			head + `"type":"session.message.submit.request","id":"req1","session_id":"s1","capability_revision":"v1","payload":{"delivery":"auto","session_id":"s1","messages":[{"role":"user","content":"go"}],"com.example.twin.a":"x","com.example.twin.b":"y"}}`,
			head + `"type":"error.response","id":"err1","in_reply_to":"req1","session_id":"s1","payload":{"error":{"code":"unsupported_feature","message":"no","details":{"feature":"` + refused + `","reason":"unadvertised"}}}}`,
		}, ",") + "]"
	}
	for _, key := range []string{"com.example.twin.left", "com.example.twin.right"} {
		if result := v.ValidateBytes([]byte(trace(key)), key); !result.Valid() {
			t.Fatalf("refusal naming %s was not accepted: %v", key, result.Diagnostics)
		}
	}
	if result := v.ValidateBytes([]byte(trace("com.example.twin.other")), "other"); !result.HasCode(CodeUnavailableCapability) {
		t.Fatalf("refusal naming neither gate passed: %v", result.Diagnostics)
	}
}

func TestInPackIdentifiersAreReferable(t *testing.T) {
	p := &Pack{Base: packBaseURI + "com.example.a/1.0.0/", documents: map[string]any{}}
	p.Descriptor.ID, p.Descriptor.Version = "com.example.a", "1.0.0"
	uri := p.Base + "types.schema.json"
	p.documents[uri] = map[string]any{"$defs": map[string]any{
		"a": map[string]any{"$id": "sub/a.json", "properties": map[string]any{"next": map[string]any{"$ref": "b.json"}}},
		"b": map[string]any{"$id": "sub/b.json", "type": "object"},
	}}
	p.order = []string{uri}
	if refusals := checkReferences([]*Pack{p}); len(refusals) != 0 {
		t.Fatalf("reference to an in-pack $id resource refused: %v", refusals)
	}
}

func TestPackedKeyIsMatchedExactly(t *testing.T) {
	packs, err := LoadPacks(packDir(t, "storage"))
	if err != nil {
		t.Fatal(err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	head := `{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core",`
	trace := func(advertised string) string {
		return "[" + strings.Join([]string{
			head + `"type":"capabilities.request","id":"capq","payload":{}}`,
			head + `"type":"capabilities.response","id":"capr","in_reply_to":"capq","capability_revision":"v1","payload":{"endpoint":{"id":"agent"},"features":{"` + advertised + `":{"level":"native"}}}}`,
			head + `"type":"session.message.submit.request","id":"req1","session_id":"s1","payload":{"delivery":"auto","session_id":"s1","messages":[{"role":"user","content":"go"}]}}`,
			head + `"type":"session.message.submit.response","id":"resp1","in_reply_to":"req1","session_id":"s1","payload":{"accepted":true,"admission":"started","effective_delivery":"start","requested_delivery":"auto","run_id":"r1","session_id":"s1","status":"running","submission_id":"sub1"}}`,
			head + `"type":"run.started","id":"ev1","session_id":"s1","run_id":"r1","sequence":1,"payload":{"run_id":"r1","session_id":"s1","status":"running"}}`,
			head + `"type":"com.example.storage.objects.changed","id":"ev2","session_id":"s1","run_id":"r1","sequence":2,"capability_revision":"v1","payload":{"session_id":"s1","key":"q3.csv"}}`,
			head + `"type":"run.completed","id":"ev3","session_id":"s1","run_id":"r1","sequence":3,"payload":{"final_response":{"role":"assistant","content":"ok"},"run_id":"r1","session_id":"s1","stop_reason":"end_turn"}}`,
		}, ",") + "]"
	}
	if result := v.ValidateBytes([]byte(trace("com.example.storage.objects")), "exact"); !result.Valid() {
		t.Fatalf("the pack's own key did not admit its event: %v", result.Diagnostics)
	}
	for _, alias := range []string{"session.message.com.example.storage.objects", "agent_control.com.example.storage.objects", "action.com.example.storage.objects"} {
		if result := v.ValidateBytes([]byte(trace(alias)), alias); !result.HasCode(CodeUnavailableCapability) {
			t.Fatalf("alias %s admitted a packed event: %v", alias, result.Diagnostics)
		}
	}
}

func TestPayloadMemberLocalReferencesAreAllowed(t *testing.T) {
	p := &Pack{Base: packBaseURI + "com.example.a/1.0.0/", documents: map[string]any{}}
	p.Descriptor.ID, p.Descriptor.Version = "com.example.a", "1.0.0"
	p.Descriptor.PayloadMembers = []PackPayloadMember{{
		PayloadType: "run.completed", Member: "com.example.a.extra",
		Schema: json.RawMessage(`{"$defs":{"value":{"type":"string"}},"$ref":"#/$defs/value"}`),
	}}
	if refusals := checkReferences([]*Pack{p}); len(refusals) != 0 {
		t.Fatalf("self-contained member schema refused: %v", refusals)
	}
}

func TestGateAdvertisementIsSnapshottedWithTheRequest(t *testing.T) {
	packs, err := LoadPacks(packDir(t, "storage"))
	if err != nil {
		t.Fatal(err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	head := `{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core",`
	advertised := `"com.example.storage.objects":{"level":"native"}`
	trace := func(atRequest, atResponse string) string {
		return "[" + strings.Join([]string{
			head + `"type":"capabilities.request","id":"capq","payload":{}}`,
			head + `"type":"capabilities.response","id":"capr","in_reply_to":"capq","capability_revision":"v1","payload":{"endpoint":{"id":"agent"},"features":{` + atRequest + `}}}`,
			head + `"type":"com.example.storage.objects.read","id":"read1","session_id":"s1","capability_revision":"v1","payload":{"session_id":"s1","bucket":"reports","key":"q3.csv"}}`,
			head + `"type":"capabilities.updated","id":"capu","capability_revision":"v2","sequence":1,"payload":{"previous_revision":"v1"}}`,
			head + `"type":"capabilities.request","id":"capq2","payload":{}}`,
			head + `"type":"capabilities.response","id":"capr2","in_reply_to":"capq2","capability_revision":"v2","payload":{"endpoint":{"id":"agent"},"features":{` + atResponse + `}}}`,
			head + `"type":"error.response","id":"err1","in_reply_to":"read1","session_id":"s1","payload":{"error":{"code":"com.example.storage.object_not_found","message":"no such object"}}}`,
		}, ",") + "]"
	}

	if result := v.ValidateBytes([]byte(trace("", advertised)), "later-advertised"); !result.HasCode(CodeUnavailableCapability) {
		t.Fatalf("a request made under an unadvertised key was excused by a later descriptor: %v", result.Diagnostics)
	}

	if result := v.ValidateBytes([]byte(trace(advertised, "")), "later-withdrawn"); !result.Valid() {
		t.Fatalf("a declared refusal was condemned by a later descriptor: %v", result.Diagnostics)
	}
}

func TestPackBehindSymlinkRunsItsCorpus(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("symlink fixture")
	}
	link := filepath.Join(t.TempDir(), "current")
	if err := os.Symlink(packDir(t, "storage")[0], link); err != nil {
		t.Fatal(err)
	}
	packs, err := LoadPacks([]string{link})
	if err != nil {
		t.Fatalf("pack behind a symlink refused: %v", err)
	}
	v, err := NewWith(Options{Packs: packs})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := v.validateManifest(packs[0].fixtures, ManifestOptions{Packs: packs, Owner: packs[0]}, false); err != nil {
		t.Fatalf("corpus of a pack behind a symlink did not run: %v", err)
	}
}
