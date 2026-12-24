package agent

import (
	"fmt"
	"regexp"
	"slices"
	"strconv"
	"strings"

	"github.com/luoyjx/mini-loop/go/internal/jsonvalue"
	"github.com/luoyjx/mini-loop/go/internal/pytext"
	"github.com/luoyjx/mini-loop/go/protocol"
)

// What the user said survives a compaction as the original messages. The rules
// and the measurements behind these constants are in python/mini_loop/compaction.py.
const (
	RetainedUserTokens        = 20_000
	retainedThresholdDivisor  = 5
	minRetainedFragment       = 200
	retainedMessageOverhead   = len(`{"role": "user", "content": ""}`)
	clipNoteRoom              = 80
	snipLowWaterPercent       = 60
	reactiveRetainDivisor     = 10
	unlimitedRetainedMessages = -1

	summaryInputChars = 80_000
	summaryTextCap    = 2_000
	summaryMaxTokens  = 2_000

	// handoffPrefix opens the summary that stands in for everything before it.
	handoffPrefix = "[Context compressed."
	// scheduledPromptPrefix opens a cron job's prompt: someone wrote it, but the
	// harness repeats it.
	scheduledPromptPrefix = "[Scheduled cron "
	// teamRequestPrefix opens messages from teammates that woke an idle one. They
	// are the request being served, and nothing else states it. The idle loop
	// writes compact JSON (teams.RenderRawMessages); messages that arrive during a
	// turn are injected indented, and those are reports, which may hold the long
	// result of somebody else's work.
	teamRequestPrefix = "<team_inbox>\n[{"
)

// clipNote is the line clipMiddle leaves, so that a second cut adds up the first.
var clipNote = regexp.MustCompile(`\n\[\.\.\. ([0-9]{1,3}(?:,[0-9]{3}){0,4}) characters omitted by compaction \.\.\.\]\n`)

var summaryPayloadCaps = [...]int{4_000, 1_000, 200}

// Everything else in the user role is somebody's words. Steering
// (<user_interjection>) is absent because it is the user speaking.
var harnessMessagePrefixes = [...]string{
	"<runtime-state>", "<posture_update>", "<task_notification ", "<team_inbox>",
	"<workflow-results ", "<stuck ", "[Goal round ", "[snipped ",
	"[Reactive compact:", handoffPrefix,
}

// retention says what may leave a dropped range alive.
type retention struct {
	budgetTokens int
	maxCount     int
	// keepHandoff also carries the newest compaction summary, outside the
	// budget. A caller that writes no summary of its own needs it: it is all
	// that is left of the work before it.
	keepHandoff bool
	// secrets masks a message before it is cut. Masking matches whole values,
	// and a cut can halve one.
	secrets TextMasker
}

// retainedMessage remembers its source index so that a request projection can
// carry its cache breakpoint along. A rewritten message is new text without one.
type retainedMessage struct {
	message   protocol.Message
	source    int
	rewritten bool
}

func retainedMessages(kept []retainedMessage) []protocol.Message {
	result := make([]protocol.Message, len(kept))
	for i, item := range kept {
		result[i] = item.message
	}
	return result
}

// userRoleText is the text of a user-role message that holds nothing but text.
func userRoleText(message protocol.Message) (string, bool) {
	if message.Role != protocol.RoleUser {
		return "", false
	}
	if text, plain := message.Content.Plain(); plain {
		return text, true
	}
	blocks, _ := message.Content.Blocks()
	parts := make([]string, len(blocks))
	for i, block := range blocks {
		value, ok := block.Text()
		if !ok {
			return "", false
		}
		parts[i] = value.Text
	}
	return strings.Join(parts, "\n"), len(parts) > 0
}

// userAuthoredText is what a person wrote in this message. Recalled memory is
// put in front of the prompt it was recalled for: it is not part of what was
// said, and it hides the prefix of whatever it precedes.
func userAuthoredText(message protocol.Message) (string, bool) {
	text, ok := userRoleText(message)
	if !ok {
		return "", false
	}
	text = memoryContextPrefix.ReplaceAllString(text, "")
	if pytext.Strip(text) == "" {
		return "", false
	}
	for _, prefix := range harnessMessagePrefixes {
		if strings.HasPrefix(text, prefix) {
			return "", false
		}
	}
	return text, true
}

// clipMiddle keeps count Python characters, half from each end, and says so.
func clipMiddle(text string, count int) string {
	total := jsonvalue.RuneCount(text)
	head := count / 2
	tail := count - head
	before := jsonvalue.TextPrefix(text, head)
	upToTail := jsonvalue.TextPrefix(text, total-tail)
	omitted := total - count
	for _, note := range clipNote.FindAllStringSubmatch(upToTail[len(before):], -1) {
		if earlier, err := strconv.Atoi(strings.ReplaceAll(note[1], ",", "")); err == nil {
			omitted += earlier - len(note[0])
		}
	}
	return fmt.Sprintf("%s\n[... %s characters omitted by compaction ...]\n%s",
		before, commaCount(omitted), text[len(upToTail):])
}

func retainedCost(text string) (int, error) {
	encoded, err := jsonvalue.AppendLegacyDefault(jsonvalue.TextValue(text))
	return retainedMessageOverhead + len(encoded), err
}

// clipToCost cuts text until it costs at most allowance. It measures after each
// cut: the cost of a character varies twelvefold with its script, and the ends
// that stay need not be typical. Text that already fits is returned whole:
// masking may have shortened it.
func clipToCost(text string, allowance int) (string, int, bool) {
	cost, err := retainedCost(text)
	if err != nil {
		return "", 0, false
	}
	if cost <= allowance {
		return text, cost, true
	}
	count := floorDiv((allowance-clipNoteRoom)*jsonvalue.RuneCount(text), cost)
	for count >= minRetainedFragment {
		clipped := clipMiddle(text, count)
		if cost, err = retainedCost(clipped); err != nil {
			return "", 0, false
		}
		if cost <= allowance {
			return clipped, cost, true
		}
		count = min(count-1, count*allowance/cost)
	}
	return "", 0, false
}

func floorDiv(a, b int) int {
	if a < 0 {
		return -((-a + b - 1) / b)
	}
	return a / b
}

func retainedBudget(threshold int) int {
	return min(RetainedUserTokens, threshold/retainedThresholdDivisor)
}

// retainUserMessages picks the user messages that survive verbatim: the first
// one from a reserved share of the budget, then newest first.
func retainUserMessages(messages []protocol.Message, keep retention) (kept []retainedMessage, omitted int) {
	type candidate struct {
		index int
		text  string
	}
	var found []candidate
	handoff, scheduled, inbox := -1, -1, candidate{index: -1}
	for i, message := range messages {
		raw, _ := userRoleText(message)
		if strings.HasPrefix(raw, handoffPrefix) {
			handoff = i
		} else if text, ok := userAuthoredText(message); ok {
			found = append(found, candidate{i, text})
			if strings.HasPrefix(text, scheduledPromptPrefix) {
				scheduled = i
			}
		} else if text := memoryContextPrefix.ReplaceAllString(raw, ""); strings.HasPrefix(text, teamRequestPrefix) {
			inbox = candidate{i, text}
		}
	}
	if inbox.index >= 0 {
		at, _ := slices.BinarySearchFunc(found, inbox.index, func(item candidate, index int) int { return item.index - index })
		found = slices.Insert(found, at, inbox)
	}
	// Only the newest firing can be the request being served. A frequent job
	// would otherwise fill the budget with copies of one prompt.
	found = slices.DeleteFunc(found, func(item candidate) bool {
		return item.index != scheduled && strings.HasPrefix(item.text, scheduledPromptPrefix)
	})
	if keep.keepHandoff && handoff >= 0 {
		defer func() {
			at, _ := slices.BinarySearchFunc(kept, handoff, func(item retainedMessage, index int) int { return item.source - index })
			kept = slices.Insert(kept, at, retainedMessage{message: messages[handoff], source: handoff})
		}()
	}
	limit := keep.maxCount
	if limit == unlimitedRetainedMessages {
		limit = len(found)
	}
	if len(found) == 0 || keep.budgetTokens <= 0 || limit <= 0 {
		return nil, len(found)
	}
	take := func(item candidate, allowance int) (retainedMessage, int) {
		text := item.text
		cost, err := retainedCost(text)
		if err != nil {
			return retainedMessage{}, 0
		}
		if cost > allowance {
			var fits bool
			if text, cost, fits = clipToCost(maskedText(keep.secrets, text), allowance); !fits {
				return retainedMessage{}, 0
			}
		}
		if raw, _ := userRoleText(messages[item.index]); raw == text {
			return retainedMessage{message: messages[item.index], source: item.index}, cost
		}
		message := protocol.Message{Role: protocol.RoleUser, Content: protocol.PlainContent(text)}
		return retainedMessage{message: message, source: item.index, rewritten: true}, cost
	}
	remaining := keep.budgetTokens * 4
	share := remaining
	if len(found) > 1 {
		share = max(remaining/4, min(remaining, minRetainedFragment))
	}
	first, used := take(found[0], share)
	remaining -= used
	if used > 0 {
		kept = append(kept, first)
	}
	for i := len(found) - 1; i > 0 && len(kept) < limit; i-- {
		item, cost := take(found[i], remaining)
		if cost == 0 {
			break
		}
		remaining -= cost
		kept = append(kept, item)
	}
	slices.SortFunc(kept, func(a, b retainedMessage) int { return a.source - b.source })
	return kept, len(found) - len(kept)
}

// clipStrings masks a string before cutting it, because a cut can halve a secret.
func clipStrings(value jsonvalue.Value, limit int, secrets TextMasker) jsonvalue.Value {
	switch value.Kind() {
	case jsonvalue.Text:
		if text, _ := value.Text(); jsonvalue.RuneCount(text) > limit {
			if text = maskedText(secrets, text); jsonvalue.RuneCount(text) > limit {
				text = clipMiddle(text, limit)
			}
			return jsonvalue.TextValue(text)
		}
	case jsonvalue.Array:
		items, _ := value.Array()
		for i := range items {
			items[i] = clipStrings(items[i], limit, secrets)
		}
		return jsonvalue.ArrayValue(items)
	case jsonvalue.Object:
		fields := make([]jsonvalue.Field, 0, len(value.Keys()))
		for _, name := range value.Keys() {
			item, _ := value.Lookup(name)
			fields = append(fields, jsonvalue.Field{Name: name, Value: clipStrings(item, limit, secrets)})
		}
		return jsonvalue.ObjectValue(fields)
	}
	return value
}

// clipPayloads clips a message's non-text blocks; what anyone said stays whole.
func clipPayloads(message jsonvalue.Value, limit int, secrets TextMasker) jsonvalue.Value {
	content, _ := message.Lookup("content")
	blocks, ok := content.Array()
	if !ok {
		return message
	}
	for i, block := range blocks {
		kind, _ := block.Lookup("type")
		if name, _ := kind.Text(); name != string(protocol.BlockText) {
			blocks[i] = clipStrings(block, limit, secrets)
		}
	}
	fields := make([]jsonvalue.Field, 0, len(message.Keys()))
	for _, name := range message.Keys() {
		value, _ := message.Lookup(name)
		if name == "content" {
			value = jsonvalue.ArrayValue(blocks)
		}
		fields = append(fields, jsonvalue.Field{Name: name, Value: value})
	}
	return jsonvalue.ObjectValue(fields)
}

// summaryInput serializes the history for the summarizer, oldest message
// included: payloads give way first, then whole messages from the middle. The
// newest earlier summary keeps its place whatever its neighbours lose: it is the
// only record of the work before it, and the summary being written replaces it.
func summaryInput(messages []protocol.Message, limit int, secrets TextMasker) (string, error) {
	text, err := protocol.PythonJSON(messages, true, false)
	if err != nil || len(text) <= limit {
		return text, err
	}
	decoded, err := jsonvalue.Decode(text)
	if err != nil {
		return "", err
	}
	plain, _ := decoded.Array()
	for _, payload := range summaryPayloadCaps {
		clipped := make([]jsonvalue.Value, len(plain))
		for i, message := range plain {
			clipped[i] = clipPayloads(message, payload, secrets)
		}
		encoded, err := jsonvalue.AppendLegacyDefault(jsonvalue.ArrayValue(clipped))
		if err != nil {
			return "", err
		}
		if len(encoded) <= limit {
			return string(encoded), nil
		}
	}
	rows := make([]string, len(plain))
	for i, message := range plain {
		message = clipStrings(clipPayloads(message, summaryPayloadCaps[len(summaryPayloadCaps)-1], secrets), summaryTextCap, secrets)
		encoded, err := jsonvalue.AppendLegacyDefault(message)
		if err != nil {
			return "", err
		}
		rows[i] = string(encoded)
	}
	handoff := -1
	for i, message := range messages {
		if raw, _ := userRoleText(message); strings.HasPrefix(raw, handoffPrefix) {
			handoff = i
		}
	}
	if handoff >= 0 {
		text, _ := userRoleText(messages[handoff])
		cost, err := retainedCost(text)
		if err != nil {
			return "", err
		}
		fits := cost <= limit/4
		if !fits {
			text, _, fits = clipToCost(maskedText(secrets, text), limit/4)
		}
		if fits {
			encoded, err := jsonvalue.AppendLegacyDefault(jsonvalue.ObjectValue([]jsonvalue.Field{
				{Name: "role", Value: jsonvalue.TextValue(string(protocol.RoleUser))},
				{Name: "content", Value: jsonvalue.TextValue(text)},
			}))
			if err != nil {
				return "", err
			}
			rows[handoff] = string(encoded)
		}
	}
	costs := make([]int, len(rows))
	for i, row := range rows {
		costs[i] = len(row) + 2
	}
	// 100 covers the marker row and the brackets.
	room := limit - 100
	if handoff >= 0 {
		room -= costs[handoff] // paid for now, so free wherever the cut falls
		costs[handoff] = 0
	}
	// A quarter for the oldest end: the task and its rules are stated there.
	head, used := 0, 0
	for head < len(rows) && used+costs[head] <= limit/4 {
		used += costs[head]
		head++
	}
	tail := len(rows)
	for tail > head && used+costs[tail-1] <= room {
		tail--
		used += costs[tail]
	}
	if tail > head {
		var inside []string
		if head <= handoff && handoff < tail {
			inside = rows[handoff : handoff+1]
		}
		marker := fmt.Sprintf("\"[%d messages omitted from this summary input]\"", tail-head-len(inside))
		rows = slices.Concat(rows[:head], []string{marker}, inside, rows[tail:])
	}
	return "[" + strings.Join(rows, ", ") + "]", nil
}
