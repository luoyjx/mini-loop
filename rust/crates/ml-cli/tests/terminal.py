"""Interrupt a real terminal prompt without entering a line or closing stdin."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
import pty
import select
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time


class Model(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        block = {"type": "tool_use", "id": "q", "name": "ask_user",
                 "input": {"question": "Which file?"}}
        message = {"content": [block], "stop_reason": "tool_use"}
        data = json.dumps({"message": message})
        body = (f"event: message_start\ndata: {data}\n\n"
                "event: message_stop\ndata: {}\n\n").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def interrupt(program, server, terminal):
    server.timeout = 10
    env = dict(PATH=os.defpath, HOME=os.getcwd(), MINILOOP_SANDBOX="off",
               MINILOOP_TRAJECTORIES="0",
               ANTHROPIC_BASE_URL=f"http://127.0.0.1:{server.server_port}")
    process = subprocess.Popen(
        [program, "--state", "terminal.db", "run", "ask"],
        stdin=terminal, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
    )
    try:
        server.handle_request()
        deadline = time.monotonic() + 10
        shown = b""
        while b"Which file?\n> " not in shown:
            ready = select.select([process.stderr], [], [], max(0, deadline - time.monotonic()))[0]
            assert ready, shown
            part = os.read(process.stderr.fileno(), 4096)
            assert part, shown
            shown += part
        process.send_signal(signal.SIGINT)
        out, err = process.communicate(timeout=10)
        assert not out and process.returncode == 130, (shown, out, err)
    finally:
        if process.poll() is None:
            process.kill()
        process.wait()
    with sqlite3.connect("terminal.db") as db:
        assert db.execute("SELECT lease_owner FROM sessions").fetchall() == [(None,)]
        assert db.execute("SELECT status FROM approvals").fetchall() == [("cancelled",)]


if __name__ == "__main__":
    binary = os.path.abspath(sys.argv[1])
    with tempfile.TemporaryDirectory() as root, HTTPServer(("127.0.0.1", 0), Model) as listener:
        os.chdir(root)
        master, slave = pty.openpty()
        try:
            interrupt(binary, listener, slave)
        finally:
            os.close(slave)
            os.close(master)
