package serve

import (
	"crypto/rand"
	"encoding/hex"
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
	return kind + "-" + g.tag + "-" + strconv.FormatUint(g.next.Add(1), 10)
}
