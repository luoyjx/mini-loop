"""The Linux backend without its program: a script stands in for `ml-confine`.

What `ml-confine` itself does with a command is not shown here. The executed tests
in `test_sandbox.py` run through it on a Linux host that has it.
"""

import json
import os
import select

import pytest

from mini_loop import sandbox as module
from mini_loop.sandbox import (
    ConfineSandbox,
    SandboxUnavailable,
    UnavailableSandbox,
    default_sandbox,
    unavailable_reason,
)
from mini_loop.tools import Toolset

#: Accepts only the documented command lines, notes the policy, and runs the command.
STAND_IN = """
[ "$*" = --check ] && exit 0
if [ $# != 6 ] || [ "$1 $3 $4 $5" != "--policy -- /bin/sh -c" ]; then
    echo "ml-confine: unexpected arguments" >&2
    exit 2
fi
printf %s "$2" > "$0.policy"
shift 3
exec "$@"
"""


def _install(path, script):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"#!/bin/sh\n{script}\n")
    path.chmod(0o755)
    return path


@pytest.fixture
def ws(tmp_path):
    (tmp_path / "ws").mkdir()
    return tmp_path / "ws"


@pytest.fixture
def place(tmp_path, monkeypatch):
    """Where a Linux host without `ml-confine` would have it."""
    place = tmp_path / "host" / "ml-confine"
    monkeypatch.setattr(module.platform, "system", lambda: "Linux")
    monkeypatch.setattr(module, "CONFINE_PROGRAMS", (str(place),))
    monkeypatch.delenv("MINILOOP_CONFINE", raising=False)
    return place


# --- running commands -------------------------------------------------------

def test_the_tool_runs_its_commands_through_the_program(ws, place):
    _install(place, STAND_IN)
    toolset = Toolset(ws, sandbox=default_sandbox(
        ws, unreadable_roots=[ws.parent / "sécret"], protect_credentials=False))

    assert toolset.run_bash("""printf '%s|' "a  b" '$HOME'; pwd""") == f"a  b|$HOME|{ws.resolve()}"
    root = ws.parent.resolve()
    assert (root / "host/ml-confine.policy").read_text() == (
        f'{{"version":1,"writable_roots":["{root}/ws"],'
        f'"unreadable_roots":["{root}/sécret"],"allow_network":false}}'
    )


@pytest.mark.parametrize("failure", ["refuses", "is gone"])
def test_a_command_does_not_run_without_the_program(ws, place, failure):
    _install(place, STAND_IN)
    toolset = Toolset(ws, sandbox=default_sandbox(ws))
    if failure == "refuses":
        _install(place, "echo 'ml-confine: no user namespaces' >&2; exit 3")
    else:
        place.unlink()
    said = toolset.run_bash("touch proof")
    assert "no user namespaces" in said or "No such file" in said
    assert not (ws / "proof").exists()


# --- finding the program and asking whether it works ------------------------

@pytest.mark.parametrize("script,said", [
    ("echo 'ml-confine: bwrap is not installed' >&2; exit 3",
     "cannot confine commands on this host: bwrap is not installed"),
    ("exit 3", "exit status 3"),
    ("kill -9 $$", "exit status -9"),
    ("printf 'first\\n  second \\377\\n' >&2; exit 1", "first second \ufffd"),
])
def test_a_program_that_does_not_confine_is_not_a_backend(ws, place, script, said):
    _install(place, script)
    assert unavailable_reason().endswith(said)
    sandbox = default_sandbox(ws)
    assert isinstance(sandbox, UnavailableSandbox)
    assert sandbox.reason == unavailable_reason()
    with pytest.raises(SandboxUnavailable, match="ml-confine"):
        default_sandbox(ws, require=True)


@pytest.mark.parametrize("spoil", [
    lambda place: place.chmod(0o644),
    lambda place: place.write_text("#!/nowhere/interpreter\n"),
])
def test_a_program_that_cannot_be_started_is_not_a_backend(ws, place, spoil):
    spoil(_install(place, "exit 0"))
    assert "cannot be started" in unavailable_reason()
    assert isinstance(default_sandbox(ws), UnavailableSandbox)


def test_a_noisy_check_cannot_fill_memory_or_report_success(place):
    _install(place, "head -c 10001 /dev/zero >&2; exit 0")
    assert unavailable_reason().endswith("--check exceeded 10000 bytes of diagnostics")


@pytest.mark.parametrize("finish", ["wait", "exit 0"])
def test_a_check_that_hangs_is_ended_with_everything_it_started(tmp_path, place, monkeypatch, finish):
    held = tmp_path / "held"
    os.mkfifo(held)
    reader = os.open(held, os.O_RDONLY | os.O_NONBLOCK)
    # Both the program and its child keep the pipe open for as long as they live.
    _install(place, f"exec 9>'{held}'; (echo started >&9; exec sleep 600) & {finish}")

    check = module._check_diagnostics

    def hurried(process, timeout):
        """The limit is over as soon as the program runs."""
        assert timeout == 10
        select.select([reader], [], [], 30)
        return check(process, 0)

    monkeypatch.setattr(module, "_check_diagnostics", hurried)
    try:
        assert unavailable_reason().endswith("--check did not finish within 10 seconds")
        assert os.read(reader, 100) == b"started\n"
        ended, _, _ = select.select([reader], [], [], 30)
        assert ended and os.read(reader, 1) == b"", "something outlived the check"
    finally:
        os.close(reader)


def test_an_interrupted_check_leaves_no_process(place, monkeypatch):
    _install(place, "exec sleep 600")
    started = []

    def interrupted(process, timeout):
        started.append(process)
        raise KeyboardInterrupt

    monkeypatch.setattr(module, "_check_diagnostics", interrupted)
    with pytest.raises(KeyboardInterrupt):
        unavailable_reason()
    assert started[0].returncode == -9


def test_the_program_is_not_looked_up_on_the_path(tmp_path, place, monkeypatch):
    elsewhere = _install(tmp_path / "bin" / "ml-confine", "exit 0")
    monkeypatch.setenv("PATH", f"{elsewhere.parent}:{os.environ['PATH']}")
    assert f"is not at {place}" in unavailable_reason()
    monkeypatch.setenv("MINILOOP_CONFINE", "ml-confine")
    assert "must be an absolute path" in unavailable_reason()
    monkeypatch.setenv("MINILOOP_CONFINE", str(elsewhere))
    assert unavailable_reason() is None


def test_the_check_gets_none_of_the_harness_credentials(place, monkeypatch):
    monkeypatch.setenv("SOME_API_KEY", "not for the program")
    _install(place, "env > \"$0.env\"")
    assert unavailable_reason() is None
    given = place.with_name("ml-confine.env").read_text()
    assert "PATH=" in given and "SOME_API_KEY" not in given


# --- what the program must not depend on ------------------------------------

def test_a_command_cannot_replace_what_confines_the_next_one(tmp_path, ws):
    """The program, a link to it, or a link on the way to it: whatever the
    workspace holds, a command can exchange."""
    program = _install(tmp_path / "opt" / "ml-confine", STAND_IN)
    (tmp_path / "alias").symlink_to(tmp_path)
    (ws / "ml-confine").symlink_to(program)
    (tmp_path / "outer").symlink_to(_install(ws / "build" / "ml-confine", STAND_IN))
    for inside in (ws / "ml-confine", ws / "build" / "ml-confine", tmp_path / "outer",
                   tmp_path / "alias" / "ws" / "ml-confine", f"{ws}/../ws/ml-confine"):
        with pytest.raises(SandboxUnavailable, match="inside a writable root"):
            ConfineSandbox(program=inside, writable_roots=[ws])

    # This link leads through the workspace, but it is followed only once.
    (tmp_path / "far").symlink_to(ws / "ml-confine")
    sandbox = ConfineSandbox(program=tmp_path / "far", writable_roots=[ws])
    (ws / "ml-confine").unlink()
    (ws / "ml-confine").symlink_to(ws / "build" / "ml-confine")
    assert sandbox.argv("true")[0] == str(program.resolve())
    assert sandbox.for_workspace(tmp_path / "other").argv("true")[0] == str(program.resolve())


def test_a_program_in_the_workspace_is_not_run_even_for_the_check(ws, place, monkeypatch):
    program = _install(ws / "ml-confine", 'touch "$0.ran"')
    monkeypatch.setenv("MINILOOP_CONFINE", str(program))
    assert "inside a writable root" in default_sandbox(ws).reason
    with pytest.raises(SandboxUnavailable):
        default_sandbox(ws, require=True)
    assert not (ws / "ml-confine.ran").exists()


def test_a_workspace_that_holds_the_program_cannot_be_entered(tmp_path, ws):
    program = _install(tmp_path / "opt" / "ml-confine", STAND_IN)
    sandbox = ConfineSandbox(program=program, writable_roots=[ws])
    with pytest.raises(SandboxUnavailable, match="inside a writable root"):
        sandbox.for_workspace(tmp_path)


def test_a_path_that_json_cannot_carry_is_refused(ws, place):
    """Replacing what is not UTF-8 would confine the command to another directory."""
    _install(place, STAND_IN)
    odd = os.fsdecode(os.fsencode(ws) + b"/\xff")
    for roots in (dict(writable_roots=[odd]),
                  dict(writable_roots=[ws], unreadable_roots=[odd])):
        with pytest.raises(ValueError, match="not UTF-8"):
            ConfineSandbox(program=place, **roots)
    with pytest.raises(ValueError, match="not UTF-8"):
        default_sandbox(odd)


def test_every_path_survives_the_way_through_json(tmp_path):
    names = ['quote"', "back\\slash", "new\nline", "tab\t", "\x01\x1f\x7f", "ünï", "\u2028", "🜂", "{}"]
    sandbox = ConfineSandbox(program=tmp_path / "ml-confine", allow_network=True,
                             writable_roots=[tmp_path / "w" / name for name in names],
                             unreadable_roots=[tmp_path / "r" / name for name in names])
    policy = sandbox.argv("true")[2]
    assert json.loads(policy) == {
        "version": 1,
        "writable_roots": [str((tmp_path / "w").resolve() / name) for name in names],
        "unreadable_roots": [str((tmp_path / "r").resolve() / name) for name in names],
        "allow_network": True,
    }
    assert "\n" not in policy
