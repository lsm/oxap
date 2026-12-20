package protocol

import (
	"bytes"
	"encoding/json"
	"fmt"
)

const ProviderProfile = Protocol + ".model-provider-core"

const TypeProviderError EnvelopeType = "error"

type ProviderErrorPayload struct {
	Error            ProtocolError `json:"error"`
	ProtocolVersions []string      `json:"protocol_versions,omitempty"`
}

type InferenceID string

type ProviderEnvelope struct {
	Protocol           string                     `json:"protocol"`
	Version            string                     `json:"version"`
	Profile            string                     `json:"profile"`
	Type               EnvelopeType               `json:"type"`
	ID                 EnvelopeID                 `json:"id"`
	Payload            json.RawMessage            `json:"payload"`
	Sequence           *uint64                    `json:"sequence,omitempty"`
	TimestampMS        *int64                     `json:"timestamp_ms,omitempty"`
	InReplyTo          EnvelopeID                 `json:"in_reply_to,omitempty"`
	InferenceID        InferenceID                `json:"inference_id,omitempty"`
	CapabilityRevision string                     `json:"capability_revision,omitempty"`
	Extensions         map[string]json.RawMessage `json:"extensions,omitempty"`
}

func NewProviderEnvelope(typ EnvelopeType, id EnvelopeID, payload any) (ProviderEnvelope, error) {
	raw, err := json.Marshal(payload)
	if err != nil {
		return ProviderEnvelope{}, fmt.Errorf("marshal payload: %w", err)
	}
	return ProviderEnvelope{Protocol: Protocol, Version: Version, Profile: ProviderProfile, Type: typ, ID: id, Payload: raw}, nil
}

func (e *ProviderEnvelope) DecodePayload(dst any) error {
	if len(e.Payload) == 0 {
		return fmt.Errorf("decode payload: missing payload")
	}
	if err := json.Unmarshal(e.Payload, dst); err != nil {
		return fmt.Errorf("decode %s payload: %w", e.Type, err)
	}
	return nil
}

func ParseProviderEnvelope(data []byte) (ProviderEnvelope, error) {
	var envelope ProviderEnvelope
	decoder := json.NewDecoder(bytes.NewReader(data))
	if err := decoder.Decode(&envelope); err != nil {
		return ProviderEnvelope{}, fmt.Errorf("decode provider envelope: %w", err)
	}
	if err := ensureJSONEOF(decoder); err != nil {
		return ProviderEnvelope{}, err
	}
	return envelope, nil
}

const (
	TypeProviderUsageRequest  EnvelopeType = "provider.usage.request"
	TypeProviderUsageResponse EnvelopeType = "provider.usage.response"
)

type ProviderUsageRequest struct {
	CredentialRef string `json:"credential_ref,omitempty"`
	ProviderID    string `json:"provider_id,omitempty"`
}

type ProviderUsageResponse struct {
	Providers []ProviderUsage `json:"providers"`
}

type ProviderUsage struct {
	ProviderID  string  `json:"provider_id"`
	UsageStatus string  `json:"usage_status"`
	Meters      []Meter `json:"meters"`
}

type Meter struct {
	ID          string   `json:"id"`
	Kind        string   `json:"kind"`
	Unit        string   `json:"unit"`
	Used        string   `json:"used,omitempty"`
	Limit       string   `json:"limit,omitempty"`
	Remaining   string   `json:"remaining,omitempty"`
	UsedPercent *float64 `json:"used_percent,omitempty"`
	ResetsAt    string   `json:"resets_at,omitempty"`
	Status      string   `json:"status"`
	Source      string   `json:"source"`
	ObservedAt  string   `json:"observed_at"`
	Stale       bool     `json:"stale"`
}
