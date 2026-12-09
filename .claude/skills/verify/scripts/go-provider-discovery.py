#!/usr/bin/env python3
"""Observe Go discovery refreshes with an isolated loopback models endpoint."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[4]
GO = r'''
package main

import (
    "context"
    "fmt"
    "io"
    "net/http"
    "net/http/httptest"
    "os"
    "path/filepath"
    "slices"
    "sync/atomic"
    "time"

    "github.com/lsm/oxap/go/internal/provider"
    "github.com/lsm/oxap/go/providercatalog"
    "github.com/lsm/oxap/providers"
)

type answer struct {
    status int
    body string
}

func main() {
    const plan = "minimax-coding-plan"
    const metered = "deepseek"
    ctx := context.Background()
    var next atomic.Pointer[answer]
    var requests atomic.Int32
    server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
        if r.Method != http.MethodGet || r.URL.Path != "/v1/models" {
            http.NotFound(w, r)
            return
        }
        requests.Add(1)
        reply := next.Load()
        w.WriteHeader(reply.status)
        io.WriteString(w, reply.body)
    }))
    defer server.Close()

    catalog, err := providercatalog.Load(providers.Files)
    if err != nil { panic(err) }
    home, err := os.UserHomeDir()
    if err != nil { panic(err) }
    key := "synthetic-loopback"
    discoverer := provider.Discoverer{
        Catalog: catalog,
        Environment: []providercatalog.EnvironmentValue{{Name: "OXAP_BASE_URL", Value: server.URL + "/v1"}},
        Cache: provider.HomeListingCache(home),
    }
    selectProvider := func(id string) {
        catalogKey := providercatalog.CredentialKey(catalog, id)
        discoverer.Stored = func(asked string) *providercatalog.StoredCredential {
            if asked == catalogKey {
                return &providercatalog.StoredCredential{APIKey: &key}
            }
            return nil
        }
        discoverer.Catalog.Providers = slices.DeleteFunc(slices.Clone(catalog.Providers), func(row providercatalog.Provider) bool {
            return row.ID != id
        })
    }
    check := func(label string, mode provider.DiscoveryMode, models, refused []string, hits int32) {
        before := requests.Load()
        result := discoverer.Discover(ctx, mode)
        var got []string
        for _, model := range result.Models {
            got = append(got, model.Model.Provider + "/" + model.Model.ID)
        }
        seen := requests.Load() - before
        fmt.Printf("%s: models=%v refused=%v requests=%d\n", label, got, result.KeyRefused, seen)
        if !slices.Equal(got, models) || !slices.Equal(result.KeyRefused, refused) || seen != hits {
            panic("unexpected discovery result: " + label)
        }
    }
    force, cached := provider.DiscoverForceFetch, provider.DiscoverAllowCache
    seed := &answer{200, `{"data":[{"id":"previous-model"}]}`}
    malformed := &answer{200, `{"data":[`}
    empty := &answer{200, `{"data":[]}`}
    unauthorized := &answer{401, ""}
    previous := []string{metered + "/previous-model"}
    selectProvider(metered)
    next.Store(seed)
    check("prime metered cache", force, previous, nil, 1)
    old := time.Now().Add(-2 * provider.ListingMaxAge)
    if err := os.Chtimes(filepath.Join(discoverer.Cache.Dir, "catalog-deepseek.json"), old, old); err != nil { panic(err) }
    next.Store(malformed)
    check("malformed metered refresh", force, previous, nil, 1)
    next.Store(empty)
    check("empty metered refresh", force, previous, nil, 1)
    next.Store(unauthorized)
    check("metered key refusal", force, previous, []string{metered}, 1)

    selectProvider(plan)
    next.Store(seed)
    check("prime plan cache", force, []string{plan + "/previous-model"}, nil, 1)
    next.Store(unauthorized)
    check("plan key refusal", force, nil, []string{plan}, 1)
    next.Store(malformed)
    check("malformed plan refresh", force, nil, nil, 1)
    next.Store(empty)
    check("empty plan refresh", force, nil, nil, 1)
    check("remembered plan refusal", cached, nil, []string{plan}, 0)
    next.Store(&answer{200, `{"data":[{"id":"current-model"}]}`})
    current := []string{plan + "/current-model"}
    check("healthy plan refresh", force, current, nil, 1)
    check("restored plan cache", cached, current, nil, 0)
    fmt.Printf("PASS: 11 discovery observations, %d loopback requests\n", requests.Load())
}
'''


def main():
    output = Path(sys.argv[1]).resolve()
    output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix='verify-discovery-', dir=ROOT / 'go') as directory, tempfile.TemporaryDirectory(prefix='verify-discovery-home-') as home:
        source = Path(directory) / 'main.go'
        source.write_text(GO)
        env = {'HOME': home, 'TMPDIR': home, 'NODE_ENV': 'test', 'PATH': os.environ['PATH']}
        for name in ('GOMODCACHE', 'GOCACHE'):
            if name in os.environ:
                env[name] = os.environ[name]
        result = subprocess.run(['go', 'run', str(source)], cwd=ROOT, env=env, text=True, capture_output=True, timeout=120)
        evidence = result.stdout + result.stderr + f'\nexit={result.returncode}\n'
        (output / 'result.txt').write_text(evidence)
        sys.stdout.write(evidence)
        raise SystemExit(result.returncode)


if __name__ == '__main__':
    main()
