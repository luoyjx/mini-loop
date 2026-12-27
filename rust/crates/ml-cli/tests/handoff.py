"""Exercise Python → Rust → Python handoff in a disposable v7 database.

Run with the repository's Python environment and a built mini-loop executable:
.venv/bin/python -I rust/crates/ml-cli/tests/handoff.py rust/target/debug/mini-loop
"""

import asyncio
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def run_cli(binary, database, session, *, held):
    result = subprocess.run(
        [binary, "run", "--state", database, "--session", session, "second"],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    if held:
        assert result.returncode == 1 and "LeaseLost" in result.stderr, result
    else:
        assert result.returncode == 0 and "handled: second" in result.stdout, result


def check_state(database, session, count, previous):
    with sqlite3.connect(database) as store:
        rows = store.execute(
            "SELECT session_id, run_count, lease_owner FROM sessions"
        ).fetchall()
        assert rows == [(session, count, None)], rows
        actions = store.execute(
            "SELECT tool_name, status FROM actions WHERE session_id=?", (session,)
        ).fetchall()
        assert actions == [("bash", "completed")] * count, actions
        messages = [
            json.loads(payload)
            for (payload,) in store.execute(
                "SELECT payload FROM messages WHERE session_id=? ORDER BY ordinal",
                (session,),
            )
        ]
        assert len(messages) == 4 * count, messages
        assert messages[:len(previous)] == previous
        assert messages[-4]["content"] == ("first", "second", "third")[count - 1]
        assert [message["role"] for message in messages[-4:]] == [
            "user", "assistant", "user", "assistant"
        ]
        events = [
            json.loads(payload)
            for (payload,) in store.execute(
                "SELECT payload FROM events WHERE session_id=? ORDER BY ordinal",
                (session,),
            )
        ]
        numbers = [event["seq"] for event in events]
        assert numbers == sorted(set(numbers)), numbers
        assert sum(event["type"] == "done" for event in events) == count
        return messages


async def exercise(binary, directory):
    from mini_loop import SessionManager, Settings, SQLiteStateStore, build_client

    database = directory / "handoff.db"
    settings = Settings(fake_llm=True, workspace_root=directory / "workspaces",
                        trajectory_enabled=False, spill_dir=None)
    store = SQLiteStateStore(database)
    manager = SessionManager(settings, build_client(settings), state_store=store)
    try:
        session = manager.create()
        assert "handled: first" in await session.run("first")
        assert store.lease_holder(session.id) == manager.instance_id
        # The Rust process can read the session but must refuse to advance it.
        run_cli(binary, database, session.id, held=True)
        assert store.lease_holder(session.id) == manager.instance_id
    finally:
        await manager.stop()
        store.close()

    first = check_state(database, session.id, 1, [])
    run_cli(binary, database, session.id, held=False)
    second = check_state(database, session.id, 2, first)
    store = SQLiteStateStore(database)
    manager = SessionManager(settings, build_client(settings), state_store=store)
    try:
        manager.restore_sessions()
        restored = manager.get(session.id)
        assert restored is not None and store.lease_holder(session.id) == manager.instance_id
        assert "handled: third" in await restored.run("third")
    finally:
        await manager.stop()
        store.close()
    check_state(database, session.id, 3, second)
    print("Python → Rust → Python: 3 turns, 12 messages, 3 completed actions, ordered events and lease handoff")


if __name__ == "__main__":
    executable = Path(sys.argv[1]).resolve(strict=True)
    sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "python"))
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary).resolve()
        os.chdir(root)
        os.environ.clear()
        # Only fixed echo arguments are supplied by this offline test.
        os.environ.update(PATH=os.defpath, HOME=str(root), MINILOOP_FAKE_LLM="1",
                          MINILOOP_TRAJECTORIES="0", MINILOOP_SANDBOX="off")
        asyncio.run(exercise(executable, root))
