package agent

import (
	"context"
	"errors"
	"time"

	"github.com/luoyjx/mini-loop/go/astcontext"
	"github.com/luoyjx/mini-loop/go/decisions"
	"github.com/luoyjx/mini-loop/go/diagnostics"
	"github.com/luoyjx/mini-loop/go/efficiency"
	"github.com/luoyjx/mini-loop/go/memory"
	"github.com/luoyjx/mini-loop/go/shell"
	"github.com/luoyjx/mini-loop/go/spill"
	"github.com/luoyjx/mini-loop/go/userresources"
	"github.com/luoyjx/mini-loop/go/workflows"
	"github.com/luoyjx/mini-loop/go/worktrees"
)

const (
	DefaultModelConcurrency ConcurrencyLimit = 8
	DefaultSessionMaxRounds                  = 50
	MaxRememberedOwners                      = 10000
	MaxCleanupErrors                         = 100
	DefaultShutdownGrace                     = 250 * time.Millisecond
	DefaultDeleteGrace                       = 5 * time.Second
)

// Identity/workspace are stamped by the manager, not accepted in a template.
type SessionDefaults struct {
	Model                                string
	PermissionMode                       PermissionMode
	MaxRounds, MaxTokens, TokenThreshold int
	SubagentMaxDepth, SubagentMaxRounds  int
	// TurnTokenBudget bounds what one turn and everything it delegates may
	// spend. ProjectDocMaxBytes loads AGENTS.md into bound sessions. Zero is off.
	TurnTokenBudget, ProjectDocMaxBytes int
	System                              *string
}

type SessionBinding struct {
	ID        SessionID
	Owner     OwnerID
	Workspace string
	Mode      PermissionMode
}

type WorkspaceFactory interface {
	WorkspaceFor(context.Context, SessionID) (string, error)
}
type BashFactory interface {
	BashFor(context.Context, SessionBinding) (BashExecutor, error)
}

// Services must be concurrency-safe when shared across the fleet. Factories
// may inspect the manager, but cannot recursively create/delete/stop it.
type ManagerServices struct {
	TokenEfficiency *efficiency.Runtime
	Tools           *ToolCatalog
	GuardianEnabled bool
	// A nonnil immutable operator config explicitly installs four AST read tools.
	ASTConfig           *astcontext.Config
	DiagnosticsProvider diagnostics.Provider
	SessionQueryTools   bool
	MCPTools            bool
	MCPServers          []ManagedMCPServer
	WorkflowTools       bool
	WorkflowService     *WorkflowService
	WorkflowCaps        *workflows.DefinitionCaps
	WorkflowAttemptPool *workflows.AttemptPool
	TeamTools           bool
	// Memory is the shared fallback when no owner resource resolver is configured.
	// Nil creates WorkspaceRoot/.memory during manager construction.
	// Managed runtimes always receive an owner-bound view of this store.
	Memory           *memory.Store
	MemoryAuto       *bool
	MemoryTools      bool
	UserResources    *userresources.Resolver
	DecisionTools    bool
	DecisionProvider decisions.Provider
	DecisionLLM      DecisionLLMConfig
	SelfAuditTools   bool
	SelfAuditView    SelfAuditView
	GoalTools        bool
	PlanModeTools    bool
	PlanApprover     PlanApprover
	StateStore       StateStore
	CronTools        bool
	BackgroundTools  bool
	WorktreeTools    bool
	Worktrees        *worktrees.Manager
	TaskTools        bool
	Trajectories     TrajectoryStore
	Build            string
	Spill            spill.Store
	Provider         Provider
	Recovery         Recovery
	// Used only when Recovery is nil. Pointer values are copied by the manager;
	// Waiter and Jitter remain shared dependencies under the service contract.
	DefaultRecoveryConfig *RecoveryConfig
	StreamProgress        StreamProgressConfig
	BashFactory           BashFactory
	// Sandbox binds the default shell factory. A custom BashFactory owns this
	// boundary itself; configuring both is rejected before allocation.
	Sandbox         shell.Sandbox
	Skills          SkillSource
	Approvals       *ApprovalBroker
	ActionJournal   ActionJournal
	Secrets         ApprovalRedactor
	Hooks           GateHooks
	SystemBuilder   SystemBuilder
	Compactor       Compactor
	Subagents       SubagentProvider
	RoleToolPolicy  RoleToolPolicy
	CachePolicy     CachePolicy
	StuckDetector   StuckDetector
	StopHooks       []StopHook
	UserPromptHooks []UserPromptHook
	// Nil selects lifecycle defaults; an explicit list replaces background/team
	// injection, including an empty list. The manager copies without widening.
	Injectors                 []MessageInjector
	EventSink                 EventSink
	ModelLimiter, ToolLimiter *ConcurrencyLimiter
}

type ManagerConfig struct {
	// EnableFeatures selects the full Source registry unless Services.Tools is
	// supplied. A default registry requires an explicit DiagnosticsProvider until
	// a default parser exists. Lifecycle injection still respects custom lists.
	EnableFeatures                    bool
	Efficiency                        *ManagerEfficiencyConfig
	TeamIdlePoll, TeamIdleTimeout     time.Duration
	StateLeaseTTL                     time.Duration
	WorkspaceRoot                     string
	BindableRoots                     []string
	WorkspaceFactory                  WorkspaceFactory
	Defaults                          SessionDefaults
	Services                          ManagerServices
	ModelConcurrency, ToolConcurrency ConcurrencyLimit
	ApprovalTimeout                   time.Duration
	ShutdownGrace, DeleteGrace        time.Duration
}

type CreateSessionRequest struct {
	ToolSelection  ToolSelection
	Owner          OwnerID
	Model          *string
	PermissionMode PermissionMode
	System         *string
	Workspace      *string
}

var ErrManagerStopped = errors.New("session manager is stopped")
var ErrSessionNotFound = errors.New("session not found")

type WorkspaceBindingStatus int

const (
	BindingForbidden WorkspaceBindingStatus = 403
	BindingInvalid   WorkspaceBindingStatus = 400
)

type WorkspaceBindingError struct {
	Status WorkspaceBindingStatus
	Detail string
}

func (err *WorkspaceBindingError) Error() string { return err.Detail }

// PreserveWorkspace retains manager-owned scratch. Bound workspaces are always retained.
type DeleteSessionOptions struct {
	PreserveWorkspace  bool
	RemoveTrajectories bool
}

type CleanupError struct {
	SessionID SessionID `json:"session_id"`
	Workspace string    `json:"workspace"`
	Error     string    `json:"error"`
}

type hostBashFactory struct{ sandbox shell.Sandbox }

func (factory hostBashFactory) SandboxPosture() shell.SandboxPosture {
	return shell.InspectSandbox(factory.sandbox)
}

func (factory hostBashFactory) BashFor(ctx context.Context, binding SessionBinding) (BashExecutor, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	return shell.New(shell.Config{Workspace: binding.Workspace, Sandbox: factory.sandbox})
}
