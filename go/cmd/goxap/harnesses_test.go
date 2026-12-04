package main

import (
	"testing"

	"github.com/lsm/oxap/go/harness"
	"github.com/lsm/oxap/harnesses"
)

func TestEveryCatalogHarnessHasAGoAdapterPin(t *testing.T) {
	catalog, err := harness.Load(harnesses.Files)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range catalog.Harnesses {
		if _, ok := adapterPins[entry.ID]; !ok {
			t.Errorf("goxap check compares no Go adapter against %s", entry.ID)
		}
	}
	if len(adapterPins) != len(catalog.Harnesses) {
		t.Errorf("goxap check pins %d adapters against %d harnesses", len(adapterPins), len(catalog.Harnesses))
	}
}
