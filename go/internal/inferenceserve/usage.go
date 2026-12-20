package inferenceserve

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/lsm/oxap/go/internal/jsonwalk"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/providercatalog"
)

type usageCache struct {
	entries sync.Map
	rates   rateCache
}

type usageKey struct {
	provider string
	digest   [32]byte
}

type usageSnapshot struct {
	mu     sync.Mutex
	next   time.Time
	failed bool
	meters []protocol.Meter
}

func (r *Runner) UsageFor(ctx context.Context, req protocol.ProviderUsageRequest) (protocol.ProviderUsage, string) {
	if req.CredentialRef == "" {
		return r.Usage(ctx, req.ProviderID), ""
	}
	now := r.now()
	secret, code := r.grantedKey(req.ProviderID, req.CredentialRef, now)
	if code != "" {
		return protocol.ProviderUsage{}, CodeCredentialMissing
	}
	key := usageKey{req.ProviderID, sha256.Sum256([]byte(secret))}
	out := protocol.ProviderUsage{ProviderID: req.ProviderID, UsageStatus: "unavailable", Meters: []protocol.Meter{}}
	return r.usage.rates.merge(out, key, now), ""
}

func (r *Runner) Usage(ctx context.Context, id string) protocol.ProviderUsage {
	out := protocol.ProviderUsage{ProviderID: id, UsageStatus: "unsupported", Meters: []protocol.Meter{}}
	row, _ := catalogRow(r.Catalog, id)
	if row.Usage != nil || id == "openai" || id == "anthropic" {
		out.UsageStatus = "unavailable"
	}
	cred, ok := providercatalog.APIKeyForProvider(r.Catalog, r.Environment, id)
	if !ok {
		cred, ok = providercatalog.LookupCredential(r.Catalog, nil, r.stored(id), id)
	}
	key := usageKey{id, sha256.Sum256([]byte(cred.Key))}
	if ok && cred.Source != providercatalog.SourceOAuth && row.Usage != nil && usageDecoders[row.Usage.Shape] != nil && row.UsageAllowed(r.Environment) {
		out = r.endpointUsage(ctx, out, key, *row.Usage, cred.Key)
	}
	return r.usage.rates.merge(out, key, r.now())
}

func (r *Runner) endpointUsage(ctx context.Context, out protocol.ProviderUsage, key usageKey, endpoint providercatalog.Usage, secret string) protocol.ProviderUsage {
	if strings.ContainsAny(secret, "\r\n") {
		out.UsageStatus = "error"
		return out
	}

	entry, _ := r.usage.entries.LoadOrStore(key, new(usageSnapshot))
	s := entry.(*usageSnapshot)
	s.mu.Lock()
	defer s.mu.Unlock()
	now := r.usageTime()
	if !now.Before(s.next) {
		s.next = now.Add(time.Minute)
		meters, err := r.fetchUsage(ctx, endpoint, secret)
		s.refresh(meters, err, r.usageTime())
	}
	return s.reading(out)
}

func (s *usageSnapshot) refresh(meters []protocol.Meter, err error, now time.Time) {
	s.failed = err != nil
	if s.failed {
		return
	}
	observed := now.UTC().Format(time.RFC3339)
	for i := range meters {
		meters[i].ObservedAt = observed
	}
	s.meters = meters
}

func (s *usageSnapshot) reading(out protocol.ProviderUsage) protocol.ProviderUsage {
	out.UsageStatus = "ok"
	if s.failed {
		out.UsageStatus = "error"
	}
	for _, m := range s.meters {
		m.Stale = s.failed
		if m.UsedPercent != nil {
			m.UsedPercent = new(*m.UsedPercent)
		}
		out.Meters = append(out.Meters, m)
	}
	return out
}

func (r *Runner) usageTime() time.Time {
	if r.Now != nil {
		return time.UnixMilli(r.Now())
	}
	return time.Now()
}

func (r *Runner) fetchUsage(ctx context.Context, endpoint providercatalog.Usage, key string) ([]protocol.Meter, error) {
	client := http.Client{Timeout: 5 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	if r.Client != nil {
		client.Transport = r.Client.Transport
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint.URL, nil)
	if err != nil {
		return nil, err
	}
	if endpoint.Shape != "zai_quota_limit" {
		key = "Bearer " + key
	}
	req.Header.Set("Authorization", key)
	res, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return nil, errors.New("usage endpoint returned a non-200 status")
	}
	const limit = 65536
	body, err := io.ReadAll(io.LimitReader(res.Body, limit+1))
	if err != nil {
		return nil, err
	}
	if len(body) > limit {
		return nil, errors.New("usage response too large")
	}
	var root usageFields
	if jsonwalk.RejectDuplicateKeys(body) != nil || json.Unmarshal(body, &root) != nil {
		return nil, errUsage
	}
	return usageDecoders[endpoint.Shape](root)
}

var errWindow = errors.New("invalid OpenCode Go window")

func openCodeGo(root usageFields) ([]protocol.Meter, error) {
	var windows usageFields
	if json.Unmarshal(root["usage"], &windows) != nil {
		return nil, errWindow
	}
	var meters []protocol.Meter
	for _, name := range []string{"rolling", "weekly", "monthly"} {
		var fields map[string]json.RawMessage
		if json.Unmarshal(windows[name], &fields) != nil {
			return nil, errWindow
		}
		m, err := openCodeWindow(name, fields)
		if err != nil {
			return nil, err
		}
		meters = append(meters, m)
	}
	return meters, nil
}

func openCodeWindow(id string, fields map[string]json.RawMessage) (protocol.Meter, error) {
	var percent *uint8
	var reset, status string
	if json.Unmarshal(fields["percent"], &percent) != nil || percent == nil || *percent > 100 ||
		json.Unmarshal(fields["status"], &status) != nil || json.Unmarshal(fields["resetsAt"], &reset) != nil {
		return protocol.Meter{}, errWindow
	}
	layout := "2006-01-02T15:04:05Z"
	if len(reset) == 24 {
		layout = "2006-01-02T15:04:05.000Z"
	}
	if t, err := time.Parse(layout, reset); err != nil || t.Year() < 1970 || t.Format(layout) != reset {
		return protocol.Meter{}, errWindow
	}
	if status == "rate-limited" {
		status = "exhausted"
	} else if status != "ok" {
		return protocol.Meter{}, errWindow
	}
	if id == "rolling" {
		id = "five_hour"
	}
	return protocol.Meter{ID: id, Kind: "window", Unit: "percent", Source: "endpoint", Status: status, ResetsAt: reset, UsedPercent: new(float64(*percent))}, nil
}

type usageFields map[string]json.RawMessage

var usageDecoders = map[string]func(usageFields) ([]protocol.Meter, error){
	"opencode_go": openCodeGo, "minimax_remains": miniMax, "openrouter_key": openRouter,
	"deepseek_balance": deepSeek, "zai_quota_limit": zaiQuota,
}

var errUsage = errors.New("invalid usage response")
var decimal = regexp.MustCompile(`^-?[0-9]+(\.[0-9]+)?$`)

func readField[T any](raw json.RawMessage, dst *T) bool {
	return string(raw) != "null" && json.Unmarshal(raw, dst) == nil
}

func resetTime(ms int64) string {
	if ms < 0 || ms >= 253402300800000 {
		return ""
	}
	return time.UnixMilli(ms).UTC().Format("2006-01-02T15:04:05.000Z")
}

func miniMax(root usageFields) ([]protocol.Meter, error) {
	var base usageFields
	var pools []usageFields
	var code int64
	if !readField(root["base_resp"], &base) || !readField(base["status_code"], &code) || code != 0 {
		return nil, errUsage
	}
	if raw := root["model_remains"]; raw == nil || string(raw) == "null" {
		return nil, nil
	}
	if !readField(root["model_remains"], &pools) {
		return nil, errUsage
	}
	var meters []protocol.Meter
	for _, pool := range pools {
		var name string
		if !readField(pool["model_name"], &name) {
			return nil, errUsage
		}
		selected := name == "general" && meters == nil
		short, ok := miniWindow(pool, "five_hour", "current_interval_", "end_time", selected)
		week, valid := miniWindow(pool, "weekly", "current_weekly_", "weekly_end_time", selected)
		if !ok || !valid {
			return nil, errUsage
		}
		if selected {
			meters = []protocol.Meter{short, week}
		}
	}
	if meters == nil {
		return nil, errUsage
	}
	return meters, nil
}

func miniWindow(pool usageFields, id, prefix, end string, selected bool) (protocol.Meter, bool) {
	m := protocol.Meter{ID: id, Kind: "window", Unit: "percent", Source: "endpoint", Status: "unlimited"}
	var status uint8
	var used string
	var ms int64
	if !readField(pool[prefix+"status"], &status) || !readField(pool[prefix+"used_percent"], &used) || !readField(pool[end], &ms) {
		return m, false
	}
	if !selected || status == 3 {
		return m, true
	}
	digits, ok := strings.CutSuffix(used, "%")
	percent, err := strconv.ParseFloat(digits, 64)
	m.ResetsAt = resetTime(ms)
	m.UsedPercent = &percent
	m.Status = "ok"
	if status == 2 {
		m.Status = "exhausted"
	}
	return m, (status == 1 || status == 2) && ok && decimal.MatchString(digits) && err == nil && percent >= 0 && percent <= 100 && m.ResetsAt != ""
}

func amount(raw json.RawMessage, dst *string) bool {
	text := string(raw)
	if text == "" || text == "null" {
		return true
	}
	if !decimal.MatchString(text) {
		i := strings.IndexAny(text, "eE")
		if i < 0 || !decimal.MatchString(text[:i]) {
			return false
		}
		exp, err := strconv.Atoi(text[i+1:])
		if err != nil || exp < -30 || exp > 30 {
			return false
		}
		unsigned := strings.TrimPrefix(text[:i], "-")
		whole, fraction, _ := strings.Cut(unsigned, ".")
		digits := whole + fraction
		point := len(whole) + exp
		sign := text[:i-len(unsigned)]
		switch {
		case point <= 0:
			text = sign + "0." + strings.Repeat("0", -point) + digits
		case point >= len(digits):
			text = sign + digits + strings.Repeat("0", point-len(digits))
		default:
			text = sign + digits[:point] + "." + digits[point:]
		}
	}
	*dst = text
	return true
}

func openRouter(root usageFields) ([]protocol.Meter, error) {
	var key usageFields
	var reset string
	var byok bool
	if !readField(root["data"], &key) || key["usage"] == nil ||
		(key["limit_reset"] != nil && json.Unmarshal(key["limit_reset"], &reset) != nil) ||
		(key["include_byok_in_limit"] != nil && !readField(key["include_byok_in_limit"], &byok)) {
		return nil, errUsage
	}
	m := protocol.Meter{ID: "key", Kind: "spend", Unit: "usd", Source: "endpoint", Status: "ok"}
	if !amount(key["limit"], &m.Limit) || !amount(key["limit_remaining"], &m.Remaining) {
		return nil, errUsage
	}
	if m.Limit == "" {
		m.Status = "unlimited"
	} else if m.Remaining != "" && strings.Trim(m.Remaining, "-0.") == "" {
		m.Status = "exhausted"
	}
	field := map[string]string{"": "usage", "daily": "usage_daily", "weekly": "usage_weekly", "monthly": "usage_monthly"}[reset]
	if !byok && field != "" && (!amount(key[field], &m.Used) || field == "usage" && m.Used == "") {
		return nil, errUsage
	}
	return []protocol.Meter{m}, nil
}

func deepSeek(root usageFields) ([]protocol.Meter, error) {
	var available bool
	var infos []usageFields
	if !readField(root["is_available"], &available) || !readField(root["balance_infos"], &infos) {
		return nil, errUsage
	}
	var meters []protocol.Meter
	seen := map[string]bool{}
	for _, info := range infos {
		var currency, total string
		if !readField(info["currency"], &currency) || (currency != "CNY" && currency != "USD") || seen[currency] ||
			!readField(info["total_balance"], &total) || !decimal.MatchString(total) {
			return nil, errUsage
		}
		seen[currency] = true
		unit := strings.ToLower(currency)
		m := protocol.Meter{ID: "balance_" + unit, Kind: "balance", Unit: unit, Remaining: total, Source: "endpoint", Status: "ok"}
		if !available || strings.Trim(total, "-0.") == "" {
			m.Status = "exhausted"
		}
		meters = append(meters, m)
	}
	return meters, nil
}

var zaiWindows = map[[2]uint8]string{{3, 5}: "five_hour", {6, 1}: "weekly"}

func zaiQuota(root usageFields) ([]protocol.Meter, error) {
	var data usageFields
	var limits []usageFields
	if !readField(root["data"], &data) || !readField(data["limits"], &limits) {
		return nil, errUsage
	}
	var meters []protocol.Meter
	seen := map[string]bool{}
	for _, limit := range limits {
		var kind string
		var percent float64
		var reset *int64
		unit, number := uint8(3), uint8(5)
		if !readField(limit["type"], &kind) || !readField(limit["percentage"], &percent) ||
			(limit["unit"] != nil && !readField(limit["unit"], &unit)) || (limit["number"] != nil && !readField(limit["number"], &number)) ||
			(limit["nextResetTime"] != nil && json.Unmarshal(limit["nextResetTime"], &reset) != nil) {
			return nil, errUsage
		}
		m := protocol.Meter{Kind: "window", Unit: "percent", UsedPercent: &percent, Source: "endpoint", Status: "ok"}
		switch kind {
		case "TIME_LIMIT":
			m.ID, m.Unit = "mcp_monthly", "requests"
			if !amount(limit["currentValue"], &m.Used) || !amount(limit["usage"], &m.Limit) {
				return nil, errUsage
			}
		case "TOKENS_LIMIT", "CREDIT_LIMIT":
			m.ID = zaiWindows[[2]uint8{unit, number}]
		default:
			continue
		}
		if reset != nil {
			m.ResetsAt = resetTime(*reset)
		}
		if reset != nil && m.ResetsAt == "" || m.ID == "" || seen[m.ID] || percent < 0 || percent > 100 {
			return nil, errUsage
		}
		seen[m.ID] = true
		if percent == 100 {
			m.Status = "exhausted"
		}
		meters = append(meters, m)
	}
	if len(meters) == 0 {
		return nil, errUsage
	}
	return meters, nil
}
