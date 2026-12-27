"""Exercise the compiled client, SSE, tool dispatch and resume over local HTTP."""

from contextlib import closing
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import threading


def reply(index):
    def event(kind, **fields):
        data = json.dumps(dict(type=kind, **fields), ensure_ascii=False)
        return f"event: {kind}\ndata: {data}\n\n".encode()

    yield event("message_start", message=dict(
        id=f"msg_local_{index}", type="message", model="loopback", role="assistant",
        content=[], usage=dict(input_tokens=38, output_tokens=1),
    ))
    if index == 0:
        block = dict(type="tool_use", name="read_file", id="toolu_note", input={})
        pieces = [dict(type="input_json_delta", partial_json=p)
                  for p in ('{"path":', '"note.txt"}')]
    else:
        block = dict(type="text", text="")
        pieces = [dict(type="text_delta", text=t)
                  for t in ("已读取" if index == 1 else "已恢复", "。")]
    yield event("content_block_start", index=0, content_block=block)
    for delta in pieces:
        yield event("content_block_delta", index=0, delta=delta)
    yield event("content_block_stop", index=0)
    yield event("message_delta", delta=dict(stop_reason="tool_use" if index == 0 else "end_turn"),
                usage=dict(output_tokens=12))
    yield event("message_stop")


class Endpoint(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path != "/v1/messages" or self.headers.get("x-api-key") != "loopback-only":
            self.send_error(400)
            return
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        index = len(self.server.requests)
        self.server.requests.append(body)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for frame in reply(index):
            self.wfile.write(frame)


def exercise(binary, root, server):
    env = dict(PATH=os.defpath, HOME=str(root), MODEL_ID="loopback",
               ANTHROPIC_BASE_URL=f"http://127.0.0.1:{server.server_port}",
               ANTHROPIC_API_KEY="loopback-only", MINILOOP_SANDBOX="off",
               MINILOOP_TRAJECTORIES="0")
    workspace = root / "workspace"
    workspace.mkdir()
    (workspace / "note.txt").write_text("local-evidence-725", encoding="utf8")
    database = root / "state.db"

    def run(*args):
        result = subprocess.run(
            [binary, "--state", database, "run", *args], cwd=root, env=env, timeout=30,
            stdin=subprocess.DEVNULL, capture_output=True, text=True,
        )
        assert result.returncode == 0, result.stderr
        assert "loopback-only" not in result.stderr + result.stdout
        return result.stdout

    assert "已读取。" in run("--workspace", workspace, "read note.txt")
    with closing(sqlite3.connect(database)) as store:
        [(session,)] = store.execute("SELECT session_id FROM sessions")
        assert "已恢复。" in run("--session", session, "continue")
        assert store.execute("SELECT run_count, lease_owner FROM sessions").fetchall() == [(2, None)]
        assert store.execute("SELECT tool_name, status FROM actions").fetchall() == [
            ("read_file", "completed")
        ]
        transcript = store.execute("SELECT payload FROM messages ORDER BY ordinal").fetchall()
        assert len(transcript) == 6
        assert all("<context_data>" not in row[0] for row in transcript)
    first, second, resumed = server.requests
    assert all(r["model"] == "loopback" and r["stream"] is True for r in server.requests)
    assert "read_file" in {t["name"] for t in first["tools"]}
    [result] = second["messages"][-1]["content"]
    assert result["tool_use_id"] == "toolu_note" and "local-evidence-725" in result["content"]
    # The skill index is a transient reference, separate from the five
    # conversational messages on resume. It must never accumulate on replay.
    for request, count in zip(server.requests, (1, 3, 5), strict=True):
        reference, *history = request["messages"]
        assert reference["role"] == "user"
        assert "<context_data>" in str(reference) and "code_review" in str(reference)
        assert len(history) == count
        assert "<context_data>" not in str(history)
    assert "已读取。" in json.dumps(resumed["messages"][-2], ensure_ascii=False)
    print("HTTP loopback passed with 3 requests, 2 turns and 1 read_file action")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp, HTTPServer(("127.0.0.1", 0), Endpoint) as server:
        server.requests = []
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            exercise(Path(sys.argv[1]).resolve(), Path(temp).resolve(), server)
        finally:
            server.shutdown()
            thread.join()
