// Package domain defines the resources shared by the harness and its API.
package domain

import (
	"slices"
	"time"
)

// Storage roots expose only a managed subdirectory of the current project.
type StorageVolume struct {
	ID          string `json:"id" yaml:"id"`
	Path        string `json:"path" yaml:"path"`
	Shared      bool   `json:"shared" yaml:"shared"`
	Description string `json:"description" yaml:"description"`
}

type StorageMount struct {
	ID        string `json:"id"`
	HostPath  string `json:"hostPath"`
	GuestPath string `json:"guestPath"`
}

type Machine struct {
	OwnerID       string `json:"ownerId,omitempty" yaml:"-"`
	WorkspaceRoot string `json:"workspaceRoot" yaml:"workspace_root,omitempty"`

	ID   string `json:"id" yaml:"id"`
	Name string `json:"name" yaml:"name"`

	Host         string   `json:"host" yaml:"host"`
	Port         int      `json:"port" yaml:"port"`
	User         string   `json:"user" yaml:"user"`
	KeyID        int      `json:"keyId" yaml:"-"`
	Jumps        []string `json:"jumps" yaml:"jumps,omitempty"`
	JumpHostOnly bool     `json:"jumpHostOnly" yaml:"jump_host_only,omitempty"`

	Properties []string `json:"properties" yaml:"properties,omitempty"`

	Sandbox    string   `json:"sandbox" yaml:"sandbox,omitempty"`
	GPUDevices []string `json:"gpuDevices" yaml:"gpu_devices,omitempty"`

	Storage          []StorageVolume `json:"storage" yaml:"storage,omitempty"`
	QuotaCommand     []string        `json:"quotaCommand" yaml:"quota_command,omitempty"`
	StorageMounts    []StorageMount  `json:"-" yaml:"-"`
	PoolVMCPUMinutes int             `json:"-" yaml:"-"`

	SingleUser bool `json:"singleUser" yaml:"single_user,omitempty"`
	Containers bool `json:"containers" yaml:"containers,omitempty"`

	// MicroVMCommand optionally overrides the built-in QEMU/KVM runner with an
	// administrator-installed runner using the documented root/network protocol.
	MicroVMCommand string `json:"microVMCommand" yaml:"microvm_command,omitempty"`
}

type Pool struct {
	OwnerID string `json:"ownerId,omitempty" yaml:"-"`
	// Managed by Zentrale. Pool YAML never accepts SSH key identifiers.
	KeyID      int    `json:"keyId" yaml:"-"`
	KnownHosts string `json:"knownHosts" yaml:"known_hosts,omitempty"`

	WorkspaceRoot string `json:"workspaceRoot" yaml:"workspace_root"`

	ID   string `json:"id" yaml:"id"`
	Name string `json:"name" yaml:"name"`

	MaxMachines  int  `json:"maxMachines" yaml:"max_machines"`
	VMCPUMinutes int  `json:"vmCpuMinutes" yaml:"vm_cpu_minutes,omitempty"`
	SharedHome   bool `json:"sharedHome" yaml:"shared_home"`
	SingleUser   bool `json:"singleUser" yaml:"single_user,omitempty"`

	Sandbox string `json:"sandbox" yaml:"sandbox,omitempty"`

	Storage      []StorageVolume `json:"storage" yaml:"storage,omitempty"`
	QuotaCommand []string        `json:"quotaCommand" yaml:"quota_command,omitempty"`

	Machines []Machine `json:"machines" yaml:"machines"`
}

type Source struct {
	ID        string `json:"id"`
	ProjectID string `json:"projectId"`
	Name      string `json:"name"`

	URL      string `json:"url"`
	KeyID    int    `json:"keyId"`
	ReadOnly bool   `json:"readOnly"`

	BindingID      string `json:"bindingId"`
	RepositoryName string `json:"repositoryName"`
	ProjectRoot    bool   `json:"projectRoot"`
}

type Project struct {
	// Managed workspaces derive their location from the selected machine or pool.
	// Directory also supports explicit user-selected paths and resolved runtime views.
	ManagedWorkspace bool `json:"managedWorkspace"`

	ID   string `json:"id"`
	Name string `json:"name"`

	OwnerID           string   `json:"ownerId,omitempty"`
	MemberIDs         []string `json:"memberIds,omitempty"`
	ReadOnlyMemberIDs []string `json:"readOnlyMemberIds,omitempty"`
	Emoji             string   `json:"emoji,omitempty"`
	Archived          bool     `json:"archived,omitempty"`
	ArchivePending    bool     `json:"archivePending,omitempty"`

	Directory  string   `json:"directory"`
	MachineIDs []string `json:"machineIds"`
	PoolIDs    []string `json:"poolIds"`

	CommitName  string `json:"commitName"`
	CommitEmail string `json:"commitEmail"`

	GitConnectionID         string   `json:"gitConnectionId"`
	RepositoryID            string   `json:"repositoryId"`
	RepositoryName          string   `json:"repositoryName"`
	RepositorySSHURL        string   `json:"repositorySshUrl"`
	RepositorySSHKeyID      int      `json:"repositorySshKeyId"`
	RepositoryCheckoutPaths []string `json:"repositoryCheckoutPaths"`
}

func (project Project) Owner() string {
	if project.OwnerID == "" {
		return InitialUserID
	}
	return project.OwnerID
}

func (project Project) HasMember(userID string) bool {
	return userID != "" && (userID == project.Owner() || slices.Contains(project.MemberIDs, userID))
}

func (project Project) CanWrite(userID string) bool {
	return project.HasMember(userID) && !project.Archived &&
		(userID == project.Owner() || !slices.Contains(project.ReadOnlyMemberIDs, userID))
}

func (project Project) RequiresTenantIsolation() bool {
	if project.Owner() != InitialUserID {
		return true
	}
	for _, id := range project.MemberIDs {
		if !slices.Contains(project.ReadOnlyMemberIDs, id) {
			return true
		}
	}
	return false
}

// Provider stores a connection/account. Model selection belongs to ModelChoice.
type Provider struct {
	OwnerID      string `json:"ownerId,omitempty"`
	Connected    bool   `json:"connected"`
	AccountLabel string `json:"accountLabel"`

	ID   string `json:"id"`
	Name string `json:"name"`
	Kind string `json:"kind"`

	BaseURL            string       `json:"baseUrl"`
	Credential         string       `json:"credential,omitempty"`
	AuthMode           string       `json:"authMode"`
	BillingMode        string       `json:"billingMode"`
	ResponsesTransport string       `json:"responsesTransport"`
	OAuth              *OAuthTokens `json:"oauth,omitempty"`

	OAuthClientID     string `json:"oauthClientId"`
	OAuthProjectID    string `json:"oauthProjectId"`
	OAuthClientSecret string `json:"oauthClientSecret,omitempty"`

	CatalogStatus string `json:"catalogStatus"`
	CatalogError  string `json:"catalogError"`
	ModelCount    int    `json:"modelCount"`
	ModalModelID  string `json:"modalModelId,omitempty"`
}

type OAuthTokens struct {
	AccessToken  string    `json:"accessToken"`
	RefreshToken string    `json:"refreshToken"`
	ExpiresAt    time.Time `json:"expiresAt"`
	AccountID    string    `json:"accountId"`
	AccountLabel string    `json:"accountLabel"`
}

type LanguageModel struct {
	ReasoningLevels   []string `json:"reasoningLevels"`
	ID                string   `json:"id"`
	ProviderID        string   `json:"providerId"`
	Name              string   `json:"name"`
	InferenceEndpoint string   `json:"inferenceEndpoint,omitempty"`

	ContextWindow int `json:"contextWindow"`

	InputPrice        float64 `json:"inputPrice"`
	OutputPrice       float64 `json:"outputPrice"`
	CachedPrice       float64 `json:"cachedPrice"`
	PricesKnown       bool    `json:"pricesKnown"`
	MetadataEstimated bool    `json:"metadataEstimated"`
}

type ModelMetadata struct {
	ContextWindow int `json:"contextWindow"`

	InputPrice  float64 `json:"inputPrice"`
	OutputPrice float64 `json:"outputPrice"`
	CachedPrice float64 `json:"cachedPrice"`
	PricesKnown bool    `json:"pricesKnown"`
}

type UsageSummary struct {
	InputTokens  int `json:"inputTokens"`
	OutputTokens int `json:"outputTokens"`
	CachedTokens int `json:"cachedTokens"`

	CacheInputTokens int `json:"cacheInputTokens"`
	CacheReadTokens  int `json:"cacheReadTokens"`
	CacheWriteTokens int `json:"cacheWriteTokens"`

	UnknownTokenCounts int `json:"unknownTokenCounts"`
	UnknownCacheWrites int `json:"unknownCacheWrites"`

	RealCost      float64 `json:"realCost"`
	FictionalCost float64 `json:"fictionalCost"`
	Estimated     bool    `json:"estimated"`
	UnknownPrices int     `json:"unknownPrices"`

	RequestCount int `json:"requestCount"`
}

type ModelChoice struct {
	ReasoningLevel string `json:"reasoningLevel"`
	ProviderID     string `json:"providerId"`
	ModelID        string `json:"modelId"`
}

type ModelDefaults struct {
	Main     ModelChoice `json:"main"`
	Approver ModelChoice `json:"approver"`
}

type HumanizerSettings struct {
	Model                 ModelChoice     `json:"model"`
	SpaceURL              string          `json:"spaceUrl"`
	SpaceEndpoint         string          `json:"spaceEndpoint"`
	UseHuggingFaceAccount bool            `json:"useHuggingFaceAccount"`
	SpaceBatch            bool            `json:"spaceBatch"`
	Hosted                HostedHumanizer `json:"hosted"`
}

type HostedHumanizer struct {
	ProviderID string `json:"providerId"`
	ModelID    string `json:"modelId"`
	Target     string `json:"target"`
}

type ProviderLogin struct {
	ID         string `json:"id"`
	ProviderID string `json:"providerId"`
	Method     string `json:"method"`
	Status     string `json:"status"`

	VerificationURL string `json:"verificationUrl"`
	UserCode        string `json:"userCode"`

	Interval  int       `json:"interval"`
	ExpiresAt time.Time `json:"expiresAt"`

	Error string `json:"error"`
}

type Repository struct {
	URL      string `json:"url"`
	ReadOnly bool   `json:"readOnly"`
}

type Agent struct {
	ExecutionTarget string       `json:"executionTarget,omitempty"`
	Repositories    []Repository `json:"repositories,omitempty"`
	ReasoningLevel  string       `json:"reasoningLevel"`
	ID              string       `json:"id"`
	ProjectID       string       `json:"projectId"`
	ParentID        string       `json:"parentId"`
	ApproverID      string       `json:"approverId"`
	Name            string       `json:"name"`
	ChatOwnerID     string       `json:"chatOwnerId,omitempty"` // Set only for a standalone short chat.
	RequireVPN      bool         `json:"requireVpn,omitempty"`
	ChatPinned      bool         `json:"chatPinned"`
	ChatNamed       bool         `json:"chatNamed,omitempty"` // A standalone chat was explicitly named.
	ChatUnpinnedAt  string       `json:"chatUnpinnedAt,omitempty"`
	ChatUpdatedAt   string       `json:"chatUpdatedAt,omitempty" graphql:"-"`

	TaskSources    []TaskSource `json:"taskSources,omitempty"`
	TaskWorktreeID string       `json:"taskWorktreeId,omitempty"` // Shared by the agents and branches of one task.

	// Conversation lineage is independent of ParentID (agent delegation).
	BranchRootID           string `json:"branchRootId,omitempty"`
	BranchParentID         string `json:"branchParentId,omitempty"`
	BranchMessageID        string `json:"branchMessageId,omitempty"`
	BranchMessageLineageID string `json:"branchMessageLineageId,omitempty"`

	Role       string `json:"role"`
	AgentType  string `json:"agentType,omitempty"` // The immutable specialization of a delegated worker.
	ProviderID string `json:"providerId"`
	ModelID    string `json:"modelId"`

	Status    string `json:"status"`
	MachineID string `json:"machineId"`
	Error     string `json:"error"`

	ContextStart  int    `json:"contextStart"`
	ContextTokens int    `json:"contextTokens"`
	Summary       string `json:"summary"`
}

type Message struct {
	ID      string `json:"id"`
	AgentID string `json:"agentId"`
	Role    string `json:"role"`
	// Empty for originals; copies and edited versions share the original ID.
	LineageID string `json:"lineageId,omitempty"`

	Content   string    `json:"content"`
	CreatedAt time.Time `json:"createdAt"`

	Wire        string       `json:"wire,omitempty"`
	CallID      string       `json:"callId,omitempty"`
	ToolName    string       `json:"toolName,omitempty"`
	Attachments []Attachment `json:"attachments"`
}

func (message Message) Lineage() string {
	if message.LineageID != "" {
		return message.LineageID
	}
	return message.ID
}

type Note struct {
	ID      string `json:"id"`
	AgentID string `json:"agentId"`

	Title   string `json:"title"`
	Content string `json:"content"`
}

type Question struct {
	ApproverUserID string `json:"approverUserId,omitempty"`

	ID      string `json:"id"`
	AgentID string `json:"agentId"`

	Title   string       `json:"title"`
	Options []string     `json:"options"`
	Mode    QuestionMode `json:"mode"`

	Status string `json:"status"`
	Answer string `json:"answer"`
}

type Approval struct {
	ID      string `json:"id"`
	AgentID string `json:"agentId"`

	Tool      string `json:"tool"`
	Arguments string `json:"arguments"`

	Allowed   bool      `json:"allowed"`
	Reason    string    `json:"reason"`
	Blanket   bool      `json:"blanket"`
	CreatedAt time.Time `json:"createdAt"`

	Wire     string `json:"wire,omitempty"`
	CallID   string `json:"callId,omitempty"`
	ToolName string `json:"toolName,omitempty"`
}

type Usage struct {
	TraceID    string `json:"traceId,omitempty"`
	Purpose    string `json:"purpose,omitempty"`
	ID         string `json:"id"`
	AgentID    string `json:"agentId"`
	ProviderID string `json:"providerId"`
	ModelID    string `json:"modelId"`

	InputTokens  int `json:"inputTokens"`
	OutputTokens int `json:"outputTokens"`
	CachedTokens int `json:"cachedTokens"`

	TokensKnown          bool `json:"tokensKnown"`
	CacheReadKnown       bool `json:"cacheReadKnown"`
	CacheWriteTokens     int  `json:"cacheWriteTokens"`
	CacheWriteLongTokens int  `json:"cacheWriteLongTokens"`
	CacheWriteKnown      bool `json:"cacheWriteKnown"`

	RealCost      float64 `json:"realCost"`
	FictionalCost float64 `json:"fictionalCost"`
	Estimated     bool    `json:"estimated"`
	CostKnown     bool    `json:"costKnown"`
}

type Job struct {
	ID        string `json:"id"`
	AgentID   string `json:"agentId"`
	MachineID string `json:"machineId"`

	Command   string `json:"command"`
	TimeoutMS int64  `json:"timeoutMs"`

	Status    string    `json:"status"`
	Output    string    `json:"output"`
	Error     string    `json:"error"`
	StartedAt time.Time `json:"startedAt"`
}

type Event struct {
	ID      int64  `json:"id"`
	Type    string `json:"type"`
	AgentID string `json:"agentId"`

	Data      string    `json:"data"`
	CreatedAt time.Time `json:"createdAt"`
}

// ProjectMove is the public status of a project relocation.
type ProjectMove struct {
	ID        string `json:"id"`
	ProjectID string `json:"projectId"`
	MachineID string `json:"machineId"`
	PoolID    string `json:"poolId"`
	Phase     string `json:"phase"`
	Error     string `json:"error"`
}

type ProjectOperation struct {
	ID        string `json:"id"`
	Kind      string `json:"kind"`
	Phase     string `json:"phase"`
	Active    bool   `json:"active"`
	Error     string `json:"error"`
	MachineID string `json:"machineId"`
	PoolID    string `json:"poolId"`
}
