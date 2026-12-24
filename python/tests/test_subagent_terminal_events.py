"""Every delegation that starts is seen to finish, exactly once, and how.

`subagent_end` used to follow only a normal return. A provider that raised, or
a parent that was cancelled, left a `subagent_start` with nothing after it --
which is also what a subagent that is still working looks like.
"""

import asyncio
import contextlib
import pathlib
import threading
import time

import pytest

from mini_loop import SessionManager, Settings
from mini_loop.fake_llm import FakeAsyncAnthropic, text, tool
from mini_loop.storage import SQLiteStateStore
from mini_loop.subagents import InProcessSubagents

SKILLS = pathlib.Path(__file__).resolve().parent.parent / "skills"


class _Provider:
    def __init__(self, behaviour):
        self.behaviour = behaviour

    async def run(self, parent, *, prompt, agent_type, run_context):
        return await self.behaviour(prompt)


def _agent(tmp_path, behaviour, *, responder=None):
    manager = SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS,
                 spill_dir=None),
        FakeAsyncAnthropic(responder=responder),
    )
    session = manager.create()
    session.agent.subagents = _Provider(behaviour)
    events = []
    inner = session.agent.emit

    async def emit(event):
        events.append(event)
        await inner(event)

    session.agent.emit = emit
    return session, events


def _lifecycle(events):
    starts = [e for e in events if e["type"] == "subagent_start"]
    ends = [e for e in events if e["type"] == "subagent_end"]
    return starts, ends


def test_success_failure_and_silence_each_end_once(tmp_path):
    async def behaviour(prompt):
        if prompt == "boom":
            raise RuntimeError("worker vanished")
        return "" if prompt == "silent" else "found it"

    session, events = _agent(tmp_path, behaviour)

    async def scenario():
        assert await session.agent._run_subagent("ok") == "found it"
        assert await session.agent._run_subagent("silent") == "(subagent produced no summary)"
        with pytest.raises(RuntimeError):
            await session.agent._run_subagent("boom")

    asyncio.run(scenario())
    starts, ends = _lifecycle(events)
    assert [e["run_id"] for e in starts] == [e["run_id"] for e in ends]
    assert len({e["run_id"] for e in starts}) == 3
    assert [e["status"] for e in ends] == ["completed", "completed", "failed"]
    assert ends[2]["error"] == "RuntimeError: worker vanished"
    assert "error" not in ends[0]


def test_a_cancelled_parent_reports_the_child_as_cancelled(tmp_path):
    started = asyncio.Event()

    async def behaviour(prompt):
        started.set()
        await asyncio.sleep(60)

    session, events = _agent(tmp_path, behaviour)

    async def scenario():
        task = asyncio.create_task(session.agent._run_subagent("long"))
        await started.wait()
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task

    asyncio.run(scenario())
    starts, ends = _lifecycle(events)
    assert len(starts) == len(ends) == 1
    assert ends[0]["status"] == "cancelled" and ends[0]["run_id"] == starts[0]["run_id"]


def test_concurrent_children_of_one_type_stay_distinguishable(tmp_path):
    async def behaviour(prompt):
        await asyncio.sleep(0.02 if prompt == "slow" else 0)
        return prompt

    session, events = _agent(tmp_path, behaviour)

    async def scenario():
        await asyncio.gather(
            session.agent._run_subagent("slow"), session.agent._run_subagent("fast")
        )

    asyncio.run(scenario())
    starts, ends = _lifecycle(events)
    prompts = {e["run_id"]: e["prompt"] for e in starts}
    assert [e["summary"] for e in ends] == ["fast", "slow"]
    assert all(prompts[e["run_id"]] == e["summary"] for e in ends)


def test_a_failed_delegation_reaches_the_model_and_the_turn_goes_on(tmp_path):
    async def behaviour(prompt):
        raise RuntimeError("worker vanished")

    turns = iter([
        ([tool("task", "t1", prompt="look", agent_type="Explore")], "tool_use"),
        ([text("I will look myself.")], "end_turn"),
    ])
    session, events = _agent(tmp_path, behaviour, responder=lambda request: next(turns))
    assert asyncio.run(session.run("go")) == "I will look myself."
    _, ends = _lifecycle(events)
    assert [e["status"] for e in ends] == ["failed"]


def test_a_refused_delegation_neither_starts_nor_ends(tmp_path):
    async def behaviour(prompt):
        raise AssertionError("the provider must not run")

    session, events = _agent(tmp_path, behaviour)
    session.agent.depth = session.agent.settings.subagent_max_depth
    answer = asyncio.run(session.agent._run_subagent("too deep"))
    assert answer.startswith("(delegation refused")
    assert _lifecycle(events) == ([], [])
    assert [e["type"] for e in events] == ["subagent_refused"]


def test_a_child_that_ended_on_an_error_did_not_complete(tmp_path):
    """The built-in provider: `Agent.run` reports a provider error as text."""

    def broken(_request):
        raise ValueError("invalid api key")

    session, events = _agent(tmp_path, None, responder=broken)
    session.agent.subagents = InProcessSubagents()
    answer = asyncio.run(session.agent._run_subagent("look"))
    assert answer == "[Error] ValueError: invalid api key", "the parent still reads it"
    _, ends = _lifecycle(events)
    assert [(e["status"], e["error"]) for e in ends] == [
        ("failed", "ValueError: invalid api key")]


class _SlowTrajectory:
    """Holds the append of one event type until told to go on."""

    def __init__(self, slow):
        self.slow, self.entered, self.release = slow, threading.Event(), threading.Event()

    def append(self, _trajectory_id, event):
        if event["type"] == self.slow:
            self.entered.set()
            assert self.release.wait(5)


@pytest.mark.parametrize("moment", ["subagent_start", "subagent_end", "waiting to end"])
def test_a_cancel_during_the_record_itself_leaves_no_half_pair(tmp_path, moment):
    store = SQLiteStateStore(tmp_path / "state.db")
    manager = SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS),
        FakeAsyncAnthropic(), state_store=store)
    session = manager.create()
    session._trajectory_store = slow = _SlowTrajectory(moment)
    session._active_trajectory_id = "traj"
    ran = []

    async def behaviour(_prompt):
        ran.append(1)
        if moment == "waiting to end":
            await session._emit_lock.acquire()
            slow.entered.set()
        return "found it"

    session.agent.subagents = _Provider(behaviour)

    async def scenario():
        live = session.subscribe(replay=False)
        task = asyncio.create_task(session.agent._run_subagent("look"))
        assert await asyncio.to_thread(slow.entered.wait, 5)
        await asyncio.sleep(0)
        task.cancel()
        await asyncio.sleep(0.01)
        slow.release.set()
        if moment == "waiting to end":
            session._emit_lock.release()
        with pytest.raises(asyncio.CancelledError):
            await task
        await session.emit({"type": "status", "status": "idle"})
        return [live.get_nowait() for _ in range(live.qsize())]

    live = asyncio.run(scenario())
    stored = store.load_events(session.id)
    starts, ends = _lifecycle(live)
    assert [e["run_id"] for e in starts] == [e["run_id"] for e in ends] and len(starts) == 1
    assert ends[0]["status"] == ("cancelled" if moment == "subagent_start" else "completed")
    assert bool(ran) == (moment != "subagent_start"), "a cancelled start runs nothing"
    assert [e["seq"] for e in live] == [e["seq"] for e in stored][-len(live):]
    assert [e["seq"] for e in live] == list(range(live[0]["seq"], live[0]["seq"] + 3))


class _Recorder:
    """A trajectory store that remembers how each trajectory ended."""

    def __init__(self, slow=""):
        self.slow, self.entered, self.release = slow, threading.Event(), threading.Event()
        self.finished = []

    def count(self, _session_id):
        return 0

    def start(self, **_fields):
        return "traj"

    def append(self, _trajectory_id, event):
        if event["type"] == self.slow:
            self.entered.set()
            assert self.release.wait(5)

    def finish(self, trajectory_id, **fields):
        self.finished.append((trajectory_id, fields["status"]))


def _recorded(tmp_path, *, sink=None, trajectories=None, client=None):
    manager = SessionManager(
        Settings(fake_llm=True, workspace_root=tmp_path / "ws", skills_dir=SKILLS,
                 trajectory_enabled=False),
        client or FakeAsyncAnthropic(), event_sink=sink,
        state_store=SQLiteStateStore(tmp_path / "state.db"))
    session = manager.create()
    session._trajectory_store = trajectories
    return manager, session


@pytest.mark.parametrize("stuck, working, recorded", [
    *((stuck, working, recorded) for recorded in (True, False) for stuck, working in [
        ("subagent_start", False), ("subagent_end", False), ("note", False),
        # Cancelled at work: these events come from the cancellation itself.
        ("subagent_end", True), ("status", True), ("cancelled", True),
    ]),
    ("trajectory_end", False, True), ("trajectory_end", True, True),
])
def test_a_sink_that_never_answers_cannot_keep_a_turn_alive(
    tmp_path, monkeypatch, stuck, working, recorded
):
    """The record is protected from a cancellation; the observer is not."""

    from mini_loop import agent as agent_module, session as session_module

    monkeypatch.setattr(agent_module, "OBSERVER_GRACE_S", 0.05)
    monkeypatch.setattr(session_module, "OBSERVER_GRACE_S", 0.05)
    reached, stalled = asyncio.Event(), []

    async def sink(event):
        # Not the status that opens the turn: this is about the one that ends it.
        if event["type"] == stuck and event.get("status") != "running" and not stalled:
            stalled.append(event)
            reached.set()
            await asyncio.Event().wait()

    trajectories = _Recorder()
    manager, session = _recorded(
        tmp_path, sink=sink, trajectories=trajectories if recorded else None)

    async def behaviour(_prompt):
        if working:
            reached.set()
            await asyncio.Event().wait()
        return "found it"

    session.agent.subagents = _Provider(behaviour)

    async def turn(_message):
        await session.emit({"type": "note"})
        return await session.agent._run_subagent("look")

    session.agent.run = turn

    async def scenario():
        task = asyncio.create_task(session.run("go"))
        arrived = asyncio.create_task(reached.wait())
        await asyncio.wait({task, arrived}, timeout=5, return_when=asyncio.FIRST_COMPLETED)
        if not reached.is_set():
            return "the sink was never reached"
        stopping = asyncio.create_task(session.cancel())
        done, _ = await asyncio.wait({stopping}, timeout=5)
        for pending in (task, stopping):
            pending.cancel()
        await asyncio.wait({task, stopping}, timeout=5)
        return "" if done else "cancel() waited for the sink"

    assert asyncio.run(scenario()) == ""
    assert stalled, "the sink never stalled"
    stored = manager.state_store.load_events(session.id)
    starts, ends = _lifecycle(stored)
    assert [e["run_id"] for e in starts] == [e["run_id"] for e in ends]
    outcome = "completed" if stuck == "trajectory_end" and not working else "cancelled"
    assert trajectories.finished == ([("traj", outcome)] if recorded else [])
    assert session._active_trajectory_id is None
    assert [e["type"] for e in stored].count("cancelled") == 1


def test_a_slow_write_does_not_cost_a_cancelled_child_its_end(tmp_path, monkeypatch):
    """The limit is for the observer. Our own record may take as long as it takes."""

    from mini_loop import agent as agent_module

    monkeypatch.setattr(agent_module, "OBSERVER_GRACE_S", 0.02)
    manager, session = _recorded(tmp_path)
    started = asyncio.Event()

    async def behaviour(_prompt):
        started.set()
        await asyncio.Event().wait()

    session.agent.subagents = _Provider(behaviour)

    async def scenario():
        task = asyncio.create_task(session.agent._run_subagent("look"))
        await started.wait()
        await session._emit_lock.acquire()  # somebody else's event is being written
        task.cancel()
        await asyncio.sleep(0.1)
        session._emit_lock.release()
        with pytest.raises(asyncio.CancelledError):
            await task

    asyncio.run(scenario())
    [_], [end] = _lifecycle(manager.state_store.load_events(session.id))
    assert end["status"] == "cancelled"


def test_a_sink_that_never_answers_holds_up_nobody_elses_record(tmp_path):
    async def sink(event):
        if event["type"] == "note":
            await asyncio.Event().wait()

    manager, session = _recorded(tmp_path, sink=sink)

    async def scenario():
        live = session.subscribe(replay=False)
        tasks = [asyncio.create_task(session.emit({"type": kind})) for kind in ("note", "status")]
        await asyncio.wait(tasks, timeout=0.2)
        heard = [live.get_nowait()["type"] for _ in range(live.qsize())]
        for task in tasks:
            task.cancel()
        await asyncio.wait(tasks)
        return heard

    assert asyncio.run(scenario()) == ["note", "status"]


@pytest.mark.parametrize("ending", ["cancel", "stop"])
def test_a_sink_that_never_answers_cannot_keep_a_generation_alive(tmp_path, monkeypatch, ending):
    """The usual moment to cancel, and nobody wraps the event that reports it."""

    from mini_loop import session as session_module

    monkeypatch.setattr(session_module, "OBSERVER_GRACE_S", 0.05)
    generating = asyncio.Event()

    async def sink(event):
        if event["type"] == "model_start":
            generating.set()
        elif generating.is_set():
            await asyncio.Event().wait()

    manager, session = _recorded(tmp_path, sink=sink, client=FakeAsyncAnthropic(delay=60))

    async def scenario():
        turn = asyncio.create_task(session.run("go"))
        await asyncio.wait_for(generating.wait(), 5)
        await asyncio.sleep(0.02)
        ending_task = asyncio.create_task(
            session.cancel() if ending == "cancel" else manager.stop())
        done, _ = await asyncio.wait({ending_task}, timeout=5)
        for pending in (turn, ending_task):
            pending.cancel()
        await asyncio.wait({turn, ending_task}, timeout=5)
        return bool(done)

    assert asyncio.run(scenario()), "the sink kept the turn alive"
    stored = manager.state_store.load_events(session.id)
    assert [e["status"] for e in stored if e["type"] == "model_end"] == ["cancelled"]


@pytest.mark.parametrize("write, call", [(0.6, 0.02), (0.2, 0.1)],
                         ids=["the writes alone take longer", "both together take longer"])
def test_a_slow_disk_does_not_keep_the_end_from_a_healthy_sink(
    tmp_path, monkeypatch, write, call
):
    """The time is for the sink. Our own writes do not use it up."""

    from mini_loop import session as session_module

    monkeypatch.setattr(session_module, "OBSERVER_GRACE_S", 0.5)

    class Slow(_Recorder):
        def append(self, _trajectory_id, event):
            if started.is_set():
                time.sleep(write)

    heard, started = [], asyncio.Event()

    async def sink(event):
        if started.is_set():
            await asyncio.sleep(call)
        heard.append(event["type"])

    _, session = _recorded(tmp_path, sink=sink, trajectories=Slow())

    async def turn(_message):
        started.set()
        await asyncio.Event().wait()

    session.agent.run = turn

    async def scenario():
        task = asyncio.create_task(session.run("go"))
        await started.wait()
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task

    asyncio.run(scenario())
    assert heard == ["trajectory_start", "status", "trajectory_end", "status"]


def test_the_sink_hears_an_event_whose_writer_was_cancelled(tmp_path):
    """Clients have it and the log has it, so the sink gets it, too."""

    heard, trajectories = [], _Recorder(slow="note")

    async def sink(event):
        await asyncio.sleep(0.02)
        heard.append(event["type"])

    _, session = _recorded(tmp_path, sink=sink, trajectories=trajectories)
    session._active_trajectory_id = "traj"

    async def scenario():
        task = asyncio.create_task(session.emit({"type": "note"}))
        assert await asyncio.to_thread(trajectories.entered.wait, 5)
        task.cancel()
        await asyncio.sleep(0)
        trajectories.release.set()
        with pytest.raises(asyncio.CancelledError):
            await task

    asyncio.run(scenario())
    assert heard == ["note"]


def test_a_task_that_survived_a_cancelled_turn_is_not_hurried_later(tmp_path, monkeypatch):
    """A console loop catches Ctrl-C and asks for the next message."""

    from mini_loop import session as session_module

    monkeypatch.setattr(session_module, "OBSERVER_GRACE_S", 0.01)
    heard = []

    async def sink(event):
        await asyncio.sleep(0.05)
        heard.append(event["type"])

    _, session = _recorded(tmp_path, sink=sink)

    async def console():
        with contextlib.suppress(asyncio.CancelledError):
            await asyncio.Event().wait()
        await session.run("next")

    async def scenario():
        task = asyncio.create_task(console())
        await asyncio.sleep(0)
        task.cancel()
        await task

    asyncio.run(scenario())
    assert heard == [e["type"] for e in session._backlog] and heard[-1] == "done"


def test_a_cancelled_task_is_not_overtaken_on_the_way_to_the_sink(tmp_path):
    heard = []
    _, session = _recorded(tmp_path, sink=lambda e: heard.append(e["seq"]))

    async def reports_its_end():
        try:
            await asyncio.Event().wait()
        finally:
            await session.emit({"type": "note"})

    async def scenario():
        ending = asyncio.create_task(reports_its_end())
        await asyncio.sleep(0)
        ending.cancel()
        # Ready to run right after it, while the lock is free again.
        other = asyncio.create_task(session.emit({"type": "note"}))
        await asyncio.wait({ending, other}, timeout=5)

    asyncio.run(scenario())
    assert heard == [1, 2]


def test_the_sink_hears_events_in_the_recorded_order(tmp_path):
    heard = []

    async def sink(event):
        await asyncio.sleep(0.002 if event["seq"] % 2 else 0)
        heard.append(event["seq"])

    _, session = _recorded(tmp_path, sink=sink)

    async def scenario():
        await asyncio.gather(*(session.emit({"type": "note"}) for _ in range(20)))

    asyncio.run(scenario())
    assert heard == list(range(1, 21))


@pytest.mark.parametrize("cancels", [1, 2, 3])
@pytest.mark.parametrize("busy", ["writing", "waiting for the lock"])
def test_a_turn_cancelled_again_while_it_ends_still_ends(tmp_path, cancels, busy):
    """A server cancels for as long as the client is gone, not once."""

    writing = busy == "writing"
    trajectories = _Recorder(slow="trajectory_end" if writing else "")
    manager, session = _recorded(tmp_path, trajectories=trajectories)
    started = asyncio.Event()

    async def turn(_message):
        started.set()
        await asyncio.Event().wait()

    session.agent.run = turn

    async def scenario():
        task = asyncio.create_task(session.run("go"))
        await started.wait()
        if not writing:  # somebody else's event is being recorded
            await session._emit_lock.acquire()
        task.cancel()
        if writing:
            assert await asyncio.to_thread(trajectories.entered.wait, 5)
        else:
            await asyncio.sleep(0.01)
        for _ in range(cancels - 1):
            task.cancel()
            await asyncio.sleep(0.01)
        trajectories.release.set()
        if not writing:
            session._emit_lock.release()
        with pytest.raises(asyncio.CancelledError):
            await task

    asyncio.run(scenario())
    terminal = [e for e in manager.state_store.load_events(session.id)
                if e["type"] == "status" and e.get("cancelled")]
    assert len(terminal) == 1
    assert trajectories.finished == [("traj", "cancelled")]
    assert session._active_trajectory_id is None
