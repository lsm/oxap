package native

import "encoding/json"

const (
	MethodThreadStart     = "thread/start"
	MethodThreadResume    = "thread/resume"
	MethodThreadCompact   = "thread/compact/start"
	MethodTurnStart       = "turn/start"
	MethodTurnInterrupt   = "turn/interrupt"
	MethodTurnStarted     = "turn/started"
	MethodTurnCompleted   = "turn/completed"
	MethodItemStarted     = "item/started"
	MethodItemCompleted   = "item/completed"
	MethodAgentDelta      = "item/agentMessage/delta"
	MethodReasoningDelta  = "item/reasoning/summaryTextDelta"
	MethodCommandApproval = "item/commandExecution/requestApproval"
	MethodFileApproval    = "item/fileChange/requestApproval"
	MethodUserInput       = "item/tool/requestUserInput"
	MethodMcpElicitation  = "mcpServer/elicitation/request"
	MethodTokenUsage      = "thread/tokenUsage/updated"
)

type ThreadTokenUsageUpdatedNotification struct {
	ThreadID   string           `json:"threadId"`
	TurnID     string           `json:"turnId"`
	TokenUsage ThreadTokenUsage `json:"tokenUsage"`
}

type ThreadTokenUsage struct {
	Total TokenUsageBreakdown `json:"total"`
	Last  TokenUsageBreakdown `json:"last"`
}

type TokenUsageBreakdown struct {
	TotalTokens       int64 `json:"totalTokens"`
	InputTokens       int64 `json:"inputTokens"`
	CachedInputTokens int64 `json:"cachedInputTokens"`
	OutputTokens      int64 `json:"outputTokens"`
}

type Thread struct {
	ID    string `json:"id"`
	Turns []Turn `json:"turns,omitempty"`
}

type Turn struct {
	ID     string     `json:"id"`
	Status TurnStatus `json:"status"`
	Items  []Item     `json:"items,omitempty"`
	Error  *TurnError `json:"error,omitempty"`
}

type TurnStatus string

const (
	TurnCompleted   TurnStatus = "completed"
	TurnInterrupted TurnStatus = "interrupted"
	TurnFailed      TurnStatus = "failed"
	TurnInProgress  TurnStatus = "inProgress"
)

type TurnError struct {
	Message           string          `json:"message"`
	CodexErrorInfo    json.RawMessage `json:"codexErrorInfo,omitempty"`
	AdditionalDetails *string         `json:"additionalDetails,omitempty"`
	Misalignment      json.RawMessage `json:"misalignment,omitempty"`
}

type ThreadCompactParams struct {
	ThreadID string `json:"threadId"`
}
type ErrorNotification struct {
	ThreadID string    `json:"threadId"`
	TurnID   string    `json:"turnId"`
	Error    TurnError `json:"error"`
}

type ThreadStartParams struct {
	Ephemeral             bool            `json:"ephemeral,omitempty"`
	Model                 string          `json:"model,omitempty"`
	Cwd                   string          `json:"cwd,omitempty"`
	ApprovalPolicy        string          `json:"approvalPolicy,omitempty"`
	Sandbox               string          `json:"sandbox,omitempty"`
	Config                map[string]any  `json:"config,omitempty"`
	ExperimentalRaw       json.RawMessage `json:"experimentalRawEvents,omitempty"`
	BaseInstructions      string          `json:"baseInstructions,omitempty"`
	DeveloperInstructions string          `json:"developerInstructions,omitempty"`
}

type ThreadStartResponse struct {
	Thread        Thread  `json:"thread"`
	Model         string  `json:"model,omitempty"`
	ModelProvider string  `json:"modelProvider,omitempty"`
	ServiceTier   *string `json:"serviceTier,omitempty"`
	Cwd           string  `json:"cwd,omitempty"`
}

type ThreadResumeParams struct {
	ThreadID       string         `json:"threadId"`
	Cwd            string         `json:"cwd,omitempty"`
	ApprovalPolicy string         `json:"approvalPolicy,omitempty"`
	Sandbox        string         `json:"sandbox,omitempty"`
	Config         map[string]any `json:"config,omitempty"`
}

type ThreadResumeResponse struct {
	Thread            Thread          `json:"thread"`
	Model             string          `json:"model"`
	ModelProvider     string          `json:"modelProvider"`
	Cwd               string          `json:"cwd"`
	ApprovalPolicy    json.RawMessage `json:"approvalPolicy,omitempty"`
	ApprovalsReviewer json.RawMessage `json:"approvalsReviewer,omitempty"`
	Sandbox           json.RawMessage `json:"sandbox,omitempty"`
	ReasoningEffort   string          `json:"reasoningEffort,omitempty"`
}

type UserInput struct {
	Type         string        `json:"type"`
	Text         string        `json:"text,omitempty"`
	URL          string        `json:"url,omitempty"`
	TextElements []TextElement `json:"textElements,omitempty"`
}

type TextElement struct {
	ByteRange   ByteRange `json:"byteRange"`
	Placeholder *string   `json:"placeholder,omitempty"`
}

type ByteRange struct {
	Start uint64 `json:"start"`
	End   uint64 `json:"end"`
}

type TurnStartParams struct {
	ThreadID              string          `json:"threadId"`
	Input                 []UserInput     `json:"input"`
	Model                 string          `json:"model,omitempty"`
	ApprovalPolicy        string          `json:"approvalPolicy,omitempty"`
	DeveloperInstructions string          `json:"developerInstructions,omitempty"`
	Effort                string          `json:"effort,omitempty"`
	OutputSchema          json.RawMessage `json:"outputSchema,omitempty"`
}

type TurnStartResponse struct {
	Turn Turn `json:"turn"`
}

type TurnInterruptParams struct {
	ThreadID string `json:"threadId"`
	TurnID   string `json:"turnId"`
}

type TurnInterruptResponse struct{}

type TurnStartedNotification struct {
	ThreadID string `json:"threadId"`
	Turn     Turn   `json:"turn"`
}

type TurnCompletedNotification struct {
	ThreadID string `json:"threadId"`
	Turn     Turn   `json:"turn"`
}

type AgentMessageDeltaNotification struct {
	ThreadID string `json:"threadId"`
	TurnID   string `json:"turnId"`
	ItemID   string `json:"itemId"`
	Delta    string `json:"delta"`
}

type ItemNotification struct {
	ThreadID string `json:"threadId"`
	TurnID   string `json:"turnId"`
	Item     Item   `json:"item"`
}

type Item struct {
	Type       string          `json:"type"`
	ID         string          `json:"id"`
	Text       string          `json:"text,omitempty"`
	Moderation json.RawMessage `json:"moderation,omitempty"`
	Command    string          `json:"command,omitempty"`
	Cwd        string          `json:"cwd,omitempty"`
	Path       string          `json:"path,omitempty"`
	Changes    []FileChange    `json:"changes,omitempty"`
	Server     string          `json:"server,omitempty"`
	Tool       string          `json:"tool,omitempty"`
	Status     string          `json:"status,omitempty"`
	Arguments  json.RawMessage `json:"arguments,omitempty"`
	Output     *string         `json:"aggregatedOutput,omitempty"`
	ExitCode   *int            `json:"exitCode,omitempty"`
	DurationMS *int64          `json:"durationMs,omitempty"`
	Result     json.RawMessage `json:"result,omitempty"`
	Error      *ToolError      `json:"error,omitempty"`
	Subagent   SubagentItem    `json:"-"`
}

type SubagentItem struct {
	Kind   string          `json:"kind"`
	Prompt string          `json:"prompt"`
	Raw    json.RawMessage `json:"-"`
}

func (item *Item) UnmarshalJSON(data []byte) error {
	type fields Item
	if err := json.Unmarshal(data, (*fields)(item)); err != nil {
		return err
	}
	if item.Type == "subAgentActivity" || item.Type == "collabAgentToolCall" {
		if err := json.Unmarshal(data, &item.Subagent); err != nil {
			return err
		}
		item.Subagent.Raw = append(item.Subagent.Raw[:0], data...)
	}
	return nil
}

type FileChange struct {
	Path string          `json:"path"`
	Kind json.RawMessage `json:"kind"`
	Diff string          `json:"diff"`
}

type ToolError struct {
	Message string `json:"message"`
}

type CommandApprovalParams struct {
	ThreadID              string          `json:"threadId"`
	TurnID                string          `json:"turnId"`
	ItemID                string          `json:"itemId"`
	Kind                  string          `json:"kind"`
	StartedAtMS           int64           `json:"startedAtMs"`
	ApprovalID            *string         `json:"approvalId,omitempty"`
	EnvironmentID         *string         `json:"environmentId"`
	Reason                *string         `json:"reason,omitempty"`
	NetworkContext        json.RawMessage `json:"networkApprovalContext,omitempty"`
	Command               *string         `json:"command,omitempty"`
	Cwd                   *string         `json:"cwd,omitempty"`
	CommandActions        json.RawMessage `json:"commandActions,omitempty"`
	AdditionalPermissions json.RawMessage `json:"additionalPermissions,omitempty"`
	AvailableDecisions    json.RawMessage `json:"availableDecisions,omitempty"`
	ExecPolicyAmendment   json.RawMessage `json:"proposedExecpolicyAmendment,omitempty"`
	NetworkAmendments     json.RawMessage `json:"proposedNetworkPolicyAmendments,omitempty"`
}

type FileApprovalParams struct {
	ThreadID    string  `json:"threadId"`
	TurnID      string  `json:"turnId"`
	ItemID      string  `json:"itemId"`
	StartedAtMS int64   `json:"startedAtMs"`
	Reason      *string `json:"reason,omitempty"`
	GrantRoot   *string `json:"grantRoot,omitempty"`
}

type ApprovalDecision string

const (
	ApprovalAccept           ApprovalDecision = "accept"
	ApprovalAcceptForSession ApprovalDecision = "acceptForSession"
	ApprovalDecline          ApprovalDecision = "decline"
	ApprovalCancel           ApprovalDecision = "cancel"
)

type ApprovalResponse struct {
	Decision ApprovalDecision `json:"decision"`
}

type McpElicitationRequestParams struct {
	ThreadID   string              `json:"threadId"`
	TurnID     *string             `json:"turnId"`
	ServerName string              `json:"serverName"`
	Mode       string              `json:"mode"`
	Message    string              `json:"message"`
	Meta       *McpElicitationMeta `json:"_meta"`
}

type McpElicitationMeta struct {
	ApprovalKind string          `json:"codex_approval_kind"`
	ToolName     string          `json:"tool_name"`
	Persist      json.RawMessage `json:"persist"`
}

type McpElicitationResponse struct {
	Action  string                      `json:"action"`
	Content any                         `json:"content"`
	Meta    *McpElicitationResponseMeta `json:"_meta"`
}

type McpElicitationResponseMeta struct {
	Persist string `json:"persist"`
}

type UserInputRequestParams struct {
	ThreadID         string              `json:"threadId"`
	TurnID           string              `json:"turnId"`
	ItemID           string              `json:"itemId"`
	Questions        []UserInputQuestion `json:"questions"`
	IsBlocking       bool                `json:"isBlocking"`
	AutoResolutionMS *int64              `json:"autoResolutionMs"`
}

type UserInputQuestion struct {
	ID       string             `json:"id"`
	Header   string             `json:"header"`
	Question string             `json:"question"`
	IsOther  bool               `json:"isOther"`
	IsSecret bool               `json:"isSecret"`
	Options  *[]UserInputOption `json:"options"`
}

type UserInputOption struct {
	Label       string `json:"label"`
	Description string `json:"description"`
}

type UserInputResponse struct {
	Answers map[string]UserInputAnswer `json:"answers"`
}

type UserInputAnswer struct {
	Answers []string `json:"answers"`
}
