"""Pluggable context-compaction strategy (s08).

The agent calls `compactor.maybe_compact(agent)` at the top of every loop pass
and `compactor.compact(agent)` for an explicit `compress`. Swap in your own
`Compactor` to change *what* gets dropped or *how* history is summarized
(e.g. keep a rolling summary, store transcripts in S3, never auto-compact).
"""

from __future__ import annotations

import json
import re
import time
from collections.abc import Callable
from pathlib import Path
from typing import Protocol, runtime_checkable

from .durable import atomic_write_text
from .blocks import block_field, block_text
from .memory import strip_memory_context
from .recovery import DEFAULT_MAX_TOKENS
from .token_budget import TokenBudgetExhausted


def estimate_tokens(messages: list) -> int:
    return len(json.dumps(messages, default=str)) // 4


def _block_type(block) -> str:
    return block_field(block, "type", "")


def _message_has_tool_use(message: dict) -> bool:
    content = message.get("content")
    return isinstance(content, list) and any(_block_type(block) == "tool_use" for block in content)


def _is_tool_result_message(message: dict) -> bool:
    content = message.get("content")
    return isinstance(content, list) and any(_block_type(block) == "tool_result" for block in content)


#: Token budget (in `estimate_tokens` units) for user messages carried verbatim
#: across a compaction. Codex keeps the same 20k beside its local summary
#: (codex-rs/core/src/compact.rs, COMPACT_USER_MESSAGE_MAX_TOKENS).
RETAINED_USER_TOKENS = 20_000
#: ...and never more than this fraction of the compaction threshold, or a small
#: threshold would be exceeded by the retained text alone and the summary would
#: run again on the very next round.
RETAINED_THRESHOLD_DIVISOR = 5
#: Below this many characters a clipped user message says nothing; it is
#: counted as omitted instead of kept as a fragment.
MIN_RETAINED_FRAGMENT = 200
#: What a kept message costs beyond its text: the serialized role/content
#: envelope. Without it a run of one-word messages looks free, and an overflow
#: shrink "keeps" its way back to the size that overflowed.
MESSAGE_OVERHEAD = len(json.dumps({"role": "user", "content": ""}))
#: Room for the "characters omitted" line inside a clipped message's allowance.
CLIP_NOTE_ROOM = 80
#: How far a triggered snip cuts, as a percentage of `max_messages`. Cutting
#: back to exactly the limit made the next round cross it again, so past fifty
#: messages every round rewrote the head and lost the prompt cache with it.
SNIP_LOW_WATER_PERCENT = 60

#: Opens the summary that stands in for everything before it.
HANDOFF_PREFIX = "[Context compressed."
#: A cron job's prompt. Someone wrote it, but the harness repeats it.
SCHEDULED_PROMPT_PREFIX = "[Scheduled cron "
#: Messages from teammates that woke an idle one. They are the request being
#: served, and no other message states it. The idle loop writes compact JSON;
#: messages that arrive during a turn are injected indented, and those are
#: reports, which may hold the long result of somebody else's work.
TEAM_REQUEST_PREFIX = "<team_inbox>\n[{"
#: The line `_clip_middle` leaves, so that a second cut can add up the first.
_CLIP_NOTE = re.compile(
    r"\n\[\.\.\. ([0-9]{1,3}(?:,[0-9]{3}){0,4}) characters omitted by compaction \.\.\.\]\n"
)

#: What the harness writes with role "user". Everything else in that role is
#: somebody's words. An unknown injector's message is therefore *kept* (inside
#: the budget), which is the harmless direction to be wrong in; and retention
#: grants nothing -- the message stays the same role it already had.
#: `<user_interjection>` is absent on purpose: steering is the user speaking.
HARNESS_MESSAGE_PREFIXES = (
    "<runtime-state>",
    "<posture_update>",
    "<task_notification ",
    "<team_inbox>",
    "<workflow-results ",
    "<stuck ",
    "[Goal round ",
    "[snipped ",
    "[Reactive compact:",
    HANDOFF_PREFIX,
)


def _user_role_text(message) -> str | None:
    """The text of a user-role message that holds nothing but text."""

    if not isinstance(message, dict) or message.get("role") != "user":
        return None
    content = message.get("content")
    if isinstance(content, list):
        if not content or any(_block_type(block) != "text" for block in content):
            return None
        content = "\n".join(str(block_field(block, "text", "")) for block in content)
    return content if isinstance(content, str) else None


def user_authored_text(message) -> str | None:
    """What a person wrote in this message, or None when nobody did.

    Recalled memory is put in front of the prompt it was recalled for. It is not
    part of what was said, and it hides the prefix of whatever it precedes.
    """

    text = _user_role_text(message)
    if text is None:
        return None
    text = strip_memory_context(text)
    if not text.strip() or text.startswith(HARNESS_MESSAGE_PREFIXES):
        return None
    return text


def _clip_middle(text: str, keep: int) -> str:
    """Keep `keep` characters of `text`, half from each end, and say so."""

    head = keep // 2
    tail = len(text) - (keep - head)
    omitted = tail - head
    for note in _CLIP_NOTE.finditer(text[head:tail]):
        omitted += int("".join(note[1].split(","))) - len(note[0])
    return (
        f"{text[:head]}\n[... {omitted:,} characters omitted by compaction ...]\n"
        f"{text[tail:]}"
    )


def _message_cost(text: str) -> int:
    return MESSAGE_OVERHEAD + len(json.dumps(text))


def _clip_to_cost(text: str, allowance: int) -> str | None:
    """`text` cut until it costs at most `allowance`, or None if too little is left.

    Measured after each cut, not computed once: the cost of a character varies
    twelvefold with its script, and the ends that stay need not be typical.
    Text that already fits is returned whole: masking may have shortened it.
    """

    cost = _message_cost(text)
    if cost <= allowance:
        return text
    keep = (allowance - CLIP_NOTE_ROOM) * len(text) // cost
    while keep >= MIN_RETAINED_FRAGMENT:
        clipped = _clip_middle(text, keep)
        cost = _message_cost(clipped)
        if cost <= allowance:
            return clipped
        keep = min(keep - 1, keep * allowance // cost)
    return None


def retained_budget(threshold: int) -> int:
    """How many tokens of user text a compaction under `threshold` may keep."""

    return min(RETAINED_USER_TOKENS, threshold // RETAINED_THRESHOLD_DIVISOR)


def retain_user_messages(
    messages: list,
    budget_tokens: int,
    *,
    max_count: int | None = None,
    keep_handoff: bool = False,
    mask: Callable[[str], str] | None = None,
) -> tuple[list, int]:
    """Pick the user messages that survive verbatim; return (kept, omitted).

    A summary is written by a model that may leave a constraint out, and the
    snip and overflow paths write no summary at all. So what the user said does
    not depend on either: it is carried across as the original messages.

    Newest first, as Codex does, with one difference. The first message -- the
    task itself, and usually its rules -- gets a quarter of the budget before
    anything else is considered. Filling strictly from the newest end drops
    precisely that message once a long session outgrows the budget.

    `keep_handoff` also carries the newest compaction summary, outside the
    budget. Callers that write no summary of their own need it: it is all that
    is left of the work before it. `mask` is applied to a message before it is
    cut, because masking matches whole values and a cut can halve one.
    """

    found = []
    scheduled = handoff = inbox = None
    for index, message in enumerate(messages):
        raw = _user_role_text(message) or ""
        if raw.startswith(HANDOFF_PREFIX):
            handoff = index
        elif (text := user_authored_text(message)) is not None:
            found.append((index, text))
            if text.startswith(SCHEDULED_PROMPT_PREFIX):
                scheduled = index
        elif (text := strip_memory_context(raw)).startswith(TEAM_REQUEST_PREFIX):
            inbox = (index, text)
    if inbox is not None:
        found = sorted([*found, inbox])
    # Only the newest firing can be the request being served. A frequent job
    # would otherwise fill the budget with copies of one prompt.
    found = [
        (index, text) for index, text in found
        if index == scheduled or not text.startswith(SCHEDULED_PROMPT_PREFIX)
    ]
    carried = {handoff: messages[handoff]} if keep_handoff and handoff is not None else {}
    limit = len(found) if max_count is None else max_count
    if not found or budget_tokens <= 0 or limit <= 0:
        return list(carried.values()), len(found)

    kept: dict[int, dict] = {}

    def take(index: int, text: str, allowance: int) -> int:
        if _message_cost(text) > allowance:
            clipped = _clip_to_cost(mask(text) if mask is not None else text, allowance)
            if clipped is None:
                return 0
            text = clipped
        whole = text == _user_role_text(messages[index])
        kept[index] = messages[index] if whole else {"role": "user", "content": text}
        return _message_cost(text)

    remaining = budget_tokens * 4
    first_index, first_text = found[0]
    # The floor keeps a one-line task ahead of the newest chatter even when a
    # quarter of a tiny budget would not cover it.
    share = max(remaining // 4, min(remaining, MIN_RETAINED_FRAGMENT))
    remaining -= take(first_index, first_text, remaining if len(found) == 1 else share)
    for index, text in reversed(found[1:]):
        if len(kept) >= limit:
            break
        used = take(index, text, remaining)
        if used == 0:
            break
        remaining -= used
    omitted = len(found) - len(kept)
    kept |= carried
    return [kept[index] for index in sorted(kept)], omitted


def snip_compact(
    messages: list,
    max_messages: int = 50,
    *,
    retain_tokens: int = RETAINED_USER_TOKENS,
    mask: Callable[[str], str] | None = None,
) -> int:
    """Remove the conversation middle without splitting tool-use/result pairs.

    Cuts to a low-water mark rather than to the limit, so one rewrite buys
    several byte-stable rounds, and carries the user's own messages and the last
    compaction summary out of the removed range instead of leaving only a count
    of what was there.
    """
    if len(messages) <= max_messages or max_messages < 4:
        return 0
    target = max(4, max_messages * SNIP_LOW_WATER_PERCENT // 100)

    head_end = min(3, len(messages))
    if head_end < len(messages) and _message_has_tool_use(messages[head_end - 1]):
        while head_end < len(messages) and _is_tool_result_message(messages[head_end]):
            head_end += 1

    tail_budget = max(1, target - head_end - 1)
    tail_start = max(head_end, len(messages) - tail_budget)
    if (tail_start > 0 and tail_start < len(messages)
            and _is_tool_result_message(messages[tail_start])
            and _message_has_tool_use(messages[tail_start - 1])):
        tail_start -= 1

    kept, _ = retain_user_messages(
        messages[head_end:tail_start],
        retain_tokens,
        # Half the room the cut opens. Filling all of it would put the
        # transcript straight back at the limit.
        max_count=max(1, (max_messages - target) // 2),
        keep_handoff=True,
        mask=mask,
    )
    removed = tail_start - head_end - len(kept)
    # One removed message is replaced by the marker: a rewrite that frees
    # nothing still costs the cached prefix.
    if removed <= 1:
        return 0
    messages[:] = [
        *messages[:head_end],
        {"role": "user", "content": f"[snipped {removed} messages from conversation middle]"},
        *kept,
        *messages[tail_start:],
    ]
    return removed


def microcompact(messages: list) -> int:
    """Blank old, consumed tool results except for the 3 most recent.

    Returns how many were cleared. A tool-result batch is consumable context
    until a later assistant response proves the model has seen it. Preserve
    every result after the last assistant message as one protected tail -- an
    injector may append more user messages before the next provider request,
    but that does not make the preceding results consumed.

    Among results that *have* a later assistant response, old tool output is
    the cheapest context to shed -- the model already acted on it.

    Cleared entries are **replaced, not mutated**. That is not a style choice:
    the session mirrors the transcript to durable storage and detects a rewrite
    by pointer comparison, so an edit that leaves the message object in place is
    invisible to it. This function used to assign into the block dict, and the
    consequence was that compaction did not survive a restart -- the store kept
    the uncompacted transcript, and a session that compacted *because* it was
    near the context limit came back exactly as large as when it overflowed.
    """
    last_assistant = max(
        (
            index
            for index, message in enumerate(messages)
            if message.get("role") == "assistant"
        ),
        default=-1,
    )
    consumed = [
        (index, part_index)
        for index, message in enumerate(messages)
        if index < last_assistant
        if message.get("role") == "user" and isinstance(message.get("content"), list)
        for part_index, part in enumerate(message["content"])
        if isinstance(part, dict) and part.get("type") == "tool_result"
    ]
    targets: dict[int, list[int]] = {}
    for index, part_index in consumed[:-3]:
        targets.setdefault(index, []).append(part_index)

    # Micro-experiment C (docs/RSI_RESEARCH_AND_PLAN.md §5): the marker
    # names what was cleared and how big it was, so the model can weigh a
    # re-fetch instead of guessing what "[cleared]" used to be. The name
    # comes from the paired tool_use block, read shape-agnostically.
    tool_names = {
        block_field(block, "id"): block_field(block, "name")
        for message in messages
        if message.get("role") == "assistant"
        and isinstance(message.get("content"), list)
        for block in message["content"]
        if _block_type(block) == "tool_use"
    }

    cleared = 0
    for index, part_indexes in targets.items():
        message = messages[index]
        content = list(message["content"])
        touched = False
        for part_index in part_indexes:
            part = content[part_index]
            weight = _result_weight(part.get("content"))
            if weight > 100:
                name = tool_names.get(part.get("tool_use_id"))
                size = f"{weight:,} chars"
                marker = (f"[cleared: {name}, {size}]" if name
                          else f"[cleared: {size}]")
                content[part_index] = {**part, "content": marker}
                cleared += 1
                touched = True
        if touched:
            messages[index] = {**message, "content": content}
    return cleared


def _result_weight(content) -> int:
    """Context weight of a tool_result's content, whichever shape.

    Micro-experiment D (docs/RSI_RESEARCH_AND_PLAN.md §5): the clear gate
    used to be `isinstance(content, str)`, so a block-shaped result hid
    behind its shape however old and huge. Weight is what the context
    actually pays -- serialized size, the same measure estimate_tokens
    uses -- so both shapes clear by the same rule.
    """

    if isinstance(content, str):
        return len(content)
    return len(json.dumps(content, default=str))


def _safe_result_id(value: str) -> str:
    return re.sub(r"[^A-Za-z0-9._-]", "_", value or "tool-result")[:100]


def tool_result_budget(
    messages: list,
    workspace: Path,
    *,
    max_bytes: int = 200_000,
    preview_chars: int = 2_000,
    secrets=None,
) -> int:
    """Persist largest results until the newest result batch fits its budget.

    What lands on disk is masked. The in-memory transcript is allowed to hold a
    raw credential -- it goes back to the provider that already has it and dies
    with the process -- but this writes into the *workspace*, where the file
    outlives the session and the agent can read it back. The replacement block
    even hands the model the path. Spilling context is not a reason to widen
    where a secret is stored.
    """
    if not messages:
        return 0
    content = None
    target_index = None
    for index in range(len(messages) - 1, -1, -1):
        candidate = messages[index].get("content")
        if (messages[index].get("role") == "user" and isinstance(candidate, list)
                and any(isinstance(part, dict) and part.get("type") == "tool_result"
                        for part in candidate)):
            content = candidate
            target_index = index
            break
    if content is None:
        return 0
    targets = [(position, part) for position, part in enumerate(content)
               if isinstance(part, dict) and part.get("type") == "tool_result"
               and isinstance(part.get("content"), str)]
    total = sum(len(part["content"].encode("utf-8")) for _, part in targets)
    if total <= max_bytes:
        return 0

    output_dir = Path(workspace) / ".task_outputs" / "tool-results"
    output_dir.mkdir(parents=True, exist_ok=True)
    replacements: dict[int, str] = {}
    for position, part in sorted(
        targets, key=lambda item: len(item[1]["content"]), reverse=True
    ):
        if total <= max_bytes:
            break
        original = part["content"]
        result_id = _safe_result_id(str(part.get("tool_use_id", "tool-result")))
        path = output_dir / f"{result_id}-{int(time.time() * 1000)}.txt"
        atomic_write_text(
            path, secrets.mask(original) if secrets is not None else original
        )
        preview = original[:preview_chars]
        replacement = (
            f'<persisted-output path="{path}" bytes="{len(original.encode("utf-8"))}">\n'
            f"{preview}\n</persisted-output>"
        )
        total -= len(original.encode("utf-8"))
        total += len(replacement.encode("utf-8"))
        replacements[position] = replacement
    if not replacements:
        return 0
    # Replace the block dicts *and* the message object -- do not edit in place.
    # The session mirrors the transcript to disk and detects a rewrite by
    # comparing message-object references (`_transcript_was_rewritten`); a block
    # edited inside the same message object is invisible to it, so an in-place
    # spill was never mirrored and a restart handed back the un-budgeted (large)
    # transcript -- the exact stale-store bug round 27 fixed for `microcompact`,
    # here in the one rewriter the mirroring test's roster had left out.
    new_content = [
        {**part, "content": replacements[position]}
        if position in replacements else part
        for position, part in enumerate(content)
    ]
    messages[target_index] = {**messages[target_index], "content": new_content}
    return len(replacements)


def context_used(agent) -> int:
    """How full the context is, preferring the provider's count to a guess.

    `estimate_tokens` is off by 0.36x-2.64x depending on content, and never saw
    the system prompt or tool schemas at all. Every response carries the exact
    number; `TokenMeter` keeps it. Falls back to the estimate for an agent that
    has no meter, or before the first response has been seen.

    Note this changes what `token_threshold` *means*: it used to be compared
    against an estimate that excluded the system prompt and tools, so the real
    prompt was always larger than the number being thresholded.
    """

    meter = getattr(agent, "token_meter", None)
    if meter is None:
        return estimate_tokens(agent.messages)
    envelope_of = getattr(agent, "_request_envelope", None)
    if callable(envelope_of):
        # An anchor read under one system-prompt/tool-catalog envelope
        # misprices another (an MCP connect alone can add tens of thousands
        # of schema tokens the anchor never saw). `used_for` sets the anchor
        # aside on mismatch and answers with the estimate until the next
        # response re-anchors.
        return meter.used_for(agent.messages, envelope=envelope_of())
    return meter.used(agent.messages)


@runtime_checkable
class Compactor(Protocol):
    async def maybe_compact(self, agent) -> None: ...
    async def compact(self, agent) -> None: ...


class InMemoryCompactor:
    """Bound context without persisting tool results or transcripts.

    Workflow workers use this compactor so their nominally read-only tool
    policy cannot be bypassed by an internal context-management write.
    """

    def __init__(
        self,
        token_threshold: int | None = None,
        *,
        max_messages: int = 50,
    ) -> None:
        self.token_threshold = token_threshold
        self.max_messages = max_messages

    async def maybe_compact(self, agent) -> None:
        threshold = self.token_threshold or agent.settings.token_threshold
        if context_used(agent) < threshold:
            return
        await self.compact(agent)

    async def compact(self, agent) -> None:
        threshold = self.token_threshold or agent.settings.token_threshold
        snip_compact(
            agent.messages, self.max_messages,
            retain_tokens=retained_budget(threshold), mask=_masker(agent),
        )
        microcompact(agent.messages)


#: Characters of serialized history one summary request may carry.
SUMMARY_INPUT_CHARS = 80_000
#: Successive caps on strings outside plain text (tool inputs and results,
#: thinking) when the history does not fit. Those payloads are most of a long
#: transcript and the least of what a handoff needs.
SUMMARY_PAYLOAD_CAPS = (4_000, 1_000, 200)
#: Cap on *every* string once payloads alone were not enough.
SUMMARY_TEXT_CAP = 2_000


def _clip_strings(value, cap: int, mask: Callable[[str], str] | None = None):
    if isinstance(value, str):
        if len(value) > cap and mask is not None:
            value = mask(value)  # before the cut, which can halve a secret
        return _clip_middle(value, cap) if len(value) > cap else value
    if isinstance(value, list):
        return [_clip_strings(item, cap, mask) for item in value]
    if isinstance(value, dict):
        return {key: _clip_strings(item, cap, mask) for key, item in value.items()}
    return value


def _clip_payloads(message, cap: int, mask: Callable[[str], str] | None = None):
    """Clip a message's non-text blocks; what anyone *said* stays whole."""

    if not isinstance(message, dict) or not isinstance(message.get("content"), list):
        return message
    return {**message, "content": [
        block if _block_type(block) == "text" else _clip_strings(block, cap, mask)
        for block in message["content"]
    ]}


def summary_input(
    messages: list,
    limit: int = SUMMARY_INPUT_CHARS,
    *,
    mask: Callable[[str], str] | None = None,
) -> str:
    """Serialize the history for the summarizer, oldest message included.

    This used to be the last 80,000 characters of the serialized transcript.
    The request asked for "important context, constraints, or user preferences"
    and then withheld whatever the user had said before the cut -- without a
    word that anything was missing. Now the bulk goes first (payloads, clipped
    progressively harder) and whole messages only after that, from the middle,
    with a row that counts them. The newest earlier summary keeps its place
    whatever its neighbours lose: it is the only record of the work before it,
    and the summary being written replaces it for good.
    """

    from .storage import _json_safe

    text = json.dumps(messages, default=str)
    if len(text) <= limit:
        return text
    plain = [_json_safe(message) for message in messages]
    for cap in SUMMARY_PAYLOAD_CAPS:
        text = json.dumps(
            [_clip_payloads(message, cap, mask) for message in plain], default=str
        )
        if len(text) <= limit:
            return text

    rows = [
        json.dumps(
            _clip_strings(
                _clip_payloads(message, SUMMARY_PAYLOAD_CAPS[-1], mask),
                SUMMARY_TEXT_CAP, mask,
            ),
            default=str,
        )
        for message in plain
    ]
    handoff, whole = max(
        ((index, text) for index, message in enumerate(plain)
         if (text := _user_role_text(message) or "").startswith(HANDOFF_PREFIX)),
        default=(-1, ""),
    )
    if handoff >= 0:
        if _message_cost(whole) > limit // 4:
            whole = _clip_to_cost(mask(whole) if mask is not None else whole, limit // 4)
        if whole is not None:
            rows[handoff] = json.dumps({"role": "user", "content": whole})
    costs = [len(row) + 2 for row in rows]
    # 100 covers the marker row and the brackets.
    room = limit - 100
    if handoff >= 0:
        room -= costs[handoff]  # paid for now, so free wherever the cut falls
        costs[handoff] = 0
    # A quarter for the oldest end: the task and its rules are stated there.
    head, used = 0, 0
    while head < len(rows) and used + costs[head] <= limit // 4:
        used += costs[head]
        head += 1
    tail = len(rows)
    while tail > head and used + costs[tail - 1] <= room:
        tail -= 1
        used += costs[tail]
    if tail > head:
        inside = [rows[handoff]] if head <= handoff < tail else []
        omitted = tail - head - len(inside)
        rows[head:tail] = [
            json.dumps(f"[{omitted} messages omitted from this summary input]"), *inside,
        ]
    return f"[{', '.join(rows)}]"


#: What a summary may cost to write. Under a turn budget it gets the ordinary
#: limit from the start: a cut-off summary is refused (see `compact`), and with
#: no budget left for a second request, every later turn would repeat the first.
SUMMARY_MAX_TOKENS = 2_000

#: The summarization request, framed as a handoff (Codex's "CONTEXT
#: CHECKPOINT COMPACTION" pattern, prompts/templates/compact/prompt.md in
#: openai/codex): name the four things a resuming agent actually needs,
#: instead of asking for an unstructured summary and hoping the right
#: content lands.
COMPACTION_PROMPT = (
    "You are performing a context checkpoint compaction. Write a handoff "
    "summary for another instance of this agent that will resume the task. "
    "Include: current progress and key decisions made; important context, "
    "constraints, or user preferences; what remains to be done, as clear "
    "next steps; any critical data, examples, or references needed to "
    "continue. Be concise, structured, and focused on letting the next "
    "instance continue seamlessly."
)

#: Prefixed to the summary when it replaces the transcript. Framing the
#: summary as ANOTHER instance's handoff (Codex's summary_prefix.md) keeps
#: the model from mistaking it for user input, and carries the one behavior
#: instruction that matters: build on the work, do not redo it.
SUMMARY_PREFIX = (
    "A previous instance of this agent worked on this task and left the "
    "handoff summary below. Build on what is already done; do not repeat "
    "completed work."
)


def _masker(agent) -> Callable[[str], str] | None:
    return getattr(getattr(agent, "secrets", None), "mask", None)


class DefaultCompactor:
    """Four ordered layers: result budget, snip, micro, LLM summary."""

    def __init__(self, token_threshold: int | None = None, *, max_messages: int = 50,
                 result_budget: int = 200_000) -> None:
        self.token_threshold = token_threshold
        self.max_messages = max_messages
        self.result_budget = result_budget

    async def maybe_compact(self, agent) -> None:
        persisted = tool_result_budget(
            agent.messages,
            agent.workspace,
            max_bytes=self.result_budget,
            secrets=getattr(agent, "secrets", None),
        )
        if persisted:
            await agent._send("compact", kind="budget", persisted=persisted)
        threshold = self.token_threshold or agent.settings.token_threshold
        # Cache-pressure gate (mined 2026-09-02): the corpus showed the prompt
        # cache decaying 88% -> 33% across a session as every history rewrite
        # invalidated the prefix from the edit point on. Below half the summary
        # threshold the transcript stays byte-stable and the cache keeps
        # paying; past it, context space wins over cache money.
        #
        # Snip sits behind the same gate. Its own trigger is a message *count*,
        # which is not pressure: measured on sixty one-tool rounds totalling
        # 1,345 tokens it rewrote the prefix 37 times and dropped a rule the
        # user had given in round five.
        snipped = 0
        if context_used(agent) > threshold // 2:
            snipped = snip_compact(
                agent.messages, self.max_messages,
                retain_tokens=retained_budget(threshold),
                mask=_masker(agent),
            )
        if snipped:
            await agent._send("compact", kind="snip", removed=snipped)
        cleared = 0
        if context_used(agent) > threshold // 2:
            cleared = microcompact(agent.messages)
        if cleared:
            await agent._send("compact", kind="micro", cleared=cleared)
        used = context_used(agent)
        meter = getattr(agent, "token_meter", None)
        grown = used if meter is None else meter.grown(used)
        # Over the threshold, and with something to gain: a summary cannot
        # shrink the system prompt and the tool schemas.
        if used > threshold and grown > threshold // 2:
            # The summary stage is itself a model call and can fail like one
            # (rate limits, overload, a provider error). It used to propagate:
            # the turn died on its *context-management* step, before the
            # request the user was waiting on was even attempted. DeepSeek
            # Harness's compaction taxonomy is explicit that a failed summary
            # closes the attempt with the surface unchanged -- the next
            # request either fits anyway or fails as itself, and *that* error
            # stays authoritative. Cancellation still wins.
            import asyncio

            try:
                await self.compact(agent)
            except asyncio.CancelledError:
                raise
            except Exception as error:
                await agent._send(
                    "compact", kind="failed",
                    error=f"{type(error).__name__}: {error}"[:500],
                )

    async def compact(self, agent) -> None:
        from .storage import _json_safe

        secrets = getattr(agent, "secrets", None)

        transcript_dir = agent.workspace / ".transcripts"
        transcript_dir.mkdir(parents=True, exist_ok=True)
        path = transcript_dir / f"transcript_{int(time.time() * 1000)}.jsonl"
        with open(path, "w") as f:
            for msg in agent.messages:
                # Detach before masking. An assistant turn can hold provider
                # block *objects*, and a masker that walks dicts and lists steps
                # straight past them -- the same trap that kept the durable
                # tables leaking after the event stream was fixed.
                if secrets is not None:
                    msg = secrets.mask_payload(_json_safe(msg))
                f.write(json.dumps(msg, default=str) + "\n")

        conv = summary_input(agent.messages, mask=_masker(agent))
        budget = getattr(agent, "token_budget", None)
        resp = await agent._create(
            [{"role": "user", "content": f"{COMPACTION_PROMPT}\n{conv}"}],
            max_tokens=SUMMARY_MAX_TOKENS if budget is None else DEFAULT_MAX_TOKENS,
            purpose="compaction",
        )
        if (getattr(resp, "stop_reason", None) == "max_tokens"
                and budget is not None and budget.exhausted):
            # Recovery hands back a cut-off reply when the turn cannot pay for
            # the rest. As an answer that is better than nothing; as the only
            # record of the work it would replace, it is worse than waiting.
            raise TokenBudgetExhausted(
                "the turn token budget ran out before the compaction summary "
                "was complete; the transcript is unchanged"
            )
        # Read shape-agnostically: this request can itself be truncated and
        # come back as a `ContinuedResponse`, whose content is dicts. Reading it
        # by attribute yielded an empty summary -- and this line is followed by
        # replacing the *entire* transcript, so the agent lost everything and
        # got a file path in return.
        summary = block_text(resp.content)
        if not summary.strip():
            # The next line replaces the ENTIRE transcript. An empty summary
            # would trade the whole working context for a file path -- refuse,
            # so the pressure path reports a failed attempt with the surface
            # unchanged and an explicit `compress` returns an error the model
            # can read.
            raise RuntimeError(
                "compaction summary came back empty; refusing to replace the "
                "transcript with nothing"
            )
        # The summary is model-written prose about a transcript that may hold a
        # credential, and it becomes the *permanent* history -- every later turn
        # carries it. Masking it is the one case of "prose the model wrote about
        # a secret" this harness can actually reach, because it asked for it.
        if secrets is not None:
            summary = secrets.mask(summary)
        # Provenance measured BEFORE the replacement, while the compacted
        # transcript still exists: how many messages this summary stands in
        # for, and the token estimate it replaced. Pi P1-4 -- summary,
        # retained tail, original history, generation usage and provenance
        # persisted SEPARATELY -- so an audit can answer "what did this
        # compaction cost and what did it replace" from the log alone,
        # never from prose inside the summary.
        replaced_count = len(agent.messages)
        replaced_tokens = estimate_tokens(agent.messages)
        usage = getattr(resp, "usage", None)
        # What the user said is carried over as they said it; the summary stays
        # last so the model resumes from the handoff instead of answering the
        # oldest question again.
        threshold = self.token_threshold or agent.settings.token_threshold
        kept, omitted = retain_user_messages(
            agent.messages, retained_budget(threshold), mask=_masker(agent),
        )
        note = ""
        if kept or omitted:
            note = f"[User messages kept verbatim above: {len(kept)}; omitted: {omitted}]\n"
        agent.messages[:] = [
            *kept,
            {"role": "user", "content":
                f"{HANDOFF_PREFIX} Full transcript: {path}]\n"
                f"{note}{SUMMARY_PREFIX}\n{summary}"},
        ]
        meter = getattr(agent, "token_meter", None)
        if meter is not None:
            meter.summarized(context_used(agent))
        await agent._send(
            "compact", kind="auto", transcript=str(path),
            replaced_messages=replaced_count,
            replaced_tokens_estimate=replaced_tokens,
            retained_user_messages=len(kept),
            omitted_user_messages=omitted,
            summary_input_tokens=getattr(usage, "input_tokens", None),
            summary_output_tokens=getattr(usage, "output_tokens", None),
            summary_model=getattr(resp, "model", None),
        )

#: The module's runtime-invariant posture (tools/verify_invariants.py).
NO_RUNTIME_INVARIANT = (
    "No runtime invariant: every compaction layer replaces objects rather than mutating them, which the transcript-mirror tests pin; runtime re-checking would re-read the whole log per pass."
)
