"""What the user said survives every way the transcript can shrink.

Four paths cut history and three of them used to lose the user's own words
without a trace: the summary was shown only the last 80,000 serialized
characters, the snip dropped the middle on a message *count*, and the overflow
shrink kept the last six messages and nothing else. A rule stated once, early,
is exactly what falls out of each.

Codex keeps recent user messages verbatim beside its summary
(codex-rs/core/src/compact.rs, build_compacted_history) and re-injects its
world state into the replacement history. These tests pin both, plus the bound
that keeps retention from undoing the compaction it rides on.
"""

import asyncio
import json
import pathlib

import pytest

from mini_loop import SessionManager, Settings, recovery
from mini_loop.compaction import (
    HANDOFF_PREFIX,
    HARNESS_MESSAGE_PREFIXES,
    MESSAGE_OVERHEAD,
    RETAINED_USER_TOKENS,
    SUMMARY_INPUT_CHARS,
    DefaultCompactor,
    InMemoryCompactor,
    estimate_tokens,
    retain_user_messages,
    retained_budget,
    snip_compact,
    summary_input,
    user_authored_text,
)
from mini_loop.fake_llm import FakeAsyncAnthropic, text, tool, validate_transcript
from mini_loop.recovery import DefaultRecovery, reactive_compact
from mini_loop.storage import SQLiteStateStore
from mini_loop.teams import team_key

SKILLS = pathlib.Path(__file__).resolve().parent.parent / "skills"
RULE = "RULE-7: never modify files under vendor/"


def _round(index, output="out"):
    return [
        {"role": "assistant", "content": [
            {"type": "tool_use", "id": f"t{index}", "name": "bash",
             "input": {"command": f"echo {index}"}}]},
        {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": f"t{index}", "content": output}]},
    ]


def _user(content):
    return {"role": "user", "content": content}


def _said(content):
    return {"role": "assistant", "content": [{"type": "text", "text": content}]}


def _manager(tmp_path, responder, **settings):
    store = settings.pop("state_store", None)
    return SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS,
                 spill_dir=None, **settings),
        FakeAsyncAnthropic(responder=responder),
        state_store=store,
    )


# --- the summary path --------------------------------------------------------

def test_an_early_rule_outlives_the_summary_and_a_restart(tmp_path):
    """The acceptance case: rule first, far more than 80,000 characters after
    it, a summarizer that forgets the rule, then a new process."""

    summary_requests = []

    def responder(request):
        if not request.get("tools"):
            summary_requests.append(request["messages"][0]["content"])
            return [text("Parsed three files. Next: the fourth.")], "end_turn"
        return [text("ok")], "end_turn"

    store = SQLiteStateStore(tmp_path / "state.db")
    manager = _manager(tmp_path, responder, state_store=store)
    session = manager.create()
    session.agent.messages.extend([_user(f"Refactor the parser. {RULE}"), _said("ok")])
    for index in range(40):
        session.agent.messages.extend(_round(index, "x" * 5_000))
    session.agent.messages.append(_said("three files done"))
    assert len(json.dumps(session.agent.messages)) > 2 * SUMMARY_INPUT_CHARS

    asyncio.run(session.agent.compactor.compact(session.agent))

    assert RULE in summary_requests[0], "the summarizer was never shown the rule"
    assert len(summary_requests[0]) < SUMMARY_INPUT_CHARS + 2_000
    assert session.agent.messages[0]["content"] == f"Refactor the parser. {RULE}"
    assert session.agent.messages[-1]["content"].startswith("[Context compressed.")
    assert len(session.agent.messages) == 2

    asyncio.run(session.run("continue"))
    store.release_lease(session.id, session.lease_owner)
    manager._sessions.clear()
    second = _manager(tmp_path, responder, state_store=store)
    restored = second.restore_scheduled_session(session.id)
    assert any(RULE in str(m["content"]) for m in restored.agent.messages)
    store.close()


def test_the_rule_survives_repeated_compactions_without_multiplying(tmp_path):
    session = _manager(
        tmp_path, lambda request: ([text("summary")], "end_turn")
    ).create()
    agent = session.agent
    agent.messages.append(_user(RULE))
    for generation in range(5):
        for index in range(4):
            agent.messages.extend(_round(f"{generation}-{index}"))
        agent.messages.append(_user(f"follow-up {generation}"))
        asyncio.run(agent.compactor.compact(agent))
    said = [m["content"] for m in agent.messages]
    assert said.count(RULE) == 1
    assert [s for s in said if s.startswith("follow-up")] == [
        f"follow-up {i}" for i in range(5)
    ]
    assert sum(s.startswith("[Context compressed.") for s in said) == 1


def test_the_event_counts_what_was_kept_and_what_was_not(tmp_path):
    session = _manager(
        tmp_path, lambda request: ([text("summary")], "end_turn"), token_threshold=2_000
    ).create()
    agent = session.agent
    events = []

    async def emit(event):
        events.append(event)

    agent.emit = emit
    agent.messages.extend([_user(RULE), *[_user(f"{i} " + "y" * 900) for i in range(9)]])
    asyncio.run(agent.compactor.compact(agent))
    event = next(e for e in events if e["type"] == "compact")
    assert event["retained_user_messages"] + event["omitted_user_messages"] == 10
    assert event["omitted_user_messages"] > 0
    assert (
        f"[User messages kept verbatim above: {event['retained_user_messages']}; "
        f"omitted: {event['omitted_user_messages']}]"
    ) in agent.messages[-1]["content"]


@pytest.mark.parametrize("threshold", [500, 5_000, 100_000])
def test_retention_cannot_trigger_the_next_compaction(tmp_path, threshold):
    """Kept text is bounded by the threshold it was compacted under."""

    session = _manager(
        tmp_path, lambda request: ([text("summary")], "end_turn"), token_threshold=threshold
    ).create()
    agent = session.agent
    agent.messages.extend(_user("z" * 3_000) for _ in range(200))
    asyncio.run(agent.compactor.compact(agent))
    assert estimate_tokens(agent.messages[:-1]) <= threshold // 5 + 50
    assert estimate_tokens(agent.messages) < threshold


# --- what the summarizer is shown --------------------------------------------

def test_a_short_history_is_serialized_untouched():
    messages = [_user(RULE), *_round(0)]
    assert summary_input(messages) == json.dumps(messages, default=str)


def test_payloads_are_clipped_before_any_message_is_dropped():
    messages = [_user(RULE)]
    for index in range(30):
        messages.extend([_said(f"decision {index}"), *_round(index, "x" * 6_000)])
    shown = json.loads(summary_input(messages))
    assert len(shown) == len(messages), "a message was dropped while payloads could give"
    assert shown[0]["content"] == RULE
    said = [
        block["text"]
        for message in shown[1:]
        for block in message["content"]
        if block["type"] == "text"
    ]
    assert said == [f"decision {index}" for index in range(30)]
    assert "characters omitted by compaction" in json.dumps(shown)


@pytest.mark.parametrize("size", [50, 3_000, 200_000])
def test_the_summary_input_is_bounded_and_says_what_it_left_out(size):
    messages = [_user(RULE)]
    for index in range(2_000):
        messages.append(_said(f"{index} " + "w" * size))
        if index * size > 3_000_000:
            break
    shown = summary_input(messages, 20_000)
    assert len(shown) <= 20_000
    rows = json.loads(shown)
    assert rows[0]["content"] == RULE
    marker = [row for row in rows if isinstance(row, str)]
    assert len(marker) == 1
    omitted = int(marker[0][1:].split()[0])
    assert omitted + len(rows) - 1 == len(messages), "the count must be exact"
    assert rows[-1]["content"][0]["text"].startswith(messages[-1]["content"][0]["text"][:3])


# --- the snip path -----------------------------------------------------------

def test_many_small_rounds_leave_the_prefix_alone(tmp_path):
    """Message count is not context pressure."""

    session = _manager(tmp_path, lambda request: ([text("x")], "end_turn")).create()
    agent = session.agent
    agent.messages.append(_user(RULE))
    compactor = DefaultCompactor()
    for index in range(60):
        agent.messages.extend(_round(index))
        first = agent.messages[0]
        before = list(agent.messages)
        asyncio.run(compactor.maybe_compact(agent))
        assert agent.messages[0] is first
        assert len(agent.messages) == len(before)
        assert all(a is b for a, b in zip(agent.messages, before))


def test_a_snip_buys_several_stable_rounds_and_keeps_the_rule():
    messages = [_user("Refactor the parser.")]
    rewrites = 0
    for index in range(60):
        if index == 5:
            messages.extend([_said("ok"), _user(RULE)])
        messages.extend(_round(index))
        rewrites += bool(snip_compact(messages))
        assert len(messages) <= 50
        validate_transcript(messages)
        if index >= 5:
            assert sum(m["content"] == RULE for m in messages) == 1
    assert 0 < rewrites <= 5, f"{rewrites} prefix rewrites in 60 rounds"


def test_a_chatty_middle_cannot_refill_what_the_snip_freed():
    messages = [_user("task")]
    for index in range(40):
        messages.extend([_said(f"a{index}"), _user(f"u{index}")])
    assert snip_compact(messages, max_messages=50) > 0
    assert len(messages) <= 45, "no headroom: the next round would snip again"


# --- the overflow path -------------------------------------------------------

class _Stub:
    transport = None

    def __init__(self):
        self.events = []

    async def _send(self, event_type, **fields):
        self.events.append({"type": event_type, **fields})


def _overflowing(limit):
    async def call(kwargs):
        if len(kwargs["messages"]) > limit:
            raise RuntimeError("prompt is too long: too many tokens")
        return type("R", (), {"stop_reason": "end_turn", "content": []})()

    return call


def test_an_overflow_keeps_the_task_it_was_serving(monkeypatch):
    monkeypatch.setattr(recovery, "backoff_delay", lambda *a, **k: 0)
    messages = [_user(f"Refactor the parser. {RULE}")]
    for index in range(20):
        messages.extend(_round(index, "x" * 400))
    live = list(messages)
    kwargs = {"model": "m", "messages": messages, "max_tokens": 8000}
    asyncio.run(DefaultRecovery().run(_Stub(), kwargs, _overflowing(20), live_history=live))
    assert RULE in json.dumps(live)
    assert RULE in json.dumps(kwargs["messages"])
    validate_transcript(live)


def test_retention_never_costs_a_turn_the_old_shrink_would_have_saved(monkeypatch):
    """If the provider refuses even the retained shrink, drop to the bare tail."""

    monkeypatch.setattr(recovery, "backoff_delay", lambda *a, **k: 0)
    messages = [_user("note " + "n" * 200) for _ in range(30)]
    kwargs = {"model": "m", "messages": list(messages), "max_tokens": 8000}
    stub = _Stub()
    # Seven is exactly the marker plus the six-message tail.
    asyncio.run(DefaultRecovery().run(stub, kwargs, _overflowing(7), live_history=messages))
    assert len(kwargs["messages"]) == 7 and len(messages) == 7
    assert [e["action"] for e in stub.events] == ["reactive_compact"] * 2


def test_one_word_messages_are_not_free():
    """Charging only for text kept every short message, so nothing shrank."""

    messages = [_user(str(index)) for index in range(100)]
    assert estimate_tokens(reactive_compact(messages)) < estimate_tokens(messages) // 4


# --- who said it -------------------------------------------------------------

@pytest.mark.parametrize("prefix", HARNESS_MESSAGE_PREFIXES)
def test_harness_messages_are_not_mistaken_for_the_user(prefix):
    assert user_authored_text(_user(f"{prefix}anything")) is None


def test_every_harness_injector_is_recognised(tmp_path):
    """The prefix list is only right while it matches what is really injected."""

    from mini_loop.caching import RUNTIME_FACTS_OPEN
    from mini_loop.session import posture_injector, steering_injector
    from mini_loop.stuck import StuckSignal

    session = _manager(tmp_path, lambda request: ([text("x")], "end_turn")).create()
    session.run_count = 1
    session.change_permission_mode("readonly")
    posture = asyncio.run(posture_injector(session.agent))
    assert user_authored_text(posture[0]) is None
    assert user_authored_text(_user(f"{RUNTIME_FACTS_OPEN}\nfacts")) is None
    signal = StuckSignal(pattern="monologue", detail="d", advice="a")
    assert user_authored_text(_user(signal.reminder())) is None

    session.steer(RULE)
    steered = asyncio.run(steering_injector(session.agent))
    assert RULE in user_authored_text(steered[0]), "steering is the user speaking"


def test_tool_results_and_assistant_text_are_not_user_messages():
    assert user_authored_text(_round(0)[1]) is None
    assert user_authored_text(_said("hello")) is None
    assert user_authored_text(_user("   ")) is None
    assert user_authored_text(_user([{"type": "text", "text": "hi"}])) == "hi"


# --- the budget --------------------------------------------------------------

def test_the_task_is_kept_when_newer_messages_fill_the_budget():
    """Strictly newest-first, Codex's order, would drop messages[0] here."""

    messages = [_user(RULE), *[_user(f"{i} " + "y" * 1_000) for i in range(50)]]
    kept, omitted = retain_user_messages(messages, 1_000)
    assert kept[0] is messages[0]
    assert kept[-1] is messages[-1]
    assert omitted == len(messages) - len(kept) > 0
    assert len(json.dumps(kept)) <= 4_000 + 2 * len(kept)


def test_an_oversized_message_keeps_both_ends():
    messages = [_user("START " + "y" * 50_000 + " END")]
    kept, omitted = retain_user_messages(messages, 500)
    assert omitted == 0
    assert kept[0]["content"].startswith("START") and kept[0]["content"].endswith("END")
    assert "characters omitted by compaction" in kept[0]["content"]
    assert len(messages[0]["content"]) == 50_010, "the original must not be edited"


def test_budgets():
    assert retained_budget(100_000) == RETAINED_USER_TOKENS
    assert retained_budget(500) == 100
    assert retain_user_messages([_user("hi")], 0) == ([], 1)
    assert MESSAGE_OVERHEAD == len('{"role": "user", "content": ""}')


# --- runtime state -----------------------------------------------------------

def test_the_todo_board_is_visible_again_after_a_compaction(tmp_path):
    seen = []
    board = [{"content": "ship parser", "status": "in_progress", "activeForm": "shipping"}]
    steps = iter([
        ([tool("TodoWrite", "t1", items=board)], "tool_use"),
        ([tool("compress", "t2")], "tool_use"),
        ([text("SUMMARY")], "end_turn"),
        ([tool("bash", "t3", command="echo hi")], "tool_use"),
        ([text("done")], "end_turn"),
    ])

    def responder(request):
        seen.append(str(request["messages"]))
        return next(steps)

    session = _manager(tmp_path, responder).create()
    asyncio.run(session.run("go"))
    # 0 plans, 1 compresses, 2 is the summary; 3 and 4 follow the compaction.
    assert [seen[i].count("Current TodoWrite state") for i in (3, 4)] == [1, 1]


# --- what is carried across, and at what price --------------------------------

HANDOFF = f"{HANDOFF_PREFIX} Full transcript: t.jsonl]\nDecision: do NOT touch prod."


@pytest.mark.parametrize("asked", [1, 2, 3, 12])
def test_a_snip_keeps_the_summary_of_what_came_before(asked):
    """The summary follows the kept user messages, so three of them used to push
    it out of the protected head and into the range the next snip deletes."""

    messages = [*(_user(f"request {i}") for i in range(asked)), _user(HANDOFF)]
    messages += [m for i in range(40) for m in _round(i)]
    before = len(messages)
    removed = snip_compact(messages)
    texts = [m["content"] for m in messages if isinstance(m["content"], str)]
    assert texts.count(HANDOFF) == 1
    assert before - removed + 1 == len(messages), "the count names what is gone"
    validate_transcript(messages)


def test_an_overflow_shrink_keeps_the_newest_summary_until_it_must_not():
    old = f"{HANDOFF_PREFIX} Full transcript: older.jsonl]\nstale"
    messages = [_user("task"), _user(old), _user(HANDOFF),
                *(m for i in range(12) for m in _round(i, "x" * 2_000))]
    kept = [m["content"] for m in reactive_compact(messages)]
    assert HANDOFF in kept and old not in kept
    assert HANDOFF not in [m["content"] for m in reactive_compact(messages, retain=False)]


def test_recalled_memory_neither_spends_the_budget_nor_poses_as_the_user():
    def recalled(body, said):
        return _user(f"<memory_context>\n{body}\n</memory_context>\n\n{said}")

    rules = [recalled("m" * 16_000, f"RULE {i}") for i in range(20)]
    kept, omitted = retain_user_messages(rules, RETAINED_USER_TOKENS)
    assert [m["content"] for m in kept] == [f"RULE {i}" for i in range(20)]
    assert omitted == 0

    kept, _ = retain_user_messages([recalled("MEMO " * 1_800, "u" * 9_000)], 1_500)
    assert "characters omitted" in kept[0]["content"] and "MEMO" not in kept[0]["content"]
    assert user_authored_text(recalled("m", "[Goal round 2/9] keep going")) is None
    plain = _user("nothing recalled")
    assert retain_user_messages([plain], 500)[0][0] is plain


def test_a_recurring_prompt_does_not_crowd_out_the_user():
    firing = "[Scheduled cron j1] " + "check the build " * 35
    messages = [_user("task"), _user(RULE), *(_user(firing) for _ in range(150))]
    kept, omitted = retain_user_messages(messages, RETAINED_USER_TOKENS)
    assert [m["content"] for m in kept] == ["task", RULE, firing]
    assert kept[-1] is messages[-1], "the newest firing may be the request in progress"
    assert omitted == 0


@pytest.mark.parametrize("edge", ["\u6307\u4ee4", "\U0001f6a7", "z"])
@pytest.mark.parametrize("budget", [800, RETAINED_USER_TOKENS])
def test_a_clipped_message_costs_no_more_than_its_allowance(edge, budget):
    """The ends that stay can be far dearer than the middle that goes."""

    said = edge * budget + "a" * (budget * 10) + edge * budget
    kept, _ = retain_user_messages([_user(said)], budget)
    assert budget // 2 < estimate_tokens(kept) <= budget


def test_clipping_twice_still_reports_everything_that_is_missing():
    said = "".join(f"{i:07d}," for i in range(40_000))
    once, _ = retain_user_messages([_user(said)], RETAINED_USER_TOKENS)
    twice, _ = retain_user_messages([*once, _user("next")], RETAINED_USER_TOKENS)
    left = twice[0]["content"]
    note = next(line for line in left.splitlines() if "characters omitted" in line)
    count = int(note.split()[1].replace(",", ""))
    assert left.count("characters omitted") == 1
    assert count == len(said) - (len(left) - len(note) - 2)


@pytest.mark.parametrize("compactor", [DefaultCompactor(4_000), InMemoryCompactor(4_000)])
def test_a_cut_does_not_leave_half_a_secret(tmp_path, compactor):
    from mini_loop.secrets import SecretRegistry

    registry = SecretRegistry()
    value = "sk-canary-" + "ABCDEFGHIJ" * 5
    registry.register("KEY", value)
    # Wherever the cut falls inside the head, a value is there to be halved.
    said = _user(f"{value} " * 2_000)
    kept, _ = retain_user_messages([said], 1_000, mask=registry.mask)
    assert "characters omitted" in kept[0]["content"] and "sk-canary" not in kept[0]["content"]
    whole, _ = retain_user_messages([_user(value)], 1_000, mask=registry.mask)
    assert whole[0]["content"] == value, "the live transcript keeps what was said"

    store = SQLiteStateStore(tmp_path / "state.db")
    manager = SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS,
                 spill_dir=None, trajectory_enabled=False),
        FakeAsyncAnthropic(responder=lambda _r: ([text("ok")], "end_turn")),
        state_store=store, secrets=registry,
    )
    session = manager.create()

    async def scenario():
        await session.run("hello")
        for index in range(5):  # past the head that a snip leaves alone
            session.agent.messages.extend(_round(index))
        await session.run(said["content"])
        for index in range(30):  # enough for a snip
            session.agent.messages.extend(_round(5 + index))
        await compactor.compact(session.agent)
        await session.run("next")

    asyncio.run(scenario())
    assert "characters omitted" in json.dumps(store.load_messages(session.id))
    store.close()
    assert b"sk-canary" not in b"".join(p.read_bytes() for p in tmp_path.glob("state.db*"))


def test_an_overflow_that_retention_cannot_shrink_falls_back_to_the_bare_one(tmp_path):
    messages = [_user("t" * 2_000), *_round(0), *_round(1), *_round(2, "o" * 30_000)]
    limit = estimate_tokens(messages) - 300
    agent = _manager(tmp_path, None).create().agent
    history, sent = list(messages), []

    async def call(kwargs):
        sent.append(estimate_tokens(kwargs["messages"]))
        if sent[-1] > limit:
            raise RuntimeError("prompt is too long")
        return "answered"

    request = {"messages": list(messages), "max_tokens": 100, "model": "m"}
    assert estimate_tokens(reactive_compact(messages)) >= estimate_tokens(messages)
    answer = asyncio.run(DefaultRecovery().run(agent, request, call, live_history=history))
    assert answer == "answered" and len(sent) == 2
    assert estimate_tokens(history) <= limit


def test_a_message_that_masking_makes_fit_is_kept_whole():
    secret = "sk-canary-" + "0" * 900
    said = f"use {secret} for " + "step " * 250
    [kept], _ = retain_user_messages(
        [_user(said)], 400, mask=lambda text: text.replace(secret, "<hidden>"))
    assert kept["content"] == said.replace(secret, "<hidden>")


@pytest.mark.parametrize("task", ["word " * 20_000, "指令" * 7_000])
def test_a_long_task_does_not_push_the_last_handoff_out_of_the_next_summary(task):
    facts = [f"fact {index}: " + "d" * 120 for index in range(50)]
    history = [_user(task), _user(f"{HANDOFF_PREFIX} Full transcript: t]\n" + "\n".join(facts))]
    for index in range(5):
        history.extend(_round(index))
    shown = summary_input(history)
    assert len(shown) <= SUMMARY_INPUT_CHARS
    assert [fact for fact in facts if fact not in shown] == []


@pytest.mark.parametrize("size", [100, 30_000, 400_000])
def test_a_handoff_never_overflows_the_summary_input(size):
    history = [_user("task " * 200) for _ in range(300)]
    history[150] = _user(f"{HANDOFF_PREFIX} Full transcript: t]\n" + "f" * size + " LAST-FACT")
    rows = json.loads(summary_input(history))
    assert len(json.dumps(rows)) <= SUMMARY_INPUT_CHARS
    [marker] = [row for row in rows if isinstance(row, str)]
    assert int(marker[1:].split()[0]) == len(history) - (len(rows) - 1)
    assert [row for row in rows if "LAST-FACT" in str(row)]


def test_the_summary_request_holds_no_half_of_a_secret(tmp_path):
    from mini_loop.secrets import SecretRegistry

    secret = "sk-canary-" + "ABCDEFGHIJ" * 5
    requests = []

    def responder(request):
        requests.append(str(request["messages"][0]["content"]))
        return [text("summary")], "end_turn"

    session = _manager(tmp_path, responder).create()
    session.agent.secrets = SecretRegistry()
    session.agent.secrets.register("KEY", secret)
    session.agent.messages.append(_user("a" * 970 + secret + "b" * 90_000))
    session.agent.messages.append(_said("ok"))
    asyncio.run(session.agent.compactor.compact(session.agent))
    assert "a" * 900 in requests[0] and "sk-canary" not in requests[0]


def test_the_message_that_woke_a_teammate_survives(tmp_path):
    """The mailbox is empty once read, and no other message states the task."""

    order, report = asyncio.run(_team_messages(tmp_path))
    # The turn before it can have ended on a limit, with tool results.
    for before in ([_said("idle")], _round(90)):
        history = [_user("You are teammate alice"), *before, order]
        for index in range(30):
            history.extend(_round(index, "o" * 400))
            if index == 10:
                history.append(report)
        snipped, reacted = list(history), list(history)
        for again in range(3):  # each time behind the last shrink's marker
            assert snip_compact(snipped)
            reacted = reactive_compact(reacted)
            for messages in (snipped, reacted):
                assert order in messages and report not in messages, again
                for index in range(30):
                    messages.extend(_round(100 * again + index, "o" * 400))


async def _team_messages(tmp_path):
    """What wakes an idle teammate, and what reaches one at work, as really written."""

    from mini_loop.teams import team_injector

    manager = _manager(tmp_path, lambda _r: ([text("ok")], "end_turn"))
    lead = manager.create()
    await manager.spawn_teammate(lead.id, "alice", "worker", "stand by")
    [(team_id, mates)] = manager._teammates.items()
    mate = manager.get(mates["alice"])
    seen = asyncio.Queue()

    async def run(prompt, **_options):
        seen.put_nowait(prompt)
        return "ok"

    await mate.spawn_task
    mate.run = run
    manager._deliver("lead", team_key(team_id, "alice"), "migrate the parser")
    order = _user(await asyncio.wait_for(seen.get(), 5))
    await manager.stop()
    manager.consume_team_inbox(team_id, "alice")
    manager._deliver("bob", team_key(team_id, "alice"), "status: 40 files read")
    [report] = await team_injector(mate.agent)
    return order, report
