package agent

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"

	"github.com/luoyjx/mini-loop/go/protocol"
	"github.com/luoyjx/mini-loop/go/secrets"
	"github.com/luoyjx/mini-loop/go/workflows"
	"github.com/luoyjx/mini-loop/go/workspace"
)

type codexParityContract struct {
	Delegations []struct {
		Outcome  SubagentStatus
		Reported bool
		Answer   *string
		Events   []json.RawMessage
	}
	Budgets []struct {
		Limit      int
		Usage      protocol.TokenUsage
		StopReason protocol.StopReason `json:"stop_reason"`
		Spoken     string
		Calling    bool
		Calls      int
		Answer     string
		Stops      []TokenBudgetEvent
		Reminders  []string
	}
	Billing []struct {
		Usage  protocol.TokenUsage
		Tokens int
	}
	Summaries []struct {
		Threshold, Fixed, Rounds, Spoken int
		Requests                         []protocol.RequestPurpose
	}
	Instructions []struct {
		Files []struct {
			Path, Hex string
		}
		Workspace     string
		Roots         []string
		Limit         int
		Secret        replaceMasker
		Text, Section string
	}
}

func readCodexParity(t *testing.T) codexParityContract {
	t.Helper()
	data, err := os.ReadFile("../testdata/python-codex-parity.json")
	if err != nil {
		t.Fatal(err)
	}
	var fixture codexParityContract
	if err := json.Unmarshal(data, &fixture); err != nil {
		t.Fatal(err)
	}
	if len(fixture.Delegations) != 4 || len(fixture.Budgets) == 0 || len(fixture.Instructions) == 0 {
		t.Fatal("empty parity fixture")
	}
	return fixture
}

type delegateFunc func(context.Context, SubagentRequest) (string, error)

func (f delegateFunc) RunSubagent(ctx context.Context, request SubagentRequest) (string, error) {
	return f(ctx, request)
}

func subagentLifecycle(records []SessionEventRecord) (starts, ends []SubagentEvent) {
	for _, record := range records {
		if event, ok := record.Event.Subagent(); ok {
			switch record.Event.Kind() {
			case EventSubagentStart:
				starts = append(starts, event)
			case EventSubagentEnd:
				ends = append(ends, event)
			}
		}
	}
	return starts, ends
}

func paritySession(t *testing.T, provider Provider, rounds int) *Session {
	t.Helper()
	session, err := NewSession("parity", "tenant", provider, echoExecutor{}, rounds)
	if err != nil {
		t.Fatal(err)
	}
	return session
}

func TestEverySubagentStartIsAnsweredOnce(t *testing.T) {
	for _, row := range readCodexParity(t).Delegations {
		t.Run(fmt.Sprint(row.Outcome, row.Reported), func(t *testing.T) {
			// Go reads the rows Python wrote, outcome included.
			var stored []SessionEventRecord
			for _, data := range row.Events {
				record, err := DecodeStoredEvent(data)
				if err != nil {
					t.Fatal(err)
				}
				stored = append(stored, record)
			}
			starts, ends := subagentLifecycle(stored)
			if len(starts) != 1 || len(ends) != 1 || starts[0].RunID() == "" || starts[0].RunID() != ends[0].RunID() || ends[0].Role() != RoleExplore {
				t.Fatal(starts, ends)
			}
			status, failure, _ := ends[0].Outcome()
			if status != row.Outcome || (failure != "") != (row.Outcome == SubagentFailed) {
				t.Fatal(status, failure)
			}

			// ...and emits the same lifecycle itself.
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			session := paritySession(t, &FakeProvider{}, 2)
			session.subagents = delegateFunc(func(ctx context.Context, _ SubagentRequest) (string, error) {
				if row.Reported {
					return "", &SubagentFailure{Detail: "ValueError: worker vanished", Report: *row.Answer}
				}
				switch row.Outcome {
				case SubagentFailed:
					return "", errors.New("worker vanished")
				case SubagentCancelled:
					cancel()
					return "", ctx.Err()
				}
				return "found it", nil
			})
			answer, err := session.Delegate(ctx, "look", RoleExplore)
			if (err == nil) != (row.Answer != nil) || err == nil && answer != *row.Answer {
				t.Fatal(answer, err)
			}
			starts, ends = subagentLifecycle(session.Events())
			if len(starts) != 1 || len(ends) != 1 || starts[0].RunID() == "" || starts[0].RunID() != ends[0].RunID() {
				t.Fatal(starts, ends)
			}
			got, detail, _ := ends[0].Outcome()
			if got != row.Outcome || strings.Contains(detail, "worker vanished") != (row.Outcome == SubagentFailed) {
				t.Fatal(got, detail)
			}
		})
	}
}

func TestSubagentPanicStillEndsTheRun(t *testing.T) {
	session := paritySession(t, &FakeProvider{}, 2)
	session.subagents = delegateFunc(func(context.Context, SubagentRequest) (string, error) { panic("provider bug") })
	func() {
		defer func() { _ = recover() }()
		_, _ = session.Delegate(context.Background(), "look", RoleExplore)
	}()
	_, ends := subagentLifecycle(session.Events())
	if len(ends) != 1 {
		t.Fatal(ends)
	}
	if status, _, _ := ends[0].Outcome(); status != SubagentFailed {
		t.Fatal(status)
	}
}

func TestStoredSubagentRowsFromBeforeTheStatus(t *testing.T) {
	record, err := DecodeStoredEvent([]byte(`{"seq":1,"ts":10,"session":"s","transcript_epoch":1,"type":"subagent_end","role":"Explore","summary":"found"}`))
	if err != nil {
		t.Fatal(err)
	}
	event, _ := record.Event.Subagent()
	if status, _, _ := event.Outcome(); status != SubagentCompleted || event.Role() != RoleExplore {
		t.Fatal(event)
	}
}

// budgetProvider bills the same usage for every call.
type budgetProvider struct {
	mu    sync.Mutex
	usage protocol.TokenUsage
	calls int
	reply func(call int, request protocol.ModelRequest) ([]protocol.Block, protocol.StopReason)
}

func (p *budgetProvider) Complete(_ context.Context, request protocol.ModelRequest) (protocol.ModelReply, error) {
	p.mu.Lock()
	p.calls++
	call := p.calls
	p.mu.Unlock()
	content, stop := p.reply(call, request)
	reply := fakeReply(content, stop)
	reply.Usage = p.usage
	return reply, nil
}

func bashStep(call int) protocol.Block {
	id := "u" + strings.Repeat("x", call)
	return protocol.NewToolUse(id, protocol.BashToolInput(protocol.BashInput{Command: "echo " + id}))
}

func budgetReminders(messages []protocol.Message) []string {
	reminders := []string{}
	for _, message := range messages {
		blocks, _ := message.Content.Blocks()
		for _, block := range blocks {
			if text, ok := block.Text(); ok && strings.HasPrefix(text.Text, "<reminder>This turn") {
				reminders = append(reminders, text.Text)
			}
		}
	}
	return reminders
}

func TestTurnBudgetMatchesPython(t *testing.T) {
	fixture := readCodexParity(t)
	for _, row := range fixture.Billing {
		if got, reported := billableTokens(row.Usage); got != row.Tokens || !reported {
			t.Fatal(got, reported, row.Tokens)
		}
	}
	for i, row := range fixture.Budgets {
		provider := &budgetProvider{usage: row.Usage, reply: func(call int, _ protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
			var content []protocol.Block
			if row.Spoken != "" {
				content = append(content, protocol.NewTextBlock(row.Spoken))
			}
			if row.Calling {
				content = append(content, bashStep(call))
			}
			return content, row.StopReason
		}}
		session := paritySession(t, provider, 12)
		session.mode = ModeAuto
		session.turnTokenBudget = row.Limit
		answer, err := session.Run(context.Background(), "go")
		if err != nil || answer != row.Answer || provider.calls != row.Calls {
			t.Fatalf("case %d: %v, %d calls (want %d)\n got %q\nwant %q", i, err, provider.calls, row.Calls, answer, row.Answer)
		}
		stops := []TokenBudgetEvent{}
		for _, record := range session.Events() {
			if stop, ok := record.Event.TokenBudget(); ok {
				stops = append(stops, stop)
			}
		}
		if !reflect.DeepEqual(stops, row.Stops) || !reflect.DeepEqual(budgetReminders(session.Messages()), row.Reminders) {
			t.Fatalf("case %d: stops %v, reminders %v", i, stops, budgetReminders(session.Messages()))
		}
		// The limit belongs to the turn: the next one starts fresh.
		if _, err := session.Run(context.Background(), "again"); err != nil || row.Limit > 0 && provider.calls != 2*row.Calls {
			t.Fatal(err, provider.calls)
		}
	}
}

type countingProvider func(protocol.ModelRequest) protocol.ModelReply

func (p countingProvider) Complete(_ context.Context, request protocol.ModelRequest) (protocol.ModelReply, error) {
	return p(request), nil
}

// The provider counts a fixed part, which no summary shrinks, and the messages.
func TestSummariesComeWhenTheyHelpAsInPython(t *testing.T) {
	rows := readCodexParity(t).Summaries
	if len(rows) != 4 {
		t.Fatalf("got %d compaction scenarios, want 4", len(rows))
	}
	for _, row := range rows {
		var requests []protocol.RequestPurpose
		session := paritySession(t, countingProvider(func(request protocol.ModelRequest) protocol.ModelReply {
			requests = append(requests, request.Purpose)
			reply := fakeReply([]protocol.Block{protocol.NewTextBlock("so far")}, protocol.StopEndTurn)
			if request.Purpose != protocol.PurposeCompaction {
				spoken := protocol.NewTextBlock(strings.Repeat("y", row.Spoken))
				reply = fakeReply([]protocol.Block{spoken, bashStep(len(requests))}, protocol.StopToolUse)
			}
			reply.Usage = protocol.TokenUsage{InputTokens: protocol.IntegerUsageCount(row.Fixed + EstimateTokens(request.Messages)), OutputTokens: protocol.IntegerUsageCount(1)}
			return reply
		}), row.Rounds)
		files, err := workspace.NewFiles(t.TempDir())
		if err != nil {
			t.Fatal(err)
		}
		compactor := NewDefaultCompactor()
		compactor.TokenThreshold = row.Threshold
		session.files, session.compactor, session.mode = files, compactor, ModeAuto
		if _, err := session.Run(context.Background(), "go"); err != nil {
			t.Log(err)
		}
		if !reflect.DeepEqual(requests, row.Requests) {
			t.Errorf("fixed part %d:\n got %v\nwant %v", row.Fixed, requests, row.Requests)
		}
	}
}

func TestGrowthCountsFromTheSmallestSizeSinceTheSummary(t *testing.T) {
	var meter TokenMeter
	meter.settle(300, false)
	if got := meter.Grown(700); got != 700 {
		t.Fatal("without a summary everything is new", got)
	}
	for _, step := range []struct {
		size, grown int
		summarized  bool
	}{{5_000, 0, true}, {5_600, 600, false}, {4_000, 0, false}, {5_600, 1_600, false}, {9_000, 0, true}, {9_100, 100, false}} {
		meter.settle(step.size, step.summarized)
		if got := meter.Grown(step.size); got != step.grown {
			t.Fatal(step, got)
		}
	}
}

func TestDelegationTreeSharesOneBudget(t *testing.T) {
	usage := protocol.TokenUsage{InputTokens: protocol.IntegerUsageCount(90), OutputTokens: protocol.IntegerUsageCount(10)}
	provider := &budgetProvider{usage: usage, reply: func(call int, request protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		return []protocol.Block{bashStep(call)}, protocol.StopToolUse
	}}
	session := paritySession(t, provider, 50)
	session.turnTokenBudget = 400
	ctx, budget := withTurnBudget(context.Background(), session.turnTokenBudget)
	var wait sync.WaitGroup
	for range 3 {
		wait.Add(1)
		go func() {
			defer wait.Done()
			child, run, err := newSubagent(ctx, SubagentRequest{Parent: session.subagentParent(defaultRun(t)), Prompt: "dig", Role: RoleGeneralPurpose, RunContext: defaultRun(t)})
			if err != nil {
				t.Error(err)
				return
			}
			if answer, err := child.RunWithContext(ctx, "dig", run); err != nil || !strings.HasPrefix(answer, "[stopped: turn token budget exhausted") {
				t.Error(answer, err)
			}
		}()
	}
	wait.Wait()
	// Overshoot is bounded by what was in flight when the limit was crossed.
	if state := budget.snapshot(); state.Used < 400 || state.Used >= 700 || state.Used != 100*provider.calls {
		t.Fatal(state, provider.calls)
	}
}

func defaultRun(t *testing.T) RunContext {
	t.Helper()
	run, err := DefaultRunContext()
	if err != nil {
		t.Fatal(err)
	}
	return run
}

func TestProviderWithoutUsageStillReachesTheLimit(t *testing.T) {
	provider := &budgetProvider{reply: func(call int, _ protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		return []protocol.Block{bashStep(call)}, protocol.StopToolUse
	}}
	if err := json.Unmarshal([]byte(`{"input_tokens":null,"output_tokens":null}`), &provider.usage); err != nil {
		t.Skip("this protocol version cannot represent absent usage:", err)
	}
	session := paritySession(t, provider, 200)
	session.turnTokenBudget = 300
	answer, err := session.Run(context.Background(), "go")
	if err != nil || !strings.HasPrefix(answer, "[stopped: turn token budget exhausted") || provider.calls >= 20 {
		t.Fatal(answer, err, provider.calls)
	}
}

func TestProjectInstructionsMatchPython(t *testing.T) {
	for i, row := range readCodexParity(t).Instructions {
		root, err := filepath.EvalSymlinks(t.TempDir())
		if err != nil {
			t.Fatal(err)
		}
		for _, file := range row.Files {
			body, err := hex.DecodeString(file.Hex)
			if err != nil {
				t.Fatal(err)
			}
			path := filepath.Join(root, file.Path)
			if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, body, 0o600); err != nil {
				t.Fatal(err)
			}
		}
		roots := make([]string, len(row.Roots))
		for j, name := range row.Roots {
			roots[j] = filepath.Join(root, name)
		}
		var secrets TextMasker
		if row.Secret != "" {
			secrets = row.Secret
		}
		text := loadProjectInstructions(filepath.Join(root, row.Workspace), roots, row.Limit, secrets)
		if text != row.Text || instructionsSection(text) != row.Section {
			t.Fatalf("case %d\n got %q\nwant %q", i, text, row.Text)
		}
	}
}

func TestProjectInstructionsStayInsideTheProject(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	project := filepath.Join(root, "project")
	if err := os.MkdirAll(filepath.Join(project, ".git"), 0o700); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(root, "outside.md")
	if err := os.WriteFile(outside, []byte("OUTSIDE"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(project, "AGENTS.md")); err != nil {
		t.Fatal(err)
	}
	if text := loadProjectInstructions(project, []string{root}, 1000, nil); text != "" {
		t.Fatal(text)
	}
	if err := os.Mkdir(filepath.Join(project, "AGENTS.override.md"), 0o700); err != nil {
		t.Fatal(err)
	}
	if text := loadProjectInstructions(project, []string{root}, 1000, nil); text != "" {
		t.Fatal(text)
	}
}

func TestBoundSessionsAndTheirSubagentsSeeTheRulesReviewersDoNot(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "AGENTS.md"), []byte("RULE-ROOT"), 0o600); err != nil {
		t.Fatal(err)
	}
	var mu sync.Mutex
	var systems []string
	provider := stateProviderFunc(func(_ context.Context, request protocol.ModelRequest) (protocol.ModelReply, error) {
		mu.Lock()
		defer mu.Unlock()
		systems = append(systems, *request.System)
		return stateFinal(), nil
	})
	manager, err := NewSessionManager(ManagerConfig{
		WorkspaceRoot: filepath.Join(t.TempDir(), "sessions"), BindableRoots: []string{root},
		Defaults: SessionDefaults{ProjectDocMaxBytes: 1000}, Services: ManagerServices{Provider: provider},
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = manager.Stop(context.Background()) })
	bound, err := manager.Create(context.Background(), CreateSessionRequest{Owner: "alice", Workspace: &root})
	if err != nil {
		t.Fatal(err)
	}
	scratch, err := manager.Create(context.Background(), CreateSessionRequest{Owner: "alice"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := bound.Run(context.Background(), "go"); err != nil {
		t.Fatal(err)
	}
	if _, err := bound.core.Delegate(context.Background(), "look", RoleExplore); err != nil {
		t.Fatal(err)
	}
	guardian, err := bound.core.Guardian()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := guardian.Review(context.Background(), GuardianRequest{Tool: protocol.ToolBash}); err != nil {
		t.Fatal(err)
	}
	if _, err := scratch.Run(context.Background(), "go"); err != nil {
		t.Fatal(err)
	}
	var seen []bool
	for _, system := range systems {
		seen = append(seen, strings.Contains(system, "RULE-ROOT"))
	}
	if !reflect.DeepEqual(seen, []bool{true, true, false, false}) {
		t.Fatal(seen)
	}
}

func TestRuntimeFactsReturnAfterACompactionRemovedThem(t *testing.T) {
	session := paritySession(t, &FakeProvider{}, 2)
	session.runtimeFacts = "Current TodoWrite state:\n[ ] ship"
	session.todos = &TodoManager{}
	if _, err := session.todos.Update([]protocol.TodoItem{{Content: "ship", Status: "pending", ActiveForm: "shipping"}}); err != nil {
		t.Fatal(err)
	}
	session.runtimeFacts = ""
	if err := session.injectRuntimeFacts(context.Background(), ""); err != nil {
		t.Fatal(err)
	}
	if len(session.messages) != 1 {
		t.Fatal(session.messages)
	}
	if err := session.restoreRuntimeFacts(context.Background(), ""); err != nil || len(session.messages) != 1 {
		t.Fatal("re-sent facts that were still there", err, session.messages)
	}
	session.messages = []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent("[Context compressed.")}}
	if err := session.restoreRuntimeFacts(context.Background(), ""); err != nil || len(session.messages) != 2 {
		t.Fatal("the board stayed lost", err, session.messages)
	}
}

// A workflow worker runs a turn of its own, so it is bounded by the configured
// limit even though no parent turn's budget reaches it.
func TestWorkflowWorkerHasItsOwnBudget(t *testing.T) {
	usage := protocol.TokenUsage{InputTokens: protocol.IntegerUsageCount(100)}
	provider := &budgetProvider{usage: usage, reply: func(call int, _ protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		id := "g" + strings.Repeat("x", call)
		return []protocol.Block{protocol.NewToolUse(id, protocol.GlobToolInput(protocol.GlobInput{Pattern: id}))}, protocol.StopToolUse
	}}
	launch := workflowLaunch(t)
	runner, err := NewFreshWorkflowRunner(WorkflowRunnerConfig{Provider: provider, Owner: "owner", Workspace: t.TempDir(), TurnTokenBudget: 300,
		ResolveContext: func(context.Context, workflows.NodeAttempt) (RunContext, error) { return launch, nil }})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := runner.Run(context.Background(), workflowExecution(t, `{"type":"object"}`)); err == nil {
		t.Fatal("a stopped worker returned an artifact")
	}
	if provider.calls != 3 {
		t.Fatal(provider.calls)
	}
}

func TestLimitsReachEveryManagedConsumer(t *testing.T) {
	caps := workflows.DefaultDefinitionCaps()
	manager, err := NewSessionManager(ManagerConfig{
		WorkspaceRoot: t.TempDir(), Defaults: SessionDefaults{TurnTokenBudget: 70},
		Services: ManagerServices{Provider: &FakeProvider{}, WorkflowTools: true, WorkflowCaps: &caps},
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = manager.Stop(context.Background()) })
	session, err := manager.Create(context.Background(), CreateSessionRequest{Owner: "alice"})
	if err != nil {
		t.Fatal(err)
	}
	child, _, err := newSubagent(context.Background(), SubagentRequest{Parent: session.core.subagentParent(defaultRun(t)), Prompt: "dig", Role: RoleExplore, RunContext: defaultRun(t)})
	if err != nil {
		t.Fatal(err)
	}
	if session.core.turnTokenBudget != 70 || child.turnTokenBudget != 70 || manager.workflows.config.Worker.TurnTokenBudget != 70 {
		t.Fatal(session.core.turnTokenBudget, child.turnTokenBudget, manager.workflows.config.Worker.TurnTokenBudget)
	}
}

func TestAChildThatEndedOnAnErrorDidNotComplete(t *testing.T) {
	provider := stateProviderFunc(func(context.Context, protocol.ModelRequest) (protocol.ModelReply, error) {
		return protocol.ModelReply{}, errors.New("invalid api key")
	})
	session := paritySession(t, provider, 2)
	answer, err := session.Delegate(context.Background(), "look", RoleExplore)
	if err != nil || !strings.HasPrefix(answer, "[Error] ") || !strings.Contains(answer, "invalid api key") {
		t.Fatal(answer, err)
	}
	_, ends := subagentLifecycle(session.Events())
	if len(ends) != 1 {
		t.Fatal(ends)
	}
	if status, detail, _ := ends[0].Outcome(); status != SubagentFailed || !strings.Contains(detail, "invalid api key") {
		t.Fatal(status, detail)
	}
}

func hundredTokens() protocol.TokenUsage {
	return protocol.TokenUsage{InputTokens: protocol.IntegerUsageCount(90), OutputTokens: protocol.IntegerUsageCount(10)}
}

func TestAReviewThatDidNotFinishIsNotAVerdict(t *testing.T) {
	provider := &budgetProvider{usage: hundredTokens(), reply: func(call int, _ protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		return []protocol.Block{protocol.NewTextBlock("I will read the file first to decide whether to ALLOW this."), bashStep(call)}, protocol.StopToolUse
	}}
	guardian, err := paritySession(t, provider, 2).Guardian()
	if err != nil {
		t.Fatal(err)
	}
	for _, limit := range []int{100, 0} { // the budget ends it, then the rounds do
		ctx, _ := withTurnBudget(context.Background(), limit)
		if decision, err := guardian.Review(ctx, GuardianRequest{Tool: protocol.ToolBash}); err != nil || decision.Verdict != ReviewAbstain {
			t.Fatal(limit, decision, err)
		}
	}
}

// Each of these endings can stop right after "whether to ALLOW".
func TestOnlyAFinishedVerdictApproves(t *testing.T) {
	for stop, want := range map[protocol.StopReason]ReviewVerdict{
		protocol.StopRefusal: ReviewAbstain, protocol.StopMaxTokens: ReviewAbstain, protocol.StopPauseTurn: ReviewAbstain,
		"something_new": ReviewAbstain, protocol.StopEndTurn: ReviewAllow, protocol.StopSequence: ReviewAllow,
	} {
		provider := &budgetProvider{usage: hundredTokens(), reply: func(int, protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
			return []protocol.Block{protocol.NewTextBlock("I would ALLOW this")}, stop
		}}
		guardian, err := paritySession(t, provider, 5).Guardian()
		if err != nil {
			t.Fatal(err)
		}
		if decision, err := guardian.Review(context.Background(), GuardianRequest{Tool: protocol.ToolBash}); err != nil || decision.Verdict != want {
			t.Error(stop, decision, err)
		}
	}
}

// A last reply without text leaves the run with an earlier remark to return.
func TestTheVerdictIsWhatTheReviewerSaidLast(t *testing.T) {
	for _, stop := range []protocol.StopReason{protocol.StopRefusal, protocol.StopEndTurn} {
		provider := &budgetProvider{usage: hundredTokens(), reply: func(call int, _ protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
			if call == 1 {
				return []protocol.Block{protocol.NewTextBlock("Let me read the file before I answer ALLOW or DENY."), bashStep(call)}, protocol.StopToolUse
			}
			return []protocol.Block{}, stop
		}}
		guardian, err := paritySession(t, provider, 5).Guardian()
		if err != nil {
			t.Fatal(err)
		}
		if decision, err := guardian.Review(context.Background(), GuardianRequest{Tool: protocol.ToolBash}); err != nil || decision.Verdict != ReviewAbstain || provider.calls != 2 {
			t.Fatal(stop, decision, err, provider.calls)
		}
	}
}

// The refusal's message holds the counts, and those can contain the digits.
func TestARefusalIsNotReadAsA429OrA529(t *testing.T) {
	for _, used := range []int{42_900, 52_900} {
		policy, err := NewDefaultRecovery(RecoveryConfig{FallbackModel: "cheap"})
		if err != nil {
			t.Fatal(err)
		}
		models := []string{}
		_, err = policy.Recover(context.Background(), RecoveryInput{Streaming: true, Request: protocol.ModelRequest{
			Model: "m", MaxTokens: 8000, Purpose: protocol.PurposeAgentTurn,
			Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent("go")}},
		}}, RecoveryServices{Call: func(_ context.Context, request protocol.ModelRequest) (protocol.ModelReply, error) {
			models = append(models, request.Model)
			return protocol.ModelReply{}, fmt.Errorf("%w: %d of 40000", ErrTokenBudgetExhausted, used)
		}})
		if !errors.Is(err, ErrTokenBudgetExhausted) || len(models) != 1 {
			t.Fatal(used, err, models)
		}
	}
}

// The refused half would be requested again by every turn after this one.
func TestABudgetSmallerThanOneSummaryStillGetsPastIt(t *testing.T) {
	provider := &budgetProvider{usage: hundredTokens(), reply: func(_ int, request protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		if request.MaxTokens < 2_600 {
			return []protocol.Block{protocol.NewTextBlock("HAND")}, protocol.StopMaxTokens
		}
		return []protocol.Block{protocol.NewTextBlock("HANDOFF")}, protocol.StopEndTurn
	}}
	session := paritySession(t, provider, 2)
	files, err := workspace.NewFiles(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	session.files, session.compactor = files, NewDefaultCompactor()
	session.messages = []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent("TASK")}}
	ctx, _ := withTurnBudget(context.Background(), 100)
	if err := session.compact(ctx, "", true); err != nil {
		t.Fatal(err)
	}
	if wire, err := protocol.PythonJSON(session.messages, true, false); err != nil || !strings.Contains(wire, "HANDOFF") {
		t.Fatal(err, wire)
	}
}

func TestAGoalRoundTheTurnCannotPayForIsNotUsedUp(t *testing.T) {
	provider := &budgetProvider{usage: hundredTokens(), reply: func(int, protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		return []protocol.Block{protocol.NewTextBlock("done for now")}, protocol.StopEndTurn
	}}
	session := paritySession(t, provider, 5)
	session.turnTokenBudget = 100
	session.goals.current = &GoalRecord{ID: "g", Objective: "ship", Phase: GoalActive, Revision: 1, MaxRounds: 3}
	session.goals.armed = true
	for turn := 1; turn <= 4; turn++ {
		if answer, err := session.Run(context.Background(), "go"); err != nil || answer != "done for now" || provider.calls != turn {
			t.Fatal(turn, answer, err, provider.calls)
		}
	}
	if goal := session.goals.current; goal.Phase != GoalActive || goal.RoundsStarted != 0 || !session.goals.armed {
		t.Fatal(goal, session.goals.armed)
	}
	stops := 0
	for _, record := range session.Events() {
		if _, ok := record.Event.TokenBudget(); ok {
			stops++
		}
	}
	if stops != 4 {
		t.Fatal(stops)
	}
}

// refusedRetry answers once, cut off, and then finds the budget spent.
func refusedRetry(t *testing.T, escalate bool, content ...protocol.Block) (protocol.ModelReply, error, int) {
	t.Helper()
	policy, err := NewDefaultRecovery(RecoveryConfig{Escalate: &escalate})
	if err != nil {
		t.Fatal(err)
	}
	calls := 0
	reply, err := policy.Recover(context.Background(), RecoveryInput{Streaming: true, Request: protocol.ModelRequest{
		Model: "m", MaxTokens: 8000, Purpose: protocol.PurposeAgentTurn,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent("go")}},
	}}, RecoveryServices{Call: func(context.Context, protocol.ModelRequest) (protocol.ModelReply, error) {
		if calls++; calls == 2 || len(content) == 0 {
			return protocol.ModelReply{}, ErrTokenBudgetExhausted
		}
		return fakeReply(content, protocol.StopMaxTokens), nil
	}})
	return reply, err, calls
}

func TestARefusedRetryReturnsThePartAlreadyBought(t *testing.T) {
	for _, escalate := range []bool{true, false} {
		reply, err, calls := refusedRetry(t, escalate, protocol.NewTextBlock("PAID "))
		if err != nil || calls != 2 || len(reply.Content) != 1 || reply.StopReason != protocol.StopMaxTokens {
			t.Fatal(escalate, reply, err, calls)
		}
		if text, _ := reply.Content[0].Text(); text.Text != "PAID " {
			t.Fatal(text)
		}
	}
	if _, err, _ := refusedRetry(t, true); !errors.Is(err, ErrTokenBudgetExhausted) {
		t.Fatal(err)
	}
}

func TestHalfASummaryDoesNotReplaceTheTranscript(t *testing.T) {
	provider := &budgetProvider{usage: hundredTokens(), reply: func(_ int, request protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		if request.Purpose != protocol.PurposeCompaction {
			t.Error("unexpected request", request.Purpose)
		}
		return []protocol.Block{protocol.NewTextBlock("Decision: do NOT")}, protocol.StopMaxTokens
	}}
	session := paritySession(t, provider, 2)
	files, err := workspace.NewFiles(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	session.files, session.compactor = files, NewDefaultCompactor()
	session.messages = []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent("ORIGINAL TASK")}}
	ctx, _ := withTurnBudget(context.Background(), 100)
	if err := session.compact(ctx, "", true); !errors.Is(err, ErrTokenBudgetExhausted) || provider.calls != 1 {
		t.Fatal(err, provider.calls)
	}
	if text, _ := session.messages[0].Content.Plain(); len(session.messages) != 1 || text != "ORIGINAL TASK" {
		t.Fatal(session.messages)
	}
}

func TestAnIncompleteDecisionIsStillBilled(t *testing.T) {
	provider := &budgetProvider{usage: hundredTokens(), reply: func(int, protocol.ModelRequest) ([]protocol.Block, protocol.StopReason) {
		return []protocol.Block{protocol.NewTextBlock("{")}, protocol.StopMaxTokens
	}}
	decider, err := NewLLMDecisionProvider(paritySession(t, provider, 2), defaultRun(t), DecisionLLMConfig{})
	if err != nil {
		t.Fatal(err)
	}
	ctx, budget := withTurnBudget(context.Background(), 1000)
	if _, err := decider.Evaluate(ctx, readDecisionRuntimeFixture(t).LLM[0].Input); err == nil {
		t.Fatal("a cut-off decision was accepted")
	}
	if state := budget.snapshot(); provider.calls != 1 || state.Used != 100 {
		t.Fatal(provider.calls, state)
	}
}

func TestAnOverflowRetentionCannotShrinkFallsBackToTheBareOne(t *testing.T) {
	user := func(text string) protocol.Message {
		return protocol.Message{Role: protocol.RoleUser, Content: protocol.PlainContent(text)}
	}
	messages := []protocol.Message{user(strings.Repeat("t", 2000))}
	for i, output := range []string{"out", "out", strings.Repeat("o", 30_000)} {
		use := bashStep(i + 1)
		value, _ := use.ToolUse()
		messages = append(messages,
			protocol.Message{Role: protocol.RoleAssistant, Content: protocol.BlockContent(use)},
			protocol.Message{Role: protocol.RoleUser, Content: protocol.BlockContent(protocol.NewToolResult(value.ID, output, false))})
	}
	limit := EstimateTokens(messages) - 300
	policy, err := NewDefaultRecovery(RecoveryConfig{})
	if err != nil {
		t.Fatal(err)
	}
	calls, live := 0, messages
	_, err = policy.Recover(context.Background(), RecoveryInput{LiveHistory: messages, Request: protocol.ModelRequest{
		Model: "m", MaxTokens: 100, Purpose: protocol.PurposeAgentTurn, Messages: messages,
	}}, RecoveryServices{
		Call: func(_ context.Context, request protocol.ModelRequest) (protocol.ModelReply, error) {
			if calls++; EstimateTokens(request.Messages) > limit {
				return protocol.ModelReply{}, errors.New("prompt is too long")
			}
			return stateFinal(), nil
		},
		ReplaceHistory: func(history []protocol.Message) error { live = history; return nil },
	})
	if err != nil || calls != 2 || EstimateTokens(live) > limit {
		t.Fatal(err, calls, EstimateTokens(live), limit)
	}
}

// A masker matches whole values, so every place that cuts text must mask first.
func TestNoCutLeavesPartOfASecret(t *testing.T) {
	// In two parts: a secret scanner takes the whole for a real key.
	const secret = "sk-canary" + "-ABCDEFGHIJABCDEFGHIJABCDEFGHIJABCDEFGHIJ"
	registry := secrets.New(secrets.Config{})
	registry.RegisterValue("KEY", secret)
	said := protocol.Message{Role: protocol.RoleUser, Content: protocol.PlainContent(strings.Repeat(secret+" ", 2_000))}
	history := func() []protocol.Message {
		messages := []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent("task")}}
		for i := range 40 {
			if i == 5 {
				messages = append(messages, said)
			}
			step := bashStep(i + 1)
			use, _ := step.ToolUse()
			messages = append(messages, protocol.Message{Role: protocol.RoleAssistant, Content: protocol.BlockContent(step)},
				protocol.Message{Role: protocol.RoleUser, Content: protocol.BlockContent(protocol.NewToolResult(use.ID, "ok", false))})
		}
		return messages
	}
	check := func(t *testing.T, messages []protocol.Message) {
		t.Helper()
		wire, err := protocol.PythonJSON(messages, true, false)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(wire, "characters omitted") || strings.Contains(wire, "sk-canary") {
			t.Fatalf("%.600s", wire)
		}
	}
	for _, name := range []string{"summary", "snip", "in memory", "overflow"} {
		t.Run(name, func(t *testing.T) {
			var asked []protocol.Message
			calls := 0
			provider := stateProviderFunc(func(_ context.Context, request protocol.ModelRequest) (protocol.ModelReply, error) {
				if calls++; name == "overflow" && calls == 1 {
					return protocol.ModelReply{}, errors.New("400 prompt is too long")
				}
				asked = request.Messages
				return stateFinal(), nil
			})
			session := paritySession(t, provider, 5)
			session.secrets, session.messages = registry, history()
			files, err := workspace.NewFiles(t.TempDir())
			if err != nil {
				t.Fatal(err)
			}
			session.files = files
			compactor := NewDefaultCompactor()
			switch name {
			case "summary":
				compactor.TokenThreshold = 4_000
				session.compactor = compactor
				if err := session.compact(context.Background(), "", true); err != nil {
					t.Fatal(err)
				}
				check(t, asked)
			case "snip":
				compactor.TokenThreshold = EstimateTokens(session.messages) * 4 / 3 // over half, not over all
				session.compactor = compactor
				if err := session.compact(context.Background(), "", false); err != nil || calls != 0 {
					t.Fatal(err, calls)
				}
			case "in memory":
				session.compactor = InMemoryCompactor{4_000, 50}
				if err := session.compact(context.Background(), "", true); err != nil {
					t.Fatal(err)
				}
			case "overflow":
				session.compactor = InMemoryCompactor{1_000_000, 500}
				if _, err := session.Run(context.Background(), "go on"); err != nil || calls != 2 {
					t.Fatal(err, calls)
				}
			}
			check(t, session.messages)
		})
	}
}
