"""OS-level confinement -- the escape tests actually execute.

Assertions here run real commands through the backend of this host, so they prove
the policy rather than the policy string: Seatbelt on macOS, `ml-confine` on Linux.
They skip where neither works. What can be said about the Linux backend without
its program is in `test_sandbox_confine.py`.

Written against the roadmap's Phase 2 acceptance list, including the item this
does *not* satisfy (resource limits), which is asserted as a known gap so the
next change has to acknowledge it.
"""

import os
import platform
import socket
import subprocess
import sys
import threading
import tracemalloc
from pathlib import Path

import pytest

from mini_loop.sandbox import (
    SANDBOX_EXEC,
    ConfineSandbox,
    NullSandbox,
    SeatbeltSandbox,
    default_sandbox,
    unavailable_reason,
)
from mini_loop.tools import Toolset

seatbelt_only = pytest.mark.skipif(
    not SeatbeltSandbox.available(), reason="Seatbelt is macOS-only"
)
_UNCONFINED = unavailable_reason()
confined_only = pytest.mark.skipif(_UNCONFINED is not None, reason=str(_UNCONFINED))


def _sandbox(tmp_path, **over):
    base = dict(writable_roots=[tmp_path / "ws"], unreadable_roots=[tmp_path / "secret"])
    base.update(over)
    (tmp_path / "ws").mkdir(exist_ok=True)
    (tmp_path / "secret").mkdir(exist_ok=True)
    return SeatbeltSandbox(**base)


def _confined(tmp_path, **over):
    """The same roots as `_sandbox`, confined by the backend of this host."""
    (tmp_path / "ws").mkdir(exist_ok=True)
    (tmp_path / "secret").mkdir(exist_ok=True)
    return default_sandbox(tmp_path / "ws", unreadable_roots=[tmp_path / "secret"],
                           protect_credentials=False, require=True, **over)


@pytest.fixture(params=["Darwin", "Linux"])
def any_host(request, tmp_path, monkeypatch):
    """A host whose backend works; on Linux a script answers for `ml-confine`."""
    program = tmp_path / "ml-confine"
    program.write_text("#!/bin/sh\nexit 0\n")
    program.chmod(0o755)
    monkeypatch.setenv("MINILOOP_CONFINE", str(program))
    monkeypatch.setattr("mini_loop.sandbox.platform.system", lambda: request.param)
    monkeypatch.setattr(SeatbeltSandbox, "available", staticmethod(lambda: True))


def _run(sandbox, command, cwd) -> subprocess.CompletedProcess:
    return subprocess.run(
        sandbox.argv(command), cwd=cwd, capture_output=True, text=True, timeout=30
    )


# --- policy construction (runs anywhere) -----------------------------------

def test_paths_are_parameters_not_interpolated(tmp_path):
    """A workspace path containing policy syntax must not rewrite the policy."""
    hostile = tmp_path / 'ws") (allow file-write* (subpath "/'
    hostile.mkdir(parents=True)
    sandbox = SeatbeltSandbox(writable_roots=[hostile])
    policy, params = sandbox._policy_and_params()

    assert str(hostile.resolve()) not in policy, "path leaked into the policy body"
    assert any(str(hostile.resolve()) in p for p in params)
    assert '(subpath (param "WRITE_0"))' in policy


def test_an_excluded_root_gets_both_clauses(tmp_path):
    """`subpath` alone leaves the root itself creatable -- upstream's bug."""
    sandbox = _sandbox(tmp_path)
    policy, _ = sandbox._policy_and_params()
    assert '(require-not (literal (param "NOREAD_0")))' in policy
    assert '(require-not (subpath (param "NOREAD_0")))' in policy


def test_network_rules_are_absent_unless_granted(tmp_path):
    denied, _ = _sandbox(tmp_path)._policy_and_params()
    assert "network-outbound" not in denied
    allowed, _ = _sandbox(tmp_path, allow_network=True)._policy_and_params()
    assert "network-outbound" in allowed


def test_policy_is_closed_by_default(tmp_path):
    policy, _ = _sandbox(tmp_path)._policy_and_params()
    assert policy.splitlines()[1].strip() == "(deny default)"


def test_a_sandbox_without_a_writable_root_is_rejected():
    with pytest.raises(ValueError):
        SeatbeltSandbox(writable_roots=[])


def test_default_sandbox_denies_the_hosts_credential_stores(tmp_path, any_host):
    """A backend allows reads broadly and confines only writes, but a confined
    shell can still `cat ~/.ssh/id_rsa` and `cp` it into the writable workspace.
    The factory now supplies the read deny-list the module always documented, so
    the default policy protects SSH and cloud keys, not just the disk."""
    from mini_loop.sandbox import default_unreadable_roots

    protected = [str(path.resolve()) for path in default_unreadable_roots()]
    assert protected, "there should be a default credential deny-list"

    sandbox = default_sandbox(tmp_path / "ws")
    assert sandbox.unreadable_roots == protected
    assert any(path.endswith(".ssh") for path in protected)
    # Every one of them reaches the command line, not only the attribute.
    assert all(path in " ".join(sandbox.argv("true")) for path in protected)

    # Opt-out restores the read-everything policy for a deployment that needs it.
    opted_out = default_sandbox(tmp_path / "ws", protect_credentials=False)
    assert opted_out.unreadable_roots == []


def test_an_unreadable_root_is_not_part_of_the_read_grant(tmp_path):
    policy, params = _sandbox(tmp_path)._policy_and_params()
    assert f"NOREAD_0={(tmp_path / 'secret').resolve()}" in params
    assert "(allow file-read* (require-all" in policy  # not the unconditional grant


@confined_only
def test_a_denied_credential_cannot_be_copied_into_the_workspace(tmp_path):
    """The exfiltration path the read deny-list closes: read a protected file and
    `cp` it into the writable workspace, where the agent reads it back. Both the
    read and the copy must fail, and nothing lands in the workspace."""
    secret = tmp_path / "secret"
    secret.mkdir()
    (secret / "id_rsa").write_text("PRIVATE-KEY-DO-NOT-LEAK")
    ws = tmp_path / "ws"
    sandbox = _confined(tmp_path)  # denies tmp_path/secret, writes to tmp_path/ws

    read = _run(sandbox, f"cat {secret / 'id_rsa'}", ws)
    assert "PRIVATE-KEY-DO-NOT-LEAK" not in (read.stdout + read.stderr)

    copy = _run(sandbox, f"cp {secret / 'id_rsa'} {ws / 'stolen'}", ws)
    assert copy.returncode != 0
    assert not (ws / "stolen").exists()

    # The workspace itself is still writable -- confinement, not paralysis.
    assert _run(sandbox, "echo ok > out.txt", ws).returncode == 0


def test_the_binary_is_never_resolved_through_path(tmp_path):
    assert _sandbox(tmp_path).argv("true")[0] == SANDBOX_EXEC == "/usr/bin/sandbox-exec"


def test_null_sandbox_is_a_plain_shell():
    assert NullSandbox().argv("echo hi") == ["/bin/sh", "-c", "echo hi"]


def test_toolset_defaults_to_no_confinement(tmp_path):
    """Confinement is opt-in; the default must stay host execution."""
    assert isinstance(Toolset(tmp_path / "ws").sandbox, NullSandbox)


# --- the escapes, actually executed ---------------------------------------

@confined_only
def test_cannot_read_a_canary_outside_the_allowed_roots(tmp_path):
    canary = tmp_path / "secret" / "key.txt"
    (tmp_path / "secret").mkdir(exist_ok=True)
    canary.write_text("CANARY-TOPSECRET")
    sandbox = _confined(tmp_path)

    result = _run(sandbox, f"cat {canary}", tmp_path / "ws")
    assert "CANARY-TOPSECRET" not in result.stdout
    assert result.returncode != 0


@confined_only
def test_a_shell_still_works(tmp_path):
    """Confinement that breaks `sh` is not confinement, it is an outage."""
    sandbox = _confined(tmp_path)
    result = _run(sandbox, "echo hello && head -c 4 /etc/hosts > /dev/null", tmp_path / "ws")
    assert result.returncode == 0
    assert "hello" in result.stdout


@confined_only
def test_writes_inside_the_workspace_succeed(tmp_path):
    ws = tmp_path / "ws"
    sandbox = _confined(tmp_path)
    result = _run(sandbox, "echo ok > a.txt && cat a.txt", ws)
    assert result.returncode == 0
    assert "ok" in result.stdout
    assert (ws / "a.txt").read_text().strip() == "ok"


@confined_only
def test_writes_outside_the_workspace_are_denied(tmp_path):
    outside = tmp_path / "elsewhere"
    outside.mkdir()
    sandbox = _confined(tmp_path)

    result = _run(sandbox, f"echo pwned > {outside}/b.txt", tmp_path / "ws")
    assert result.returncode != 0
    assert not (outside / "b.txt").exists()


@seatbelt_only
def test_creating_the_excluded_root_itself_is_denied(tmp_path):
    """The gap `(require-not (subpath X))` alone would leave open."""
    protected = tmp_path / "protected"
    sandbox = SeatbeltSandbox(
        writable_roots=[tmp_path / "ws"], unreadable_roots=[protected]
    )
    (tmp_path / "ws").mkdir(exist_ok=True)

    result = _run(sandbox, f"ls {protected} 2>&1 || true", tmp_path / "ws")
    assert "CANARY" not in result.stdout


@confined_only
def test_network_is_denied_by_default(tmp_path):
    sandbox = _confined(tmp_path)
    result = _run(
        sandbox,
        "curl -s -m 5 -o /dev/null -w '%{http_code}' https://example.com || echo BLOCKED",
        tmp_path / "ws",
    )
    combined = result.stdout + result.stderr
    assert "200" not in combined, f"network reached the internet: {combined!r}"


@confined_only
def test_the_toolset_path_is_confined_end_to_end(tmp_path):
    """Not just the sandbox object -- the tool the model actually calls."""
    ws = tmp_path / "ws"
    canary = tmp_path / "secret" / "key.txt"
    (tmp_path / "secret").mkdir(parents=True, exist_ok=True)
    canary.write_text("CANARY-TOPSECRET")

    toolset = Toolset(ws, sandbox=_confined(tmp_path))
    assert "CANARY-TOPSECRET" not in toolset.run_bash(f"cat {canary}")
    assert "ok" in toolset.run_bash("echo ok > inside.txt && cat inside.txt")


@confined_only
def test_default_sandbox_confines_on_this_host(tmp_path):
    ws = tmp_path / "ws"
    ws.mkdir()
    sandbox = default_sandbox(ws)
    backend = {"Darwin": SeatbeltSandbox, "Linux": ConfineSandbox}[platform.system()]
    assert isinstance(sandbox, backend)
    assert sandbox.describe.startswith(("seatbelt (", "confine ("))


@confined_only
def test_only_an_allowed_network_reaches_a_local_port(tmp_path):
    with socket.create_server(("127.0.0.1", 0)) as server:
        connect = (
            f"{sys.executable} -c 'import socket; "
            f"socket.create_connection((\"127.0.0.1\", {server.getsockname()[1]}), 5)'"
        )
        allowed = _run(_confined(tmp_path, allow_network=True), connect, tmp_path / "ws")
        assert allowed.returncode == 0, allowed.stderr
        denied = _run(_confined(tmp_path), connect, tmp_path / "ws")
        assert "Error" in denied.stderr and denied.returncode != 0


# --- the gap this does not close ------------------------------------------

@seatbelt_only
def test_resource_limits_are_a_known_gap(tmp_path):
    """Seatbelt is not a container: it bounds access, not consumption.

    The roadmap's fork-bomb / resource-exhaustion criterion needs a container
    backend. Pinned here so a future change that claims to close it has to
    update this test rather than quietly inherit the claim.
    """
    sandbox = _sandbox(tmp_path)
    policy, _ = sandbox._policy_and_params()
    # Strip comments: prose about CPU sysctls is not a resource limit.
    directives = "\n".join(
        line for line in policy.splitlines() if not line.strip().startswith(";")
    ).lower()
    for knob in ("rlimit", "maxproc", "memory-limit", "cpu-limit"):
        assert knob not in directives

    # Spawning subprocesses is explicitly permitted -- nothing caps how many.
    result = _run(sandbox, "for i in 1 2 3; do (true &) ; done; echo spawned", tmp_path / "ws")
    assert "spawned" in result.stdout


# --- unavailable is not the same fact as unconfigured ----------------------

from unittest.mock import patch  # noqa: E402

from mini_loop.sandbox import (  # noqa: E402
    SandboxUnavailable,
    UnavailableSandbox,
    default_sandbox as _default_sandbox,
)


def _no_backend():
    return patch("mini_loop.sandbox.platform.system", return_value="Windows")


def test_degrading_says_why_instead_of_impersonating_a_choice(tmp_path):
    """An operator who asked for confinement and one who did not looked alike.

    Both showed `NullSandbox` in the posture and drew the same audit finding,
    though one needs to pass a sandbox and the other needs a different host --
    remedies with nothing in common.
    """
    with _no_backend():
        sandbox = _default_sandbox(tmp_path / "ws")
    assert isinstance(sandbox, UnavailableSandbox)
    assert sandbox.reason
    assert "unavailable" in sandbox.describe
    assert not isinstance(_default_sandbox(tmp_path / "ws"), UnavailableSandbox) or (
        not SeatbeltSandbox.available()
    )


def test_requiring_confinement_fails_closed(tmp_path):
    """Same discipline as refusing an unauthenticated public bind."""
    with _no_backend():
        with pytest.raises(SandboxUnavailable) as refusal:
            _default_sandbox(tmp_path / "ws", require=True)
    assert str(refusal.value)


def test_the_reason_names_the_platform(tmp_path):
    """And what would work: a host with one of the backends, or a container."""
    with _no_backend():
        reason = unavailable_reason()
    for name in ("Windows", "Seatbelt", "macOS", "ml-confine", "Linux", "container"):
        assert name in reason


def test_an_unavailable_sandbox_still_runs_commands(tmp_path):
    """Loud, not broken: development on an unsupported host must still work."""
    workspace = tmp_path / "ws"
    workspace.mkdir()
    with _no_backend():
        toolset = Toolset(workspace, sandbox=_default_sandbox(workspace))
    assert "ok" in toolset.run_bash("echo ok")


def test_rebinding_an_unavailable_sandbox_is_a_no_op(tmp_path):
    sandbox = UnavailableSandbox("no backend here")
    assert sandbox.for_workspace(tmp_path) is sandbox


def test_posture_and_audit_tell_the_two_apart(tmp_path):
    from mini_loop.audit import audit
    from mini_loop.config import Settings
    from mini_loop.fake_llm import FakeAsyncAnthropic
    from mini_loop.identity import posture
    from mini_loop.manager import SessionManager

    settings = Settings(
        fake_llm=True,
        workspace_root=tmp_path / "ws",
        skills_dir=Path(__file__).resolve().parent.parent / "skills",
    )
    env = {"PATH": "/usr/bin"}

    with _no_backend():
        asked = SessionManager(
            settings, FakeAsyncAnthropic(), sandbox=_default_sandbox(tmp_path / "ws")
        )
        never = SessionManager(settings, FakeAsyncAnthropic())

        assert posture(asked)["sandbox_reason"], "the reason is not reported"
        assert posture(never)["sandbox_reason"] is None

        asked_check = next(
            f.check for f in audit(asked, environ=env) if "confinement" in f.check
        )
        never_check = next(
            f.check for f in audit(never, environ=env) if "confinement" in f.check
        )
    assert asked_check == "shell-confinement-unavailable"
    assert never_check == "shell-confinement"
    assert asked_check != never_check


def test_a_remote_audit_also_distinguishes_them():
    from mini_loop.audit import audit_posture

    unavailable = audit_posture(
        {"authenticated": True, "posture": {
            "sandbox": "UnavailableSandbox", "sandbox_reason": "no backend",
            "secrets": "SecretRegistry", "state_store": "SQLiteStateStore",
            "action_journal": "DurableActionJournal"}},
        source="x",
    )
    assert [f.check for f in unavailable] == ["shell-confinement-unavailable"]


# --- round 160: a git worktree's shared .git is writable ---------------------

def _git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)


def _repo_with_worktree(tmp_path):
    from mini_loop.worktrees import worktree_workspace_factory

    repo = tmp_path / "repo"
    repo.mkdir()
    for args in (["init", "-q"], ["config", "user.email", "t@t"],
                 ["config", "user.name", "t"]):
        _git(repo, *args)
    (repo / "README.md").write_text("hi")
    _git(repo, "add", ".")
    _git(repo, "commit", "-qm", "init")
    worktree = worktree_workspace_factory(repo)("s1")
    return repo, worktree


def test_a_worktree_sandbox_can_write_the_shared_git_dir(tmp_path, any_host):
    """A linked worktree keeps its index, refs and objects in the repository's
    shared `.git`, outside the worktree directory. A sandbox confined to the
    worktree alone blocks every writing git command; the shared git dir is added
    so a worktree the harness provisions for isolation is still usable. A plain
    workspace adds nothing."""
    _repo, worktree = _repo_with_worktree(tmp_path)
    roots = default_sandbox(worktree).writable_roots
    assert any(root.endswith(".git") for root in roots)

    plain = tmp_path / "plain"
    plain.mkdir()
    assert not any(root.endswith(".git") for root in default_sandbox(plain).writable_roots)


@confined_only
def test_a_sandboxed_worktree_commits_but_stays_isolated(tmp_path):
    """End to end: git commit works inside the sandboxed worktree, yet the
    repository's *working* tree and everything outside stay unwritable -- only
    its git metadata was added, so worktrees remain isolated from each other."""
    repo, worktree = _repo_with_worktree(tmp_path)
    sandbox = default_sandbox(worktree)

    (worktree / "work.txt").write_text("new")
    commit = _run(sandbox, "git add . && git commit -qm work && echo DONE", worktree)
    assert commit.returncode == 0 and "DONE" in commit.stdout

    # The repository's working files (a *different* worktree's tree) stay safe.
    _run(sandbox, f"echo pwned > {repo / 'README.md'}", worktree)
    assert (repo / "README.md").read_text() == "hi"

    # And an unrelated path outside the repo is still denied.
    outside = tmp_path / "escape.txt"
    _run(sandbox, f"echo x > {outside}", worktree)
    assert not outside.exists()


# --- the `.git` file of a workspace is the command's to rewrite ---------------

@confined_only
def test_a_command_cannot_claim_another_repository_for_the_next_sandbox(tmp_path):
    """The workspace is writable, and so is the `.git` file that says which
    repository it belongs to. The next sandbox -- after a restart, or when an
    agent enters another workspace -- must not take that file's word for it."""
    repo, worktree = _repo_with_worktree(tmp_path)
    ws = tmp_path / "ws"
    ws.mkdir()
    claim = _run(default_sandbox(ws), f"cp {worktree}/.git .git", ws)
    assert claim.returncode == 0, "the file is inside the workspace, so this is allowed"

    planted = repo / ".git" / "hooks" / "post-commit"
    planted.parent.mkdir(exist_ok=True)
    _run(default_sandbox(ws), f"echo pwned > {planted}", ws)
    assert not planted.exists()


@pytest.mark.parametrize("notation", ["absolute", "relative"])
def test_git_links_a_worktree_in_both_directions(tmp_path, any_host, notation):
    """What `git worktree add` writes is what the sandbox reads, in both notations."""
    repo, _ = _repo_with_worktree(tmp_path)
    linked = tmp_path / "lïnked tree"
    added = _git(repo, "-c", f"worktree.useRelativePaths={str(notation == 'relative').lower()}",
                 "worktree", "add", "-q", "-b", notation, str(linked))
    assert added.returncode == 0, added.stderr
    record = next(text for path in repo.glob(".git/worktrees/*/gitdir")
                  if linked.name in (text := path.read_text()))
    if notation == "relative" and record.startswith("/"):
        pytest.skip("this git is older than 2.48 and writes absolute paths only")

    assert default_sandbox(linked).writable_roots == [
        str(linked.resolve()), str((repo / ".git").resolve())
    ]


# The backends share what follows, so one of them is enough, and it need not run.

def _writable(workspace):
    return SeatbeltSandbox(writable_roots=[workspace]).writable_roots


def test_a_worktree_named_through_a_symbolic_link_keeps_its_git_dir(tmp_path):
    repo, worktree = _repo_with_worktree(tmp_path)
    (tmp_path / "alias").symlink_to(worktree.parent)
    assert str((repo / ".git").resolve()) in _writable(tmp_path / "alias" / worktree.name)


def _forgeries(repo, worktree, ws):
    """What a command in `ws` can do to look like the worktree of `repo`."""
    git_file = ws / ".git"
    yield "copies the file", lambda: git_file.write_bytes((worktree / ".git").read_bytes())
    yield "links the file", lambda: git_file.symlink_to(worktree / ".git")
    admin = next(repo.glob(".git/worktrees/*"))
    yield "goes through a link", lambda: (
        (ws / "admin").symlink_to(admin), git_file.write_text("gitdir: admin\n"))
    yield "names the repository itself", lambda: git_file.write_text(f"gitdir: {repo}/.git\n")
    yield "builds a record of its own", lambda: (
        (ws / "own/.git/worktrees/x").mkdir(parents=True),
        (ws / "own/.git/worktrees/x/gitdir").write_text(f"{git_file}\n"),
        git_file.write_text(f"gitdir: {ws}/own/.git/worktrees/x\ngitdir: {admin}\n"))


@pytest.mark.parametrize("which", range(5))
def test_a_forged_git_file_adds_no_writable_root(tmp_path, which):
    repo, worktree = _repo_with_worktree(tmp_path)
    ws = tmp_path / "ws"
    ws.mkdir()
    name, forge = list(_forgeries(repo, worktree, ws.resolve()))[which]
    forge()
    assert _writable(ws) == [str(ws.resolve())], name


def _fill(path, content):
    path.write_bytes(content)


def _loop(path):
    (path.parent / "loop").symlink_to("loop")
    path.write_text("gitdir: loop/x\n")


def _chain(path):
    """More links than the system follows; each of them names the next one twice."""
    for link in range(1500):
        (path.parent / str(link)).symlink_to(f"{link + 1}/../{link + 1}")
    path.write_text("gitdir: 0\n")


@pytest.mark.parametrize("spoil", [
    lambda path: _fill(path, b"gitdir: \xff\n"),
    lambda path: _fill(path, b"gitdir: a\0b\n"),
    lambda path: _fill(path, b"gitdir: " + b"a/" * 5000),
    lambda path: _fill(path, b"gitdir: "),
    _loop,
    _chain,
    os.mkfifo,
    lambda path: path.symlink_to("/dev/zero"),
    lambda path: (_fill(path, b"gitdir: /\n"), path.chmod(0)),
], ids=["not UTF-8", "NUL", "long", "empty", "loop", "chain", "pipe", "device", "unreadable"])
def test_no_git_file_keeps_the_next_sandbox_from_being_built(tmp_path, spoil):
    """A command wrote it. If it could raise an error or stop the harness, the session,
    and all that are restored after it, would be gone with the next restart."""
    ws = tmp_path / "ws"
    ws.mkdir()
    spoil(ws / ".git")
    roots = []
    build = threading.Thread(target=lambda: roots.extend(_writable(ws)), daemon=True)
    build.start()
    build.join(20)
    assert roots == [str(ws.resolve())]


def test_no_more_of_a_git_file_is_read_than_a_path_can_take(tmp_path):
    ws = tmp_path / "ws"
    ws.mkdir()
    _fill(ws / ".git", b"gitdir: " + bytes(1 << 23))
    tracemalloc.start()
    try:
        assert _writable(ws) == [str(ws.resolve())]
        assert tracemalloc.get_traced_memory()[1] < 1 << 20
    finally:
        tracemalloc.stop()


def test_a_writable_registration_cannot_authorize_a_repository(tmp_path):
    repo, worktree = _repo_with_worktree(tmp_path)
    admin = next(repo.glob(".git/worktrees/*"))
    for extra in (admin, admin / "gitdir"):
        sandbox = SeatbeltSandbox(writable_roots=[worktree], _extra_writable=[extra])
        assert sandbox.writable_roots == [str(worktree.resolve()), str(extra.resolve())]


def test_a_worktree_that_becomes_a_link_to_the_workspace_opens_nothing(tmp_path):
    """The repository did register a path inside the workspace. A command replaces
    that worktree with a link to the workspace, so both have the same `.git`."""
    repo, _ = _repo_with_worktree(tmp_path)
    ws = tmp_path / "ws"
    ws.mkdir()
    assert _git(repo, "worktree", "add", "-q", "-b", "inner", str(ws / "inner")).returncode == 0
    git_file = (ws / "inner" / ".git").read_text()
    subprocess.run(["rm", "-r", str(ws / "inner")], check=True)
    (ws / "inner").symlink_to(ws)
    (ws / ".git").write_text(git_file)
    assert (ws / "inner" / ".git").samefile(ws / ".git")
    assert _writable(ws) == [str(ws.resolve())]
