"""One number bounds a turn and everything it delegates."""

import asyncio
import pathlib

import pytest

from mini_loop import SessionManager, Settings
from mini_loop.fake_llm import FakeAsyncAnthropic, FakeUsage, text, tool
from mini_loop.recovery import DefaultRecovery, is_prompt_too_long, is_transient
from mini_loop.token_budget import TokenBudget, TokenBudgetExhausted, billable_tokens

SKILLS = pathlib.Path(__file__).resolve().parent.parent / "skills"


class _Metered:
    """The fake client, billing a fixed amount per call and counting calls."""

    def __init__(self, responder, *, cost=100, usage=None, delay=0.0):
        self.inner = FakeAsyncAnthropic(responder=responder, nonstreaming_ceiling=None)
        self.calls, self.messages = [], self
        self.usage = usage if usage is not None else FakeUsage(cost - 10, output_tokens=10)
        self.delay = delay

    async def create(self, **kwargs):
        self.calls.append(kwargs)
        await asyncio.sleep(self.delay)
        response = await self.inner.messages.create(**kwargs)
        response.usage = self.usage
        return response


def _manager(tmp_path, client, budget, **settings):
    return SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS,
                 trajectory_enabled=False, spill_dir=None, turn_token_budget=budget,
                 **settings),
        client,
    )


def _spin(request):
    """A model that always has one more, never identical, command to run."""
    n = sum(1 for m in request["messages"] if m["role"] == "assistant")
    return [tool("bash", f"b{n}", command=f"echo step-{n}")], "tool_use"


def _events(session):
    events = []
    inner = session.agent.emit

    async def emit(event):
        events.append(event)
        await inner(event)

    session.agent.emit = emit
    return events


def _texts(messages):
    return [block["text"] for m in messages if isinstance(m["content"], list)
            for block in m["content"] if block.get("type") == "text"]


def test_a_turn_stops_at_its_limit_and_the_next_turn_starts_fresh(tmp_path):
    client = _Metered(_spin)
    session = _manager(tmp_path, client, 500).create()
    events = _events(session)

    answer = asyncio.run(session.run("go"))
    assert len(client.calls) == 5
    assert answer.startswith("[stopped: turn token budget exhausted (500 of 500)]")
    stops = [e for e in events if e["type"] == "token_budget_exhausted"]
    assert [(e["limit"], e["used"]) for e in stops] == [(500, 500)]
    assert not [e for e in events if e["type"] == "error"]

    asyncio.run(session.run("again"))
    assert len(client.calls) == 10
    assert session.agent.token_budget is None


def test_the_model_is_warned_once_while_it_can_still_act(tmp_path):
    client = _Metered(_spin)
    session = _manager(tmp_path, client, 1000).create()
    asyncio.run(session.run("go"))
    warnings = [t for t in _texts(session.agent.messages) if "of its 1000 tokens" in t]
    assert len(warnings) == 1 and "used 800" in warnings[0]


def test_a_child_draws_on_its_parents_budget(tmp_path):
    def responder(request):
        if "general-purpose subagent in" in str(request.get("system")):
            return _spin(request)
        n = sum(1 for m in request["messages"] if m["role"] == "assistant")
        return [tool("task", f"t{n}", prompt="dig", agent_type="general-purpose")], "tool_use"

    client = _Metered(responder)
    session = _manager(tmp_path, client, 700, subagent_max_rounds=50).create()
    events = _events(session)
    answer = asyncio.run(session.run("go"))

    assert len(client.calls) == 7, "the child may not open a limit of its own"
    assert answer.startswith("[stopped: turn token budget exhausted")
    ends = [e for e in events if e["type"] == "subagent_end"]
    assert [e["status"] for e in ends] == ["completed"]
    assert "[stopped: turn token budget exhausted" in ends[0]["summary"]


def test_parallel_children_overshoot_only_by_what_was_in_flight(tmp_path):
    client = _Metered(_spin, delay=0.01)
    manager = _manager(tmp_path, client, 400, subagent_max_rounds=50)
    parent = manager.create().agent

    async def scenario():
        parent.token_budget = TokenBudget(400)
        await asyncio.gather(*(parent._run_subagent(f"job {i}", "general-purpose") for i in range(3)))
        return parent.token_budget.used

    used = asyncio.run(scenario())
    assert 400 <= used < 400 + 3 * 100
    assert used == 100 * len(client.calls)


def test_every_request_recovery_sends_is_billed(tmp_path):
    """One logical answer, three requests: all of them cost tokens."""

    replies = iter([([text("one ")], "max_tokens"), ([text("two ")], "max_tokens"),
                    ([text("three")], "end_turn")])
    client = _Metered(lambda request: next(replies))
    manager = _manager(tmp_path, client, 10_000)
    agent = manager.create().agent
    agent.recovery = DefaultRecovery(escalate=False)
    agent.token_budget = budget = TokenBudget(10_000)
    answer = asyncio.run(agent.run("go"))
    assert [word in answer for word in ("one", "two", "three")] == [True] * 3
    assert len(client.calls) == 3 and budget.used == 300


def test_a_truncated_answer_survives_the_budget_running_out(tmp_path):
    replies = iter([([text("the part already paid for")], "max_tokens")])
    client = _Metered(lambda request: next(replies))
    session = _manager(tmp_path, client, 100).create()
    assert asyncio.run(session.run("go")) == (
        "[stopped: turn token budget exhausted (100 of 100)]\n"
        "Partial output before the stop:\nthe part already paid for")
    assert len(client.calls) == 1


def test_a_provider_that_reports_no_usage_still_reaches_the_limit(tmp_path):
    client = _Metered(_spin)
    client.usage = None
    session = _manager(tmp_path, client, 300, max_turns=200).create()
    answer = asyncio.run(session.run("go"))
    assert answer.startswith("[stopped: turn token budget exhausted")
    assert 1 <= len(client.calls) < 20


def test_off_by_default_and_negative_is_refused(tmp_path):
    assert Settings(workspace_root=tmp_path).turn_token_budget == 0
    with pytest.raises(ValueError, match="turn_token_budget"):
        Settings(workspace_root=tmp_path, turn_token_budget=-1)
    client = _Metered(_spin)
    session = _manager(tmp_path, client, 0, max_turns=6).create()
    answer = asyncio.run(session.run("go"))
    assert len(client.calls) == 6 and "budget" not in answer


def test_cached_input_is_free_and_cache_writes_are_not():
    usage = {"input_tokens": 5, "cache_read_input_tokens": 90_000,
             "cache_creation_input_tokens": 40, "output_tokens": 7}
    assert billable_tokens(usage) == 52
    assert billable_tokens(None) is None and billable_tokens({}) is None


def test_the_refusal_is_not_mistaken_for_a_provider_fault():
    budget = TokenBudget(1)
    budget.charge(1)
    with pytest.raises(TokenBudgetExhausted) as caught:
        budget.require()
    assert not is_transient(caught.value) and not is_prompt_too_long(caught.value)


@pytest.mark.parametrize("used", [42_900, 52_900])
def test_a_refusal_is_not_read_as_a_429_or_a_529(used):
    """Its message holds the counts, and those can contain the digits."""

    agent, calls = _Streaming(), []
    agent.token_budget = TokenBudget(40_000)
    agent.token_budget.charge(used)

    async def call(kwargs):
        calls.append(kwargs["model"])
        agent.token_budget.require()

    with pytest.raises(TokenBudgetExhausted):
        asyncio.run(DefaultRecovery(fallback_model="cheap").run(
            agent, {"model": "m", "max_tokens": 10, "messages": []}, call))
    assert calls == ["m"] and agent.state == {} and agent.sent == []


def test_every_agent_built_from_a_parent_shares_its_budget():
    """The builders are listed by scanning, so a new one has to answer too."""

    import mini_loop

    root = pathlib.Path(mini_loop.__file__).parent
    own_turns = {"manager.py", "runner.py"}  # sessions and workflow workers
    builders = {
        path.name for path in root.rglob("*.py")
        if any(marker in path.read_text() for marker in ("= Agent(\n", "return Agent(\n"))
    }
    assert builders >= own_turns | {"subagents.py", "verified_roles.py", "decision_llm.py"}
    for path in root.rglob("*.py"):
        if path.name in builders - own_turns:
            assert ".token_budget = parent.token_budget" in path.read_text(), path.name


def test_a_stop_does_not_pass_off_the_last_turns_answer_as_its_own(tmp_path):
    def responder(request):
        if request["messages"][-1]["content"] == "one":
            return [text("ANSWER-ONE")], "end_turn"
        return _spin(request)

    session = _manager(tmp_path, _Metered(responder), 200).create()
    assert asyncio.run(session.run("one")) == "ANSWER-ONE"
    for _ in range(2):
        assert asyncio.run(session.run("two")) == (
            "[stopped: turn token budget exhausted (200 of 200)]")


@pytest.mark.parametrize("escalate", [True, False])
@pytest.mark.parametrize("spoken", ["Writing the file.", ""])
def test_a_cut_off_tool_call_is_not_run_when_the_budget_is_gone(tmp_path, spoken, escalate):
    def responder(_request):
        call = tool("write_file", "w", path="a.txt", content="line1\nline2 cut he")
        return [*([text(spoken)] if spoken else []), call], "max_tokens"

    client = _Metered(responder)
    session = _manager(tmp_path, client, 100).create()
    session.agent.recovery = DefaultRecovery(escalate=escalate)
    answer = asyncio.run(session.run("write it"))
    assert len(client.calls) == 1
    assert not (session.workspace / "a.txt").exists()
    assert answer.startswith("[stopped: turn token budget exhausted (100 of 100)]")
    assert (spoken in answer) if spoken else "Partial" not in answer
    assert "tool_use" not in str(session.agent.messages)


class _Streaming:
    """Just enough of an agent for a recovery run."""

    def __init__(self):
        self.token_budget, self.state, self.sent = TokenBudget(1_000), {}, []
        self.transport = type("Transport", (), {"streaming": True})

    async def _send(self, kind, **fields):
        self.sent.append((kind, fields.get("action")))


@pytest.mark.parametrize("escalate", [True, False])
def test_a_refused_retry_returns_the_part_already_bought(escalate):
    """A sibling spends the rest between a truncated reply and the next request."""

    class Reply:
        stop_reason, usage, id, model = "max_tokens", None, "r1", "m"
        content = [{"type": "text", "text": "PAID "}]

    agent, calls = _Streaming(), []

    async def call(kwargs):
        calls.append(kwargs["max_tokens"])
        if len(calls) == 2:
            raise TokenBudgetExhausted("spent by a sibling")
        return Reply()

    async def run(call):
        request = {"messages": [{"role": "user", "content": "go"}],
                   "max_tokens": 8_000, "model": "m"}
        return await DefaultRecovery(escalate=escalate).run(agent, request, call)

    reply = asyncio.run(run(call))
    assert calls == ([8_000, 64_000] if escalate else [8_000, 8_000])
    assert [b["text"] for b in reply.content] == ["PAID "]
    assert reply.stop_reason == "max_tokens"
    assert ("recovery", "failed") not in agent.sent

    async def refused(_kwargs):
        raise TokenBudgetExhausted("spent before it began")

    with pytest.raises(TokenBudgetExhausted):
        asyncio.run(run(refused))


def test_half_a_summary_does_not_replace_the_transcript(tmp_path):
    """The summary is what a turn is likeliest to be cut off in, and the one
    reply that destroys what it was made from."""

    def responder(request):
        if "handoff" in str(request["messages"][0]["content"]).lower():
            return [text("Decision: do NOT")], "max_tokens"
        return [tool("compress", "c1")], "tool_use"

    client = _Metered(responder)
    session = _manager(tmp_path, client, 150).create()
    events = _events(session)
    answer = asyncio.run(session.run("ORIGINAL TASK"))
    assert len(client.calls) == 2, "the summary was requested and cut off"
    assert answer.startswith("[stopped: turn token budget exhausted (200 of 150)]")
    assert session.agent.messages[0]["content"] == "ORIGINAL TASK"
    assert "do NOT" not in str(session.agent.messages)
    assert not [e for e in events if e["type"] == "compact" and e.get("kind") == "auto"]


def test_a_budget_smaller_than_one_summary_still_gets_past_it(tmp_path):
    """The refused half would be requested again by every turn after this one."""

    def responder(request):
        if not request.get("tools"):  # the summary needs more than 2,000 tokens
            whole = request["max_tokens"] >= 2_600
            return [text("HANDOFF" if whole else "HAND")], "end_turn" if whole else "max_tokens"
        return [text("answered")], "end_turn"

    client = _Metered(responder)
    session = _manager(tmp_path, client, 100, token_threshold=1_000).create()
    for index in range(6):
        session.agent.messages.extend([
            {"role": "user", "content": f"request {index} " + "x" * 1_000},
            {"role": "assistant", "content": [{"type": "text", "text": "ok " * 400}]}])
    first = asyncio.run(session.run("carry on"))
    assert first.startswith("[stopped: turn token budget exhausted")
    assert "HANDOFF" in str(session.agent.messages)
    assert asyncio.run(session.run("carry on")) == "answered"


def test_a_goal_round_the_turn_cannot_pay_for_is_not_used_up(tmp_path):
    from mini_loop.goals import GoalContinuation

    client = _Metered(lambda _request: ([text("done for now")], "end_turn"))
    session = _manager(tmp_path, client, 100).create()
    agent = session.agent
    agent.state["goal"] = {
        "id": "g", "objective": "ship", "phase": "active", "revision": 1,
        "rounds_started": 0, "max_rounds": 3, "blocked": None}
    agent.state["goal_armed"] = True
    if not any(isinstance(hook, GoalContinuation) for hook in agent.hooks._hooks):
        agent.hooks.add(GoalContinuation())
    events = _events(session)
    for _ in range(4):
        assert asyncio.run(session.run("go")) == "done for now"
    assert len(client.calls) == 4
    goal = agent.state["goal"]
    assert (goal["phase"], goal["rounds_started"]) == ("active", 0)
    assert agent.state["goal_armed"], "the goal is waiting, not finished"
    assert len([e for e in events if e["type"] == "token_budget_exhausted"]) == 4
