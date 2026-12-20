package inferenceserve

import (
	"crypto/sha256"
	"math"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/lsm/oxap/go/protocol"
)

type rateCache struct {
	mu      sync.Mutex
	entries map[rateKey]rateObservation
	next    int64
}

var rateNames = [...]string{"requests", "tokens", "input_tokens", "output_tokens"}

type rateKey struct {
	usageKey
	id string
}

type rateObservation struct {
	meter             protocol.Meter
	observed, expires int64
}

func (c *rateCache) observe(id, secret string, headers http.Header, now int64) {
	rates := parseRates(headers, now)
	c.mu.Lock()
	defer c.mu.Unlock()
	key := usageKey{id, sha256.Sum256([]byte(secret))}
	for _, rate := range rates {
		if rate.meter.ID == "" {
			continue
		}
		slot := rateKey{key, rate.meter.ID}
		if c.entries[slot].observed > now {
			continue
		}
		if c.entries == nil {
			c.entries = make(map[rateKey]rateObservation)
			c.next = math.MaxInt64
		}
		c.entries[slot] = rate
		c.next = min(c.next, rate.expires)
	}
	c.prune(now)
}

func (c *rateCache) prune(now int64) {
	if now < c.next {
		return
	}
	c.next = math.MaxInt64
	for key, rate := range c.entries {
		if rate.expires <= now {
			delete(c.entries, key)
		} else {
			c.next = min(c.next, rate.expires)
		}
	}
}

func (c *rateCache) merge(out protocol.ProviderUsage, key usageKey, now int64) protocol.ProviderUsage {
	c.mu.Lock()
	c.prune(now)
	defer c.mu.Unlock()
	for _, id := range rateNames {
		m := c.entries[rateKey{key, id}].meter
		if m.ID == "" {
			continue
		}
		m.Stale = out.UsageStatus == "error"
		if !m.Stale {
			out.UsageStatus = "ok"
		}
		out.Meters = append(out.Meters, m)
	}
	return out
}

var rateHeaders = [...]struct {
	prefix, suffix string
	index          int
}{
	{"anthropic-ratelimit-requests-", "", 0},
	{"anthropic-ratelimit-input-tokens-", "", 2},
	{"anthropic-ratelimit-output-tokens-", "", 3},
	{"x-ratelimit-", "-requests", 0},
	{"x-ratelimit-", "-tokens", 1},
}

func parseRates(headers http.Header, now int64) (rates [len(rateNames)]rateObservation) {
	for name, values := range headers {
		name = strings.ToLower(name)
		for _, h := range rateHeaders {
			rest, ok := strings.CutPrefix(name, h.prefix)
			if !ok {
				continue
			}
			field, ok := strings.CutSuffix(rest, h.suffix)
			if !ok {
				continue
			}
			r := &rates[h.index]
			for _, value := range values {
				switch field {
				case "limit":
					r.meter.Limit = rateAmount(value)
				case "remaining":
					r.meter.Remaining = rateAmount(value)
				case "reset":
					if ms := rateReset(value, h.suffix == "", now); ms >= 0 && ms < 253402300800000 {
						r.expires, r.meter.ResetsAt = ms, resetTime(ms)
					}
				}
			}
		}
	}
	for i := range rates {
		r := &rates[i]
		m := &r.meter
		if m.Limit == "" && m.Remaining == "" {
			continue
		}
		m.ID, m.Kind, m.Source, m.Status = rateNames[i], "rate", "headers", "ok"
		m.Unit = "tokens"
		if m.ID == "requests" {
			m.Unit = "requests"
		}
		if m.Remaining == "0" {
			m.Status = "exhausted"
		}
		m.ObservedAt, r.observed = resetTime(now), now
		if m.ResetsAt == "" {
			r.expires = now + 60000
		}
	}
	return rates
}

func rateAmount(value string) string {
	n, err := strconv.ParseUint(value, 10, 64)
	if err != nil {
		return ""
	}
	return strconv.FormatUint(n, 10)
}

var absoluteRateTime = regexp.MustCompile(`^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]([01]\d|2[0-3]):[0-5]\d)$`)
var ratePart = regexp.MustCompile(`^([\d.]+)(ms|s|m|h|d)`)
var rateUnits = map[string]float64{"ms": 1, "s": 1000, "m": 60000, "h": 3600000, "d": 86400000}

func rateReset(value string, absolute bool, now int64) int64 {
	if absolute {
		t, err := time.Parse(time.RFC3339, value)
		if err != nil || !absoluteRateTime.MatchString(value) {
			return -1
		}
		return t.UnixMilli()
	}
	if value == "" {
		return -1
	}
	var ms float64
	for value != "" {
		part := ratePart.FindStringSubmatch(value)
		if part == nil {
			return -1
		}
		n, err := strconv.ParseFloat(part[1], 64)
		if err != nil {
			return -1
		}
		ms += n * rateUnits[part[2]]
		if ms >= 253402300800000 {
			return -1
		}
		value = value[len(part[0]):]
	}
	return now + int64(math.Round(ms))
}
