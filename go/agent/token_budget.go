package agent

import (
	"context"
	"errors"
	"fmt"
	"sync"

	"github.com/luoyjx/mini-loop/go/protocol"
)

// budgetReminderPercent is where the model is told, once, while it can still
// use the remainder to finish.
const budgetReminderPercent = 80

// ErrTokenBudgetExhausted refuses a model call that would start after the turn
// has spent its tokens.
var ErrTokenBudgetExhausted = errors.New("turn token budget exhausted")

// TokenBudgetEvent reports the stop. Used may exceed Limit by the calls that
// were already in flight when the limit was crossed: usage is known only when a
// response arrives, so the gate is on starting work and not on finishing it.
type TokenBudgetEvent struct {
	Limit int `json:"limit"`
	Used  int `json:"used"`
}

const EventTokenBudgetExhausted SessionEventKind = "token_budget_exhausted"

func (event SessionEvent) TokenBudget() (TokenBudgetEvent, bool) {
	return event.tokenBudget, event.kind == EventTokenBudgetExhausted
}

// tokenBudget covers one turn and everything it delegates. It travels in the
// turn's context, so children, reviewers and decision queries draw on it, and
// teammates and workflow workers, which run turns of their own, do not.
type tokenBudget struct {
	mu          sync.Mutex
	limit, used int
}

type tokenBudgetKey struct{}

func turnBudget(ctx context.Context) *tokenBudget {
	budget, _ := ctx.Value(tokenBudgetKey{}).(*tokenBudget)
	return budget
}

// withTurnBudget opens a budget for a root turn. A delegated turn already
// carries its parent's and must not outlive that limit with one of its own.
func withTurnBudget(ctx context.Context, limit int) (context.Context, *tokenBudget) {
	if budget := turnBudget(ctx); budget != nil || limit <= 0 {
		return ctx, budget
	}
	budget := &tokenBudget{limit: limit}
	return context.WithValue(ctx, tokenBudgetKey{}, budget), budget
}

func (budget *tokenBudget) snapshot() TokenBudgetEvent {
	budget.mu.Lock()
	defer budget.mu.Unlock()
	return TokenBudgetEvent{Limit: budget.limit, Used: budget.used}
}

func (budget *tokenBudget) exhausted() bool {
	if budget == nil {
		return false
	}
	state := budget.snapshot()
	return state.Used >= state.Limit
}

func (budget *tokenBudget) require() error {
	if !budget.exhausted() {
		return nil
	}
	state := budget.snapshot()
	return fmt.Errorf("%w (%d of %d)", ErrTokenBudgetExhausted, state.Used, state.Limit)
}

// charge bills one response: uncached input, cache writes and output. Reading
// the cached prefix again is free. A provider that reports no usage is billed
// an estimate, because a limit it could never reach would be no limit.
func (budget *tokenBudget) charge(request protocol.ModelRequest, reply protocol.ModelReply) {
	if budget == nil {
		return
	}
	cost, reported := billableTokens(reply.Usage)
	if !reported {
		cost = estimatedCost(request, reply)
	}
	budget.mu.Lock()
	defer budget.mu.Unlock()
	budget.used += cost
}

func billableTokens(usage protocol.TokenUsage) (total int, reported bool) {
	counts := []*protocol.UsageCount{&usage.InputTokens, usage.CacheCreationInputTokens, &usage.OutputTokens}
	for _, count := range counts {
		if count == nil {
			continue
		}
		if value, ok := count.Integer(); ok && value >= 0 {
			total += value
			reported = true
		}
	}
	return total, reported
}

func estimatedCost(request protocol.ModelRequest, reply protocol.ModelReply) int {
	cost := 0
	if wire, err := request.Wire(); err == nil {
		if text, err := protocol.ObservedWireMessagesPythonJSON(wire.Messages, true, false); err == nil {
			cost = len(text) / 4
		}
	}
	if text, err := protocol.PythonJSON(reply.Content, true, false); err == nil {
		cost += len(text) / 4
	}
	return cost
}

// reminder returns the one warning a turn gets, when it is due.
func (budget *tokenBudget) reminder() (string, bool) {
	if budget == nil {
		return "", false
	}
	state := budget.snapshot()
	if state.Used >= state.Limit || state.Used*100 < state.Limit*budgetReminderPercent {
		return "", false
	}
	return fmt.Sprintf("<reminder>This turn has used %d of its %d tokens, shared with everything it delegates. Finish or hand over what you have; no new work starts once it is spent.</reminder>", state.Used, state.Limit), true
}

// stopForBudget reports the stop and returns its headline.
func (s *Session) stopForBudget(budget *tokenBudget) string {
	state := budget.snapshot()
	s.events.append(SessionEvent{kind: EventTokenBudgetExhausted, tokenBudget: state})
	return fmt.Sprintf("[stopped: turn token budget exhausted (%d of %d)]", state.Used, state.Limit)
}
