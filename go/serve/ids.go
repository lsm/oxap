package serve

import (
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"strconv"
	"sync/atomic"

	base "github.com/lsm/oxap/go/adapter"
)

type taggedIDs struct {
	tag  string
	next atomic.Uint64
}

func TaggedIDs() base.IDGenerator {
	var tag [4]byte
	_, _ = rand.Read(tag[:])
	return &taggedIDs{tag: hex.EncodeToString(tag[:])}
}

func (g *taggedIDs) NewID(kind string) string {
	n := g.next.Add(1)
	if kind == "opencode-message" {
		return fmt.Sprintf("msg_oxap%s%016d", g.tag, n)
	}
	return kind + "-" + g.tag + "-" + strconv.FormatUint(n, 10)
}
