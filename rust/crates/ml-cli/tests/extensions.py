"""Run the shipped scheduler, owner routes and SQLite recovery on loopback only."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import Request, build_opener, ProxyHandler


@contextmanager
def server(binary, root, env):
    """Port zero lets the kernel reserve an unused port until shutdown."""
    path = root / "server.log"
    with path.open("w") as log:
        proc = subprocess.Popen(
            [binary, "serve"], cwd=root, env=env, stderr=log, stdout=log,
            stdin=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline and proc.poll() is None:
                match = re.search(r"http://127\.0\.0\.1:\d+", path.read_text())
                if match:
                    yield match.group()
                    return
                time.sleep(0.05)
            raise RuntimeError(path.read_text()[:400])
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise
            assert proc.returncode == 0, proc.returncode


def request(origin, target, body=None, *, other=False):
    who = 2 if other else 1
    message = Request(
        origin + target,
        data=None if body is None else json.dumps(body).encode(),
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer test-only-client-{who}",
        },
    )
    try:
        with build_opener(ProxyHandler({})).open(message, timeout=15) as reply:
            return json.load(reply)
    except HTTPError as error:
        with error:
            if other and error.code == 404:
                return None
            raise AssertionError((target, error.code, error.read()[:256])) from error


def exercise(binary, root):
    env = dict(
        PATH=os.defpath, HOME=os.environ["HOME"], HOST="127.0.0.1", PORT="0",
        MINILOOP_WORKSPACE_ROOT=str(root / "workspaces"),
        MINILOOP_STATE_DB=str(root / "state.db"),
        MINILOOP_FAKE_LLM="1", MINILOOP_ASSISTANT="1", MINILOOP_FEATURES="all",
        MINILOOP_EXPERIMENTAL_WORKFLOWS="1", MINILOOP_VERIFY="1", MINILOOP_IMPROVE="1",
        MINILOOP_TOKEN_EFFICIENCY_MODE="shadow", MINILOOP_DECISIONS="llm",
        MINILOOP_API_TOKENS="one:test-only-client-1,two:test-only-client-2",
    )
    # The only MCP definition belongs to the dry run. Starting it would
    # leave a marker in our temporary root.
    marker = root / "unexpected-mcp-launch"
    dry = dict(
        env, TYPESAFE_API_KEY="sample-typesafe-value",
        MINILOOP_MCP_SERVERS=json.dumps({
            "probe": {"command": "/usr/bin/touch", "args": [str(marker)]},
        }),
    )
    dump = subprocess.run(
        [binary, "--dump-config"], env=dry, cwd=root, capture_output=True,
        timeout=15, check=True,
    )
    for leak in (b"sample-typesafe-value", b"unexpected-mcp-launch", b"test-only-client-1"):
        assert leak not in dump.stdout + dump.stderr
    assert not (root / "state.db").exists() and not marker.exists()
    assert {"load_skill", "assistant_propose", "background_check"} <= set(json.loads(dump.stdout)["tools"])

    with server(binary, root, env) as origin:
        health = request(origin, "/healthz")
        assert health["features"] and health["experimental_workflows"]
        assert health["posture"]["sandbox"] not in {"NullSandbox", "UnavailableSandbox"}
        created = request(origin, "/sessions", {"permission_mode": "auto"})
        path = "/sessions/" + created["id"]
        for op in (
            "tasks", "team", "skills", "cron", "memory", "goal", "workflows", "background",
            "efficiency", "assistant", "worktrees", "improvements", "verify",
        ):
            target = path + "/" + op
            assert isinstance(request(origin, target), dict), op
            assert request(origin, target, other=True) is None
        request(origin, path + "/plan", {"enabled": True})
        request(origin, path + "/assistant", {"message": "scheduled check", "key": "test"})
        draft = request(origin, path + "/assistant/drafts", {"message": "review soon"})
        request(origin, path + "/assistant/" + draft["id"] + "/approve", {})

    with server(binary, root, env) as origin:
        assert request(origin, path + "/goal")["plan_mode"]
        assert request(origin, path + "/assistant/outbox")["items"][0]["message"] == "review soon"
        request(origin, path + "/plan", {"enabled": False})
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            items = request(origin, path + "/assistant")["items"]
            if any(row["status"] == "completed" for row in items):
                break
            time.sleep(0.1)
        else:
            raise AssertionError("restored reminder did not complete")
        message = request(origin, path + "/messages", {"message": "release check"})
        assert "release check" in message["final"], message["final"]
    print("13 owner routes, dry run, sandbox, SQLite restart and scheduled reminder passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="rust-extensions-") as temp:
        exercise(Path(sys.argv[1]).resolve(), Path(temp).resolve())
