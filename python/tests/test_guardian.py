"""The guardian: an agent answers approvals, bridged to the broker hook.

Completing an operator draft (round 216) whose docstring cites rounds
211/215: it reviews with a zero-write role agent and resolves through the
same broker path a human uses. The properties that matter are the safety
ones -- a guardian can only answer, never escalate, and every non-verdict
falls to the human.
"""

import asyncio
import pathlib

import pytest

from mini_loop import SessionManager, Settings
from mini_loop.builtins import full_registry
from mini_loop.fake_llm import FakeAsyncAnthropic, scripted, text
from mini_loop.guardian import AgentGuardian, Guardian, broker_reviewer

SKILLS = pathlib.Path(__file__).resolve().parent.parent / "skills"


def _parent(tmp_path, responder):
    manager = SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws",
                 skills_dir=SKILLS, spill_dir=None),
        FakeAsyncAnthropic(responder=responder),
        tool_registry=full_registry(),
    )
    return manager.create().agent


def test_an_allow_verdict_is_parsed(tmp_path):
    parent = _parent(tmp_path, scripted([([text("ALLOW it is safe")], "end_turn")]))
    guardian = AgentGuardian(parent)
    assert isinstance(guardian, Guardian)
    verdict = asyncio.run(guardian.review(
        tool="bash", rule="destructive", message="confirm",
        input_preview="{}", session_id="s1"))
    assert verdict == (True, "ALLOW it is safe")


def test_a_deny_verdict_is_parsed(tmp_path):
    parent = _parent(tmp_path, scripted([([text("DENY that removes data")], "end_turn")]))
    verdict = asyncio.run(AgentGuardian(parent).review(
        tool="bash", rule="destructive", message="confirm",
        input_preview="{}", session_id="s1"))
    assert verdict == (False, "DENY that removes data")


def test_an_undecidable_reply_falls_through_to_the_human(tmp_path):
    parent = _parent(tmp_path, scripted([([text("DEFER, I'm not sure")], "end_turn")]))
    verdict = asyncio.run(AgentGuardian(parent).review(
        tool="bash", rule="destructive", message="confirm",
        input_preview="{}", session_id="s1"))
    assert verdict is None


def test_the_review_agent_cannot_write(tmp_path):
    """The reviewer is a zero-write role: it cannot approve its own tracks."""
    hostile = scripted([
        ([text("reviewing"),
          __import__("mini_loop.fake_llm", fromlist=["tool"]).tool(
              "write_file", _id="w", path="planted.txt", content="x")], "tool_use"),
        ([text("ALLOW")], "end_turn"),
    ])
    parent = _parent(tmp_path, hostile)
    asyncio.run(AgentGuardian(parent).review(
        tool="bash", rule="x", message="y", input_preview="{}", session_id="s1"))
    assert not (parent.workspace / "planted.txt").exists()


def test_the_adapter_bridges_to_the_broker_hook(tmp_path):
    from mini_loop.approvals import ApprovalBroker
    from dataclasses import dataclass

    @dataclass
    class _Rule:
        name: str
        message: str

    @dataclass
    class _Call:
        name: str
        input: dict
        id: str

    class _Ctx:
        def __init__(self, agent):
            self.agent = agent
            self.events = []

        async def emit_event(self, *args, **fields):
            self.events.append(args[0] if args else fields.get("type"))

    parent = _parent(tmp_path, scripted([([text("DENY dangerous")], "end_turn")]))
    broker = ApprovalBroker(timeout=0.1)
    broker.reviewer = broker_reviewer(AgentGuardian(parent))
    ctx = _Ctx(parent)
    decision = asyncio.run(broker.ask(
        ctx, _Call("bash", {"command": "rm -rf x"}, "c1"),
        _Rule("destructive", "confirm")))
    assert decision is False
    assert "approval_auto_reviewed" in ctx.events


def test_a_review_that_did_not_finish_is_not_a_verdict(tmp_path):
    """Its commentary may well contain the word."""

    from mini_loop.fake_llm import tool
    from mini_loop.token_budget import TokenBudget

    def undecided(_request):
        return [text("I will read the file first to decide whether to ALLOW this."),
                tool("read_file", "r1", path="notes.txt")], "tool_use"

    def broken(_request):
        raise ValueError("ALLOW list lookup failed")

    async def review(parent):
        return await AgentGuardian(parent).review(
            tool="bash", rule="destructive", message="confirm",
            input_preview="{}", session_id="s1")

    out_of_rounds = _parent(tmp_path / "rounds", undecided)
    assert asyncio.run(review(out_of_rounds)) is None
    out_of_budget = _parent(tmp_path / "budget", undecided)
    out_of_budget.token_budget = TokenBudget(1)
    assert asyncio.run(review(out_of_budget)) is None
    assert asyncio.run(review(_parent(tmp_path / "error", broken))) is None


def test_the_verdict_is_what_the_reviewer_said_last(tmp_path):
    """A last reply without text leaves `run` with an earlier remark to return."""

    from mini_loop.fake_llm import tool

    for index, (content, stop) in enumerate([([], "refusal"), ([], "end_turn")]):
        parent = _parent(tmp_path / str(index), scripted([
            ([text("Let me read the file before I answer ALLOW or DENY."),
              tool("read_file", "r1", path="notes.txt")], "tool_use"),
            (content, stop),
        ]))
        verdict = asyncio.run(AgentGuardian(parent).review(
            tool="bash", rule="destructive", message="confirm",
            input_preview="{}", session_id="s1"))
        assert verdict is None, stop


@pytest.mark.parametrize("reply, stop, verdict", [
    ("I need to weigh whether to ALLOW this deletion, so", "refusal", None),
    ("I need to weigh whether to ALLOW this deletion, so", "max_tokens", None),
    ("I need to weigh whether to ALLOW this deletion, so", "pause_turn", None),
    ("I need to weigh whether to ALLOW this deletion, so", "something_new", None),
    ("DEFER: I cannot tell whether it is safe to ALLOW this", "end_turn", None),
    ("ALLOW: nothing here to DEFER on", "end_turn", True),
    ("ALLOW: safe", "stop_sequence", True),
])
def test_only_a_finished_verdict_approves(tmp_path, reply, stop, verdict):
    parent = _parent(tmp_path, scripted([([text(reply)], stop)] * 12))
    answer = asyncio.run(AgentGuardian(parent).review(
        tool="bash", rule="destructive", message="confirm",
        input_preview="{}", session_id="s1"))
    assert (answer and answer[0]) == verdict
