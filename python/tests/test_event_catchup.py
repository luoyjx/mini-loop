"""A resumed event stream either has no hole or says that it does.

Two numbers describe an event. `seq` is stamped on everything a session emits,
including streamed fragments; the store's `ordinal` counts only the rows it
kept. They are equal until a turn streams, which is why reading one as the
other passed every test that emitted no fragment.
"""

import asyncio
import dataclasses
import json
import pathlib
import threading
from types import SimpleNamespace

import pytest

pytest.importorskip("sse_starlette")

from starlette.requests import Request
from starlette.testclient import TestClient

from mini_loop import SessionManager, Settings
from mini_loop import session as session_module
from mini_loop.auth import NullAuth
from mini_loop.fake_llm import FakeAsyncAnthropic, FakeMessage, text, tool
from mini_loop.registry import Tool
from mini_loop.server import create_app
from mini_loop.session import LeaseLost
from mini_loop.storage import SQLiteStateStore
from mini_loop.teams import team_key

SKILLS = pathlib.Path(__file__).resolve().parent.parent / "skills"


def _manager(tmp_path, *, durable=True):
    settings = Settings(fake_llm=True, workspace_root=tmp_path / "ws",
                        skills_dir=SKILLS, trajectory_enabled=False)
    store = SQLiteStateStore(tmp_path / "state.db") if durable else None
    return SessionManager(settings, FakeAsyncAnthropic(), state_store=store)


async def _durable(session, count, *, fragments=0):
    for _ in range(count):
        for _ in range(fragments):
            await session.emit({"type": "assistant_delta", "text": "x", "_ephemeral": True})
        await session.emit({"type": "status", "status": "idle"})


async def _open(manager, session, cursor):
    app = create_app(manager=manager)
    app.state.manager, app.state.auth = manager, NullAuth()
    endpoint = next(r.endpoint for r in app.routes
                    if getattr(r, "path", "") == "/sessions/{session_id}/events")
    request = Request({
        "type": "http", "app": app, "method": "GET", "query_string": b"",
        "path": f"/sessions/{session.id}/events",
        "headers": [(b"last-event-id", str(cursor).encode())],
    })
    return await endpoint(request, session.id, True)


async def _observe(manager, session, cursor, *, during=None):
    """Drive the real endpoint's iterator; (reset notices, sequence numbers)."""

    response = await _open(manager, session, cursor)
    resets, ids = [], []
    # Not `wait_for`: its timeout would cancel the generator, which ends it.
    pending = asyncio.ensure_future(response.body_iterator.__anext__())
    try:
        while True:
            done, _ = await asyncio.wait({pending}, timeout=0.2)
            if not done:
                if during is None:
                    return resets, ids
                await during()
                during = None
                continue
            frame = pending.result()
            pending = asyncio.ensure_future(response.body_iterator.__anext__())
            payload = json.loads(frame["data"])
            if payload["type"] == "stream_reset":
                assert "id" not in frame, "a notice must not move the client's cursor"
                resets.append((len(ids), payload["reason"], payload["cursor"]))
            else:
                ids.append(payload["seq"])
    finally:
        pending.cancel()
        await asyncio.wait({pending})
        assert not session._subscribers
        await response.body_iterator.aclose()


def test_a_streamed_session_resumes_without_losing_stored_events(tmp_path):
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 300, fragments=4)
        return await _observe(manager, session, 200)

    resets, ids = asyncio.run(scenario())
    stored = [e["seq"] for e in manager.state_store.load_events(session.id)]
    assert session._seq == 1500 and len(stored) == 300
    assert ids == [seq for seq in stored if seq > 200]
    assert resets == []


def test_sequence_numbers_are_not_reissued_after_a_restart(tmp_path):
    first = _manager(tmp_path)
    session = first.create()
    asyncio.run(_durable(session, 40, fragments=4))
    seen = session._seq
    first.state_store.close()

    second = _manager(tmp_path)
    second.restore_sessions()
    revived = second.get(session.id)

    async def scenario():
        return await _observe(second, revived, seen, during=lambda: _durable(revived, 1))

    resets, ids = asyncio.run(scenario())
    assert ids and min(ids) > seen, "a client that kept its cursor sees nothing new"
    assert resets == []


@pytest.mark.parametrize("extra, expected", [(0, []), (1, [(0, "cursor_expired", 5)])])
def test_the_window_edge_is_exact(tmp_path, monkeypatch, extra, expected):
    monkeypatch.setattr(session_module, "MAX_EVENT_CATCHUP", 210)
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 5 + 210 + extra - session._seq)
        return await _observe(manager, session, 5)

    resets, ids = asyncio.run(scenario())
    assert resets == expected
    assert ids == list(range(6 + extra, 216 + extra))


def test_a_cursor_from_the_future_starts_over_instead_of_going_silent(tmp_path):
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 10)
        return await _observe(manager, session, 9_999,
                              during=lambda: _durable(session, 1))

    resets, ids = asyncio.run(scenario())
    assert resets == [(0, "cursor_ahead", 9_999)]
    assert ids == list(range(1, session._seq + 1))


def test_rows_another_process_stored_are_not_the_future(tmp_path):
    """Two processes share the store and the client moves between them."""

    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 3)
        for seq in range(4, 9):
            manager.state_store.append_event(
                session.id, {"type": "status", "status": "idle", "seq": seq,
                             "ts": 1.0, "session": session.id})
        return (await _observe(manager, session, 6),
                await _observe(manager, session, 9))

    behind, ahead = asyncio.run(scenario())
    assert behind == ([], [7, 8])
    assert ahead == ([(0, "cursor_ahead", 9)], [1, 2, 3])


def test_without_a_store_the_backlog_is_the_window(tmp_path):
    manager = _manager(tmp_path, durable=False)
    session = manager.create()

    async def scenario():
        await _durable(session, 250)
        return (await _observe(manager, session, 5),
                await _observe(manager, session, 100),
                await _observe(manager, session, 0))

    behind, within, fresh = asyncio.run(scenario())
    assert behind == ([(0, "cursor_expired", 5)], list(range(51, 251)))
    assert within == ([], list(range(101, 251)))
    assert fresh == ([], list(range(51, 251))), "a first connection missed nothing"


def test_a_client_that_falls_behind_is_told_where_the_hole_is(tmp_path, monkeypatch):
    monkeypatch.setattr(session_module, "SUBSCRIBER_QUEUE_MAX", 220)
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 10)
        return await _observe(manager, session, 0, during=lambda: _durable(session, 300))

    resets, ids = asyncio.run(scenario())
    assert ids == [*range(1, 11), *range(91, 311)]
    assert resets == [(10, "slow_consumer", 10)]


def test_a_hole_in_the_replayed_backlog_is_announced_too(tmp_path, monkeypatch):
    """A client that stalls right after connecting loses replayed events."""

    monkeypatch.setattr(session_module, "SUBSCRIBER_QUEUE_MAX", 220)
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 199)
        response = await _open(manager, session, 0)
        frames = response.body_iterator
        first = json.loads((await frames.__anext__())["data"])
        await _durable(session, 100)
        second = json.loads((await frames.__anext__())["data"])
        third = json.loads((await frames.__anext__())["data"])
        await frames.aclose()
        return first, second, third

    first, second, third = asyncio.run(scenario())
    assert first["seq"] == 1
    assert (second["type"], second.get("reason")) == ("stream_reset", "slow_consumer")
    assert third["seq"] == 80


def test_shedding_what_the_catch_up_delivered_is_not_a_hole(tmp_path, monkeypatch):
    monkeypatch.setattr(session_module, "SUBSCRIBER_QUEUE_MAX", 220)
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 199)
        frames = (await _open(manager, session, 1)).body_iterator
        seen = [json.loads((await frames.__anext__())["data"])]
        await _durable(session, 100)  # sheds replayed events 1..79 only
        while len(seen) < 298:
            seen.append(json.loads((await frames.__anext__())["data"]))
        await frames.aclose()
        return seen

    assert [e.get("seq") for e in asyncio.run(scenario())] == list(range(2, 300))


def _failing(session, monkeypatch):
    """Make the session's event writes fail; returns the switch that ends it."""

    def refuse(*_args, **_kwargs):
        raise OSError("database is locked")

    patch = pytest.MonkeyPatch()
    patch.setattr(session.state_store, "append_event", refuse)
    return patch.undo


def test_an_event_the_store_refused_is_still_delivered(tmp_path, monkeypatch):
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 5)
        recover = _failing(session, monkeypatch)
        await _durable(session, 1)
        recover()
        await _durable(session, 2)
        return await _observe(manager, session, 3)

    assert asyncio.run(scenario()) == ([], [4, 5, 6, 7, 8])


def test_refused_events_that_left_the_backlog_are_announced(tmp_path, monkeypatch):
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 8)
        recover = _failing(session, monkeypatch)
        await _durable(session, 300)
        recover()
        await _durable(session, 2)
        return (await _observe(manager, session, 8),
                await _observe(manager, session, 150))

    missed, unharmed = asyncio.run(scenario())
    assert missed == ([(0, "cursor_expired", 8)], list(range(111, 311)))
    assert unharmed == ([], list(range(151, 311)))


def test_a_cancelled_emit_is_published_once_it_is_stored(tmp_path):
    """Cancelled between the two, the row existed and no live client saw it."""

    manager = _manager(tmp_path)
    session = manager.create()
    entered, release = threading.Event(), threading.Event()

    class Trajectory:
        def append(self, _id, _event):
            entered.set()
            assert release.wait(5)

    async def scenario():
        live = session.subscribe(replay=False)
        session._trajectory_store = Trajectory()
        session._active_trajectory_id = "traj"
        task = asyncio.create_task(session.emit({"type": "status", "status": "running"}))
        assert await asyncio.to_thread(entered.wait, 5)
        task.cancel()
        await asyncio.sleep(0.01)
        release.set()
        with pytest.raises(asyncio.CancelledError):
            await task
        session._active_trajectory_id = None
        await _durable(session, 1)  # the held cancellation was delivered once
        return [live.get_nowait()["seq"] for _ in range(live.qsize())]

    seen = asyncio.run(scenario())
    assert seen == [e["seq"] for e in manager.state_store.load_events(session.id)][-2:]


def test_fragments_between_the_cursor_and_the_backlog_are_not_a_loss(tmp_path):
    manager = _manager(tmp_path, durable=False)
    session = manager.create()

    async def scenario():
        await _durable(session, 10)
        await _durable(session, 1, fragments=4)
        await _durable(session, 199)
        return await _observe(manager, session, 10)

    assert asyncio.run(scenario()) == ([], list(range(15, 215)))


def test_a_late_claim_continues_where_the_other_process_stopped(tmp_path):
    """Restored while another process held the lease, then given the lease."""

    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    asyncio.run(session.run("one"))
    second.restore_sessions()
    stale = second.get(session.id)
    assert not stale.lease_confirmed
    asyncio.run(session.run("two"))
    first.state_store.release_lease(session.id, first.instance_id)

    asyncio.run(stale.run("three"))
    asked = [m["content"] for m in second.state_store.load_messages(session.id)
             if m["role"] == "user" and isinstance(m["content"], str)]
    assert [t for t in asked if t in {"one", "two", "three"}] == ["one", "two", "three"]
    numbers = [e["seq"] for e in second.state_store.load_events(session.id)]
    assert len(numbers) == len(set(numbers)) and numbers == sorted(numbers)


def _asked(manager, session_id):
    return [m["content"] for m in manager.state_store.load_messages(session_id)
            if m["role"] == "user" and m["content"] in ("one", "two", "three", "four")]


def _numbers_are_unique(manager, session_id):
    numbers = [e["seq"] for e in manager.state_store.load_events(session_id)]
    return len(numbers) == len(set(numbers)) and numbers == sorted(numbers)


def test_a_lease_won_back_does_not_hide_who_held_it_in_between(tmp_path):
    """Idle past the TTL, taken over, given back: this handle never lost a race."""

    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    asyncio.run(session.run("one"))
    first.state_store.release_lease(session.id, first.instance_id)
    [other] = second.restore_sessions()
    assert other.lease_confirmed
    asyncio.run(other.run("two"))
    second.state_store.release_lease(session.id, second.instance_id)

    asyncio.run(session.run("three"))
    assert _asked(first, session.id) == ["one", "two", "three"]
    assert _numbers_are_unique(first, session.id)


def test_a_lease_that_merely_lapsed_changes_nothing(tmp_path):
    """A reload disarms the goal and replaces live text by its masked form."""

    manager = _manager(tmp_path)
    session = manager.create()
    asyncio.run(session.run("one"))
    manager.state_store.release_lease(session.id, manager.instance_id)
    session.reload = lambda: pytest.fail("nobody else held the session")
    asyncio.run(session.run("two"))
    assert _asked(manager, session.id) == ["one", "two"]


def test_restoring_beside_a_running_process_writes_nothing(tmp_path):
    """Its open tool call looks exactly like one that a crash left behind."""

    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    store = first.state_store
    session.agent.messages.extend([
        {"role": "user", "content": "one"},
        {"role": "assistant", "content": [
            {"type": "tool_use", "id": "t1", "name": "bash", "input": {"command": "x"}}]},
    ])
    session._flush_messages()
    store.write_approval({
        "approval_id": "a1", "session_id": session.id, "tool_use_id": "t1",
        "tool_name": "bash", "rule": "r", "message": "m", "input_preview": "{}",
        "status": "pending", "created_at": 1.0, "resolved_at": None,
        "kind": "permission", "answer": None})

    [restored] = second.restore_sessions()
    assert not restored.lease_confirmed
    assert store.message_count(session.id) == 2 == len(restored.agent.messages)
    assert [row["status"] for row in store.read_approvals(session.id)] == ["pending"]

    store.release_lease(session.id, first.instance_id)  # now it really is gone
    asyncio.run(restored.run("two"))
    assert [row["status"] for row in store.read_approvals(session.id)] == ["expired"]
    assert _asked(second, session.id) == ["one", "two"]


def test_a_reload_forgets_what_the_other_process_finished(tmp_path):
    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    todo = {"content": "old todo", "status": "pending", "activeForm": "doing"}
    session.agent.todo.items = [dict(todo)]
    session.steer("ship it now")
    [stale] = second.restore_sessions()
    stale.agent.state["goal"] = {"objective": "old goal", "phase": "complete"}
    assert stale._steering == ["ship it now"] and stale.agent.todo.items == [todo]

    session.agent.todo.items = []
    asyncio.run(session.run("one"))  # delivers the steer, rewrites the row
    # Writing the row from here would put back what the holder has finished.
    with pytest.raises(LeaseLost):
        stale.steer("said to the waiting process")
    first.state_store.release_lease(session.id, first.instance_id)
    assert stale.steer("said once the session is free") == 1
    asyncio.run(stale.run("two"))

    said = "\n".join(m["content"] for m in second.state_store.load_messages(session.id)
                     if m["role"] == "user" and isinstance(m["content"], str))
    assert said.count("ship it now") == 1, "a delivered steer was delivered again"
    assert said.count("said once the session is free") == 1, "an accepted steer was lost"
    assert "said to the waiting process" not in said
    assert stale.agent.todo.items == [] and stale.agent.state["goal"] is None


def test_a_steer_after_a_lapsed_lease_is_kept_or_refused(tmp_path):
    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    session.agent.todo.items = [
        {"content": "old todo", "status": "pending", "activeForm": "doing"}]
    asyncio.run(session.run("one"))
    first.state_store.release_lease(session.id, first.instance_id)
    [other] = second.restore_sessions()
    with pytest.raises(LeaseLost):
        session.steer("use the staging database")
    other.agent.todo.items = []
    asyncio.run(other.run("two"))
    second.state_store.release_lease(session.id, second.instance_id)

    # The holder is gone, but it has moved the session on since.
    assert session.steer("use the staging database") == 1
    assert session.agent.todo.items == []
    [row] = first.state_store.load_sessions()
    assert list(row.todos) == [] and row.run_count == 2
    asyncio.run(session.run("three"))
    said = str([m for m in first.state_store.load_messages(session.id) if m["role"] == "user"])
    assert said.count("use the staging database") == 1
    assert _asked(first, session.id) == ["one", "two", "three"]


def test_one_unusable_row_does_not_cost_the_sessions_before_it(tmp_path):
    first = _manager(tmp_path)
    sessions = [first.create() for _ in range(3)]
    for session in sessions:
        first.state_store.release_lease(session.id, first.instance_id)
    second = _manager(tmp_path)
    order = [row.session_id for row in second.state_store.load_sessions()]
    build = second._build_agent

    def broken(session, **options):
        if session.id == order[1]:
            raise OSError("volume is not mounted")
        return build(session, **options)

    second._build_agent = broken
    with pytest.raises(OSError):
        second.restore_sessions()
    holders = [second.state_store.lease_holder(session_id) for session_id in order]
    assert holders == [second.instance_id, None, None]
    assert asyncio.run(second.get(order[0]).run("one")) is not None
    assert second.get(order[1]) is None and second.get(order[2]) is None


def test_a_teammate_is_claimed_like_any_other_session(tmp_path):
    first, second = _manager(tmp_path), _manager(tmp_path)

    async def scenario():
        lead = first.create()
        inside, go_on = asyncio.Event(), asyncio.Event()
        calls = []

        async def create(**request):
            calls.append(request)
            if len(calls) == 1:
                inside.set()
                await go_on.wait()
            return FakeMessage([text("migrated")], "end_turn")

        first.client = SimpleNamespace(messages=SimpleNamespace(create=create))
        await first.spawn_teammate(lead.id, "alice", "worker", "migrate the parser")
        await asyncio.wait_for(inside.wait(), 5)
        [mate_id] = first._teammates[next(iter(first._teammates))].values()
        before = first.state_store.message_count(mate_id)
        restored = {s.id: s for s in second.restore_sessions()}
        assert not restored[mate_id].lease_confirmed
        assert first.state_store.message_count(mate_id) == before
        go_on.set()
        mate = first.get(mate_id)
        for _ in range(500):
            if not mate.busy:
                break
            await asyncio.sleep(0.01)
        said = str(first.state_store.load_messages(mate_id))
        await first.stop()
        return said

    said = asyncio.run(scenario())
    assert "migrated" in said and "InvariantError" not in said


@pytest.mark.parametrize("read", ["load_messages", "load_events"])
def test_a_reload_that_fails_is_tried_again(tmp_path, monkeypatch, read):
    """Also halfway, when the transcript is current and nothing looks behind."""

    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    asyncio.run(session.run("one"))
    [stale] = second.restore_sessions()
    asyncio.run(session.run("two"))
    first.state_store.release_lease(session.id, first.instance_id)

    with monkeypatch.context() as broken:
        broken.setattr(second.state_store, read,
                       lambda *a, **k: (_ for _ in ()).throw(OSError("database is locked")))
        with pytest.raises(OSError):
            asyncio.run(stale.run("three"))
    assert second.state_store.lease_holder(session.id) is None
    asyncio.run(stale.run("four"))
    assert _asked(second, session.id) == ["one", "two", "four"]
    assert _numbers_are_unique(second, session.id)


def test_a_connected_client_is_told_what_another_process_stored(tmp_path):
    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    asyncio.run(session.run("one"))
    [stale] = second.restore_sessions()
    cursor = stale._seq

    async def handed_over():
        await session.run("two")
        first.state_store.release_lease(session.id, first.instance_id)
        await stale.run("three")

    resets, ids = asyncio.run(_observe(second, stale, cursor, during=handed_over))
    assert resets == [(0, "slow_consumer", cursor)]
    assert ids[0] > cursor + 1 and ids == list(range(ids[0], stale._seq + 1))


def test_the_turns_own_stream_announces_its_holes_too(tmp_path, monkeypatch):
    monkeypatch.setattr(session_module, "SUBSCRIBER_QUEUE_MAX", 20)
    manager = _manager(tmp_path, durable=False)
    session = manager.create()

    async def burst(_message):
        await _durable(session, 60)
        return "done"

    session.agent.run = burst
    app = create_app(manager=manager)
    app.state.manager, app.state.auth = manager, NullAuth()
    app.state.settings = manager.settings
    route = next(r for r in app.routes
                 if getattr(r, "path", "") == "/sessions/{session_id}/messages/stream")
    request = Request({"type": "http", "app": app, "method": "POST", "query_string": b"",
                       "path": route.path, "headers": [], "client": ("test", 1)})
    body = route.endpoint.__annotations__["req"]
    if isinstance(body, str):
        from mini_loop import server

        body = getattr(server, body)

    async def scenario():
        response = await route.endpoint(request, session.id, body(message="go"))
        return [frame async for frame in response.body_iterator]

    delivered, resets = 0, 0
    for frame in asyncio.run(scenario()):
        payload = json.loads(frame["data"])
        if payload["type"] == "stream_reset":
            assert "id" not in frame
            assert (payload["reason"], payload["cursor"]) == ("slow_consumer", delivered)
            resets, delivered = resets + 1, None
            continue
        assert delivered is None or payload["seq"] == delivered + 1, "a silent hole"
        delivered = payload["seq"]
    assert resets >= 1 and delivered == session._seq


def test_a_negative_cursor_is_no_cursor(tmp_path):
    manager = _manager(tmp_path)
    session = manager.create()

    async def scenario():
        await _durable(session, 20)
        return await _observe(manager, session, -5)

    assert asyncio.run(scenario()) == ([], list(range(1, 21)))


def _lapse(manager, session_id):
    """What a step slower than the lease does to it."""

    assert manager.state_store.acquire_lease(session_id, manager.instance_id, ttl=-1)


def _answering(manager, during):
    """A model that runs `during` while it generates its first reply."""

    calls = []

    async def create(**request):
        calls.append(request)
        if len(calls) == 1:
            await during()
        return FakeMessage([text("migrated")], "end_turn")

    return SimpleNamespace(messages=SimpleNamespace(create=create))


def test_a_slow_step_does_not_end_a_teammates_turn(tmp_path):
    """Lapsed is not lost. A human may take longer than the lease to approve."""

    manager = _manager(tmp_path)

    async def scenario():
        lead = manager.create()

        async def slow():
            _lapse(manager, next(s for s in manager._sessions if s != lead.id))

        manager.client = _answering(manager, slow)
        await manager.spawn_teammate(lead.id, "alice", "worker", "migrate the parser")
        [(team_id, mates)] = manager._teammates.items()
        mate = manager.get(mates["alice"])
        await asyncio.wait_for(mate.spawn_task, 5)
        holder = manager.state_store.lease_holder(mate.id)
        told = str(manager.consume_team_inbox(team_id, "lead"))
        waiting = not mate.lifecycle_task.done()
        await manager.stop()
        return holder, told, waiting

    holder, told, waiting = asyncio.run(scenario())
    assert holder == manager.instance_id and "migrated" in told and waiting


def test_a_turn_that_was_overtaken_writes_nothing_and_says_so(tmp_path):
    first = _manager(tmp_path)
    store = first.state_store

    async def scenario():
        session = first.create()
        after = {}

        async def overtaken():
            _lapse(first, session.id)
            second = _manager(tmp_path)
            [other] = second.restore_sessions()
            await other.run("two")
            store.release_lease(session.id, second.instance_id)  # and it is gone
            after["rows"] = store.load_messages(session.id)

        session.agent.client = _answering(first, overtaken)
        live = session.subscribe(replay=False)
        with pytest.raises(LeaseLost):
            await session.run("one")
        heard = [live.get_nowait() for _ in range(live.qsize())]
        assert store.load_messages(session.id) == after["rows"]
        assert store.lease_holder(session.id) is None, "kept what it may not use"
        assert heard[-1]["type"] == "error" and "LeaseLost" in heard[-1]["error"]
        assert heard[-1]["state_persisted"] is False
        assert "error" not in [e["type"] for e in store.load_events(session.id)]
        await session.run("three")
        return session

    session = asyncio.run(scenario())
    assert _asked(first, session.id) == ["one", "two", "three"]


@pytest.mark.parametrize("taken", [False, True])
def test_an_idle_teammate_keeps_its_lease_or_tells_the_lead(tmp_path, taken):
    manager = _manager(tmp_path)
    manager.settings = dataclasses.replace(
        manager.settings, team_idle_poll=0.01, team_idle_timeout=60)
    store = manager.state_store

    async def scenario():
        lead = manager.create()
        await manager.spawn_teammate(lead.id, "alice", "worker", "stand by")
        [(team_id, mates)] = manager._teammates.items()
        mate = manager.get(mates["alice"])
        await mate.spawn_task
        manager.consume_team_inbox(team_id, "lead")
        _lapse(manager, mate.id)
        if taken:
            assert store.acquire_lease(mate.id, "another process", ttl=60)
            manager._deliver("lead", team_key(team_id, "alice"), "migrate the parser")
            await asyncio.wait({mate.lifecycle_task}, timeout=5)
            assert mate.lifecycle_task.done()
            assert "took over" in str(manager.consume_team_inbox(team_id, "lead"))
            left = str(manager.consume_team_inbox(team_id, "alice"))
            assert "migrate the parser" in left, "taken from the mailbox and dropped"
        else:
            for _ in range(200):
                if store.lease_holder(mate.id) == manager.instance_id:
                    break
                await asyncio.sleep(0.01)
            assert not store.acquire_lease(mate.id, "another process", ttl=60)
        await manager.stop()

    asyncio.run(scenario())


@pytest.mark.parametrize("ending", ["stop", "delete"])
def test_a_steer_after_the_end_does_not_bring_the_row_back(tmp_path, ending):
    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    asyncio.run(session.run("one"))
    if ending == "delete":
        assert first.delete(session.id)
    else:
        asyncio.run(first.stop())
        [other] = second.restore_sessions()
        asyncio.run(other.run("two"))
    before = second.state_store.load_sessions()
    with pytest.raises(RuntimeError):
        session.steer("too late")
    assert second.state_store.load_sessions() == before


def test_a_steer_while_the_last_turn_ends_is_refused_over_http(tmp_path):
    manager = _manager(tmp_path)
    session = manager.create()
    app = create_app(manager=manager)
    app.state.manager, app.state.auth = manager, NullAuth()
    app.state.settings = manager.settings
    client = TestClient(app, raise_server_exceptions=False)  # no lifespan: nothing is stopped

    async def scenario():
        session._running = asyncio.create_task(asyncio.Event().wait())
        session.stop_accepting("server is shutting down")
        reply = await asyncio.to_thread(
            client.post, f"/sessions/{session.id}/steer", json={"message": "late"})
        session._running.cancel()
        return reply

    reply = asyncio.run(scenario())
    assert (reply.status_code, reply.json()) == (503, {"detail": "server is shutting down"})
    assert session._steering == []


@pytest.mark.parametrize("trajectories", [False, True])
@pytest.mark.parametrize("during", ["tool", "generation"])
def test_cancelling_an_overtaken_turn_still_tells_its_clients(tmp_path, during, trajectories):
    first = _manager(tmp_path)
    store = first.state_store
    finished = []

    async def scenario():
        session = first.create()
        if trajectories:
            session._trajectory_store = SimpleNamespace(
                count=lambda **_f: 0, start=lambda **_f: "traj", append=lambda *_a: None,
                finish=lambda _id, **fields: finished.append(fields["status"]))
        working = asyncio.Event()

        async def create(**_request):
            if during == "tool":
                return FakeMessage([tool("slow")], "tool_use")
            working.set()
            await asyncio.Event().wait()

        async def slow(_ctx):
            working.set()
            await asyncio.Event().wait()

        session.agent.client = SimpleNamespace(messages=SimpleNamespace(create=create))
        session.agent.tools.register(
            Tool("slow", "Wait.", {"type": "object", "properties": {}}, slow,
                 readonly=True, risk="read"))
        live = session.subscribe(replay=False)
        turn = asyncio.create_task(session.run("one"))
        await asyncio.wait_for(working.wait(), 5)
        _lapse(first, session.id)
        second = _manager(tmp_path)
        [other] = second.restore_sessions()
        await other.run("two")
        log, rows = store.load_events(session.id), store.load_messages(session.id)
        assert await session.cancel()
        with pytest.raises(asyncio.CancelledError):
            await turn
        heard = [live.get_nowait() for _ in range(live.qsize())]
        added = [e["type"] for e in store.load_events(session.id)[len(log):]]
        return heard, added, store.load_messages(session.id) == rows

    heard, added, untouched = asyncio.run(scenario())
    assert [e["type"] for e in heard[-2:]] == ["status", "cancelled"]
    assert untouched and not {"status", "trajectory_end", "cancelled"} & set(added)
    assert finished == (["cancelled"] if trajectories else [])


def test_a_late_event_from_the_process_before_does_not_end_the_holders_turn(tmp_path):
    """It is how that process finds out. The holder's transcript is up to date."""

    manager = _manager(tmp_path)
    store = manager.state_store

    async def scenario():
        session = manager.create()

        async def slow():
            store.append_event(session.id, {"type": "tool_result", "seq": 2})
            _lapse(manager, session.id)

        session.agent.client = _answering(manager, slow)
        return await session.run("one")

    assert asyncio.run(scenario()) == "migrated"


@pytest.mark.parametrize("fragments", [0, 30])
def test_a_reload_is_told_however_many_numbers_were_used_up_here(tmp_path, fragments):
    first, second = _manager(tmp_path), _manager(tmp_path)
    session = first.create()
    asyncio.run(session.run("one"))
    first.state_store.release_lease(session.id, first.instance_id)
    [other] = second.restore_sessions()
    asyncio.run(other.run("two"))
    second.state_store.release_lease(session.id, second.instance_id)

    async def scenario():
        for _ in range(fragments):
            await session.emit({"type": "assistant_delta", "text": "x", "_ephemeral": True})
        live = session.subscribe(replay=False)
        last = session._seq
        await session.run("three")
        event = live.get_nowait()
        return last < live.shed < event["seq"]

    assert asyncio.run(scenario()), "the clients were not told of the other turn"


def test_a_claim_before_a_turn_counts_events_too(tmp_path):
    """Numbers given out by another process are not given out again."""

    manager = _manager(tmp_path)
    session, store = manager.create(), manager.state_store
    asyncio.run(session.run("one"))
    taken = session._seq + 5
    store.append_event(session.id, {"type": "status", "status": "idle", "seq": taken})
    asyncio.run(session.run("two"))
    numbers = [event["seq"] for event in store.load_events(session.id)]
    assert numbers == sorted(set(numbers)) and numbers[-1] > taken
