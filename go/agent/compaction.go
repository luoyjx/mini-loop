package agent

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/luoyjx/mini-loop/go/internal/jsonvalue"
	"github.com/luoyjx/mini-loop/go/internal/pytext"
	"github.com/luoyjx/mini-loop/go/protocol"
	"github.com/luoyjx/mini-loop/go/workspace"
)

const CompactionPrompt = "You are performing a context checkpoint compaction. Write a handoff summary for another instance of this agent that will resume the task. Include: current progress and key decisions made; important context, constraints, or user preferences; what remains to be done, as clear next steps; any critical data, examples, or references needed to continue. Be concise, structured, and focused on letting the next instance continue seamlessly."
const SummaryPrefix = "A previous instance of this agent worked on this task and left the handoff summary below. Build on what is already done; do not repeat completed work."

type CompactionKind string

const (
	CompactBudget CompactionKind = "budget"
	CompactSnip   CompactionKind = "snip"
	CompactMicro  CompactionKind = "micro"
	CompactAuto   CompactionKind = "auto"
	CompactFailed CompactionKind = "failed"
)

type SummaryReceipt struct {
	Transcript             string
	ReplacedMessages       int
	ReplacedTokensEstimate int
	InputTokens            protocol.UsageCount
	OutputTokens           protocol.UsageCount
	Model                  string
	// User messages carried across verbatim, and those that did not fit.
	RetainedUserMessages, OmittedUserMessages int
}
type CompactionEvent struct {
	kind    CompactionKind
	count   int
	summary SummaryReceipt
	failure string
}

func (event CompactionEvent) Kind() CompactionKind { return event.kind }
func (event CompactionEvent) Count() (int, bool) {
	switch event.kind {
	case CompactBudget, CompactSnip, CompactMicro:
		return event.count, true
	}
	return 0, false
}
func (event CompactionEvent) Summary() (SummaryReceipt, bool) {
	return event.summary, event.kind == CompactAuto
}
func (event CompactionEvent) Failure() (string, bool) {
	return event.failure, event.kind == CompactFailed
}

// The context contains a detached transcript, a bound workspace and an explicit
// model dependency. A custom strategy returns a typed replacement; Session
// validates pairing before accepting it. Summaries never observe the live meter.
type CompactionContext struct {
	Messages    []protocol.Message
	Files       *workspace.Files
	Provider    Provider
	Model       string
	Meter       TokenMeter
	Envelope    string
	Secrets     TextMasker
	CachePolicy CachePolicy
}
type CompactionResult struct {
	Messages []protocol.Message
	Events   []CompactionEvent
}
type Compactor interface {
	MaybeCompact(context.Context, CompactionContext) (CompactionResult, error)
	Compact(context.Context, CompactionContext) (CompactionResult, error)
}

func hasBlock(message protocol.Message, kind protocol.BlockKind) bool {
	blocks, _ := message.Content.Blocks()
	for _, block := range blocks {
		if block.Kind() == kind {
			return true
		}
	}
	return false
}

// SnipCompact removes the conversation middle down to a low-water mark, keeping
// tool pairs whole and carrying the user's own messages and the last compaction
// summary out of the removed range.
func SnipCompact(messages []protocol.Message, maxMessages int) ([]protocol.Message, int) {
	return snipCompact(messages, maxMessages, RetainedUserTokens, nil)
}

func snipCompact(messages []protocol.Message, maxMessages, retainTokens int, secrets TextMasker) ([]protocol.Message, int) {
	if len(messages) <= maxMessages || maxMessages < 4 {
		return append([]protocol.Message(nil), messages...), 0
	}
	target := max(4, maxMessages*snipLowWaterPercent/100)
	headEnd := min(3, len(messages))
	if hasBlock(messages[headEnd-1], protocol.BlockToolUse) {
		for headEnd < len(messages) && hasBlock(messages[headEnd], protocol.BlockToolResult) {
			headEnd++
		}
	}
	tailBudget := max(1, target-headEnd-1)
	tailStart := max(headEnd, len(messages)-tailBudget)
	if tailStart > 0 && hasBlock(messages[tailStart], protocol.BlockToolResult) && hasBlock(messages[tailStart-1], protocol.BlockToolUse) {
		tailStart--
	}
	// Half the room the cut opens: filling all of it would put the transcript
	// straight back at the limit.
	kept, _ := retainUserMessages(messages[headEnd:tailStart], retention{
		budgetTokens: retainTokens, maxCount: max(1, (maxMessages-target)/2), keepHandoff: true, secrets: secrets,
	})
	removed := tailStart - headEnd - len(kept)
	if removed <= 1 {
		return append([]protocol.Message(nil), messages...), 0
	}
	result := append([]protocol.Message(nil), messages[:headEnd]...)
	result = append(result, protocol.Message{Role: protocol.RoleUser, Content: protocol.PlainContent(fmt.Sprintf("[snipped %d messages from conversation middle]", removed))})
	result = append(result, retainedMessages(kept)...)
	return append(result, messages[tailStart:]...), removed
}

func commaCount(count int) string {
	text := fmt.Sprint(count)
	for i := len(text) - 3; i > 0; i -= 3 {
		text = text[:i] + "," + text[i:]
	}
	return text
}

func MicroCompact(messages []protocol.Message) ([]protocol.Message, int) {
	result := append([]protocol.Message(nil), messages...)
	lastAssistant := -1
	names := make(map[string]protocol.ToolName)
	for i, message := range messages {
		if message.Role != protocol.RoleAssistant {
			continue
		}
		lastAssistant = i
		blocks, _ := message.Content.Blocks()
		for _, block := range blocks {
			if use, ok := block.ToolUse(); ok {
				names[use.ID] = use.Name
			}
		}
	}
	type position struct{ message, block int }
	var consumed []position
	for i, message := range messages {
		if i >= lastAssistant || message.Role != protocol.RoleUser {
			continue
		}
		blocks, _ := message.Content.Blocks()
		for j, block := range blocks {
			if block.Kind() == protocol.BlockToolResult {
				consumed = append(consumed, position{i, j})
			}
		}
	}
	cleared := 0
	for _, pos := range consumed[:max(0, len(consumed)-3)] {
		blocks, _ := result[pos.message].Content.Blocks()
		value, _ := blocks[pos.block].ToolResult()
		weight := utf8.RuneCountInString(value.Content)
		if weight <= 100 {
			continue
		}
		label := ""
		if name := names[value.ToolUseID]; name != "" {
			label = string(name) + ", "
		}
		blocks[pos.block] = protocol.NewToolResult(value.ToolUseID, "[cleared: "+label+commaCount(weight)+" chars]", value.IsError)
		result[pos.message].Content = protocol.BlockContent(blocks...)
		cleared++
	}
	return result, cleared
}

type InMemoryCompactor struct{ TokenThreshold, MaxMessages int }

func (compactor InMemoryCompactor) Compact(ctx context.Context, value CompactionContext) (CompactionResult, error) {
	if err := ctx.Err(); err != nil {
		return CompactionResult{Messages: value.Messages}, err
	}
	messages, _ := snipCompact(value.Messages, compactor.MaxMessages, retainedBudget(compactor.TokenThreshold), value.Secrets)
	messages, _ = MicroCompact(messages)
	return CompactionResult{Messages: messages}, nil
}
func (compactor InMemoryCompactor) MaybeCompact(ctx context.Context, value CompactionContext) (CompactionResult, error) {
	if value.Meter.UsedFor(value.Messages, value.Envelope) < compactor.TokenThreshold {
		return CompactionResult{Messages: value.Messages}, ctx.Err()
	}
	return compactor.Compact(ctx, value)
}

type DefaultCompactor struct {
	TokenThreshold int
	MaxMessages    int
	ResultBudget   int
	PreviewChars   int
	now            func() int64
}

func NewDefaultCompactor() *DefaultCompactor {
	return &DefaultCompactor{TokenThreshold: DefaultTokenThreshold, MaxMessages: 50, ResultBudget: 200_000, PreviewChars: 2_000}
}
func (compactor DefaultCompactor) timestamp() int64 {
	if compactor.now != nil {
		return compactor.now()
	}
	return time.Now().UnixMilli()
}
func (compactor DefaultCompactor) validate(value CompactionContext) error {
	if value.Files == nil || value.Provider == nil || value.Model == "" || compactor.TokenThreshold < 1 || compactor.MaxMessages < 1 || compactor.ResultBudget < 0 || compactor.PreviewChars < 0 {
		return errors.New("invalid compaction dependencies or budgets")
	}
	return protocol.ValidateTranscript(value.Messages)
}

func safeResultID(value string) string {
	if value == "" {
		return "tool-result"
	}
	value = jsonvalue.TextPrefix(value, 100)
	var result strings.Builder
	for len(value) > 0 {
		character := jsonvalue.TextPrefix(value, 1)
		if len(character) == 1 {
			c := character[0]
			if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-' {
				result.WriteByte(c)
				value = value[1:]
				continue
			}
		}
		result.WriteByte('_')
		value = value[len(character):]
	}
	return result.String()
}

func (compactor DefaultCompactor) budget(ctx context.Context, value CompactionContext) (CompactionResult, error) {
	budget, err := ToolResultBudget(ctx, ToolResultBudgetContext{Messages: value.Messages, Files: value.Files, Secrets: value.Secrets, Now: compactor.timestamp}, ToolResultBudgetOptions{MaxBytes: compactor.ResultBudget, PreviewChars: compactor.PreviewChars})
	result := CompactionResult{Messages: budget.Messages}
	if err == nil && budget.Persisted > 0 {
		result.Events = []CompactionEvent{{kind: CompactBudget, count: budget.Persisted}}
	}
	return result, err
}

func (compactor DefaultCompactor) MaybeCompact(ctx context.Context, value CompactionContext) (CompactionResult, error) {
	result := CompactionResult{Messages: value.Messages}
	if err := ctx.Err(); err != nil {
		return result, err
	}
	if err := compactor.validate(value); err != nil {
		return result, err
	}
	result, err := compactor.budget(ctx, value)
	if err != nil {
		return result, err
	}
	// Below half the threshold the transcript stays byte-stable so the provider
	// cache keeps paying. A message count alone is not pressure.
	var count int
	if value.Meter.UsedFor(result.Messages, value.Envelope) > compactor.TokenThreshold/2 {
		result.Messages, count = snipCompact(result.Messages, compactor.MaxMessages, retainedBudget(compactor.TokenThreshold), value.Secrets)
		if count > 0 {
			result.Events = append(result.Events, CompactionEvent{kind: CompactSnip, count: count})
		}
	}
	if value.Meter.UsedFor(result.Messages, value.Envelope) > compactor.TokenThreshold/2 {
		result.Messages, count = MicroCompact(result.Messages)
		if count > 0 {
			result.Events = append(result.Events, CompactionEvent{kind: CompactMicro, count: count})
		}
	}
	// Over the threshold, and with something to gain: a summary cannot shrink
	// the system prompt and the tool schemas.
	if used := value.Meter.UsedFor(result.Messages, value.Envelope); used > compactor.TokenThreshold && value.Meter.Grown(used) > compactor.TokenThreshold/2 {
		value.Messages = result.Messages
		compressed, err := compactor.Compact(ctx, value)
		if err != nil {
			if ctx.Err() != nil {
				return result, ctx.Err()
			}
			if errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded) {
				return result, err
			}
			failure := fmt.Sprintf("%T: %s", err, err)
			runes := []rune(failure)
			result.Events = append(result.Events, CompactionEvent{kind: CompactFailed, failure: string(runes[:min(500, len(runes))])})
		} else {
			result.Messages = compressed.Messages
			result.Events = append(result.Events, compressed.Events...)
		}
	}
	return result, nil
}

func (compactor DefaultCompactor) Compact(ctx context.Context, value CompactionContext) (CompactionResult, error) {
	result := CompactionResult{Messages: value.Messages}
	if err := ctx.Err(); err != nil {
		return result, err
	}
	if err := compactor.validate(value); err != nil {
		return result, err
	}
	var archive strings.Builder
	for _, message := range value.Messages {
		var mask func(string) string
		if value.Secrets != nil {
			mask = value.Secrets.MaskText
		}
		line, err := protocol.MaskedPythonJSON(message, mask, true, false)
		if err != nil {
			return result, err
		}
		archive.WriteString(line)
		archive.WriteByte('\n')
	}
	path := filepath.Join(".transcripts", fmt.Sprintf("transcript_%d.jsonl", compactor.timestamp()))
	resolved, err := value.Files.Resolve(path)
	if err != nil {
		return result, err
	}
	if _, err := value.Files.Write(ctx, protocol.WriteFileInput{Path: path, Content: archive.String()}); err != nil {
		return result, err
	}
	conversation, err := summaryInput(value.Messages, summaryInputChars, value.Secrets)
	if err != nil {
		return result, err
	}
	maxTokens := summaryMaxTokens
	if turnBudget(ctx) != nil {
		// A cut-off summary is refused below. With no budget left for a second
		// request, every later turn would repeat the first, so it gets the
		// ordinary limit from the start.
		maxTokens = DefaultMaxTokens
	}
	request := protocol.ModelRequest{Model: value.Model, MaxTokens: maxTokens, Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.PlainContent(CompactionPrompt + "\n" + conversation)}}, Purpose: protocol.PurposeCompaction}
	if value.CachePolicy != nil {
		request, err = value.CachePolicy.Annotate(request)
		if err != nil {
			return result, err
		}
	}
	reply, err := value.Provider.Complete(ctx, request)
	if err != nil {
		return result, err
	}
	if err := ctx.Err(); err != nil {
		return result, err
	}
	if err := reply.Validate(); err != nil {
		return result, err
	}
	if reply.StopReason == protocol.StopMaxTokens && turnBudget(ctx).exhausted() {
		// Recovery hands back a cut-off reply when the turn cannot pay for the
		// rest. As an answer that is better than nothing; as the only record of
		// the work it would replace, it is worse than waiting.
		return result, fmt.Errorf("%w before the compaction summary was complete; the transcript is unchanged", ErrTokenBudgetExhausted)
	}
	var summary strings.Builder
	for _, block := range reply.Content {
		if text, ok := block.Text(); ok {
			summary.WriteString(text.Text)
		}
	}
	if pytext.Strip(summary.String()) == "" {
		return result, errors.New("compaction summary came back empty; refusing to replace the transcript with nothing")
	}
	kept, omitted := retainUserMessages(value.Messages, retention{
		budgetTokens: retainedBudget(compactor.TokenThreshold), maxCount: unlimitedRetainedMessages, secrets: value.Secrets,
	})
	note := ""
	if len(kept)+omitted > 0 {
		note = fmt.Sprintf("[User messages kept verbatim above: %d; omitted: %d]\n", len(kept), omitted)
	}
	// The summary stays last so the model resumes from the handoff instead of
	// answering the oldest question again.
	result.Messages = append(retainedMessages(kept), protocol.Message{Role: protocol.RoleUser, Content: protocol.PlainContent(fmt.Sprintf("%s Full transcript: %s]\n%s%s\n%s", handoffPrefix, resolved, note, SummaryPrefix, maskedText(value.Secrets, summary.String())))})
	result.Events = []CompactionEvent{{kind: CompactAuto, summary: SummaryReceipt{Transcript: resolved, ReplacedMessages: len(value.Messages), ReplacedTokensEstimate: EstimateTokens(value.Messages), InputTokens: reply.Usage.InputTokens, OutputTokens: reply.Usage.OutputTokens, Model: reply.Model, RetainedUserMessages: len(kept), OmittedUserMessages: omitted}}}
	return result, nil
}
