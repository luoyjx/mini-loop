"""OS-level confinement for shell commands.

`run_bash` sets `cwd` to the session workspace, but `shell=True` means the model
can `cd /` and read or write anything the host user can. The README has always
said as much -- "still require normal OS-level isolation if untrusted users can
submit prompts" -- and this module is that isolation: `SeatbeltSandbox` on
macOS, `ConfineSandbox` on Linux.

The Seatbelt policy is modelled on the OpenAI Codex CLI sandbox
(``codex-rs/sandboxing/src/seatbelt_base_policy.sbpl`` and ``seatbelt.rs``),
whose shape encodes several non-obvious decisions:

* **Deny by default, then allow.** The base policy opens with ``(deny default)``
  and re-grants only what a shell needs to function.
* **Reads are broad, writes are narrow.** Codex allows ``file-read*`` globally
  unless told otherwise, because a process that cannot read ``/bin/sh`` or the
  dynamic linker is not a shell. Confinement lives on the *write* side, plus an
  explicit read deny-list for the paths that actually matter.
* **Paths are parameters, never string interpolation.** Roots are passed to
  ``sandbox-exec`` as ``-D KEY=VALUE`` and referenced as ``(param "KEY")``, so a
  workspace path containing policy syntax cannot rewrite the policy.
* **An excluded path needs two clauses.** ``(require-not (subpath X))`` alone
  leaves a gap: it does not cover creating ``X`` itself. Codex pairs it with
  ``(require-not (literal X))``; the comment upstream cites ``mkdir .codex``.
* **Network is additive.** Denied unless network rules are appended, which is
  why the upstream policy lives in a second file.
* **The binary path is hardcoded.** ``/usr/bin/sandbox-exec``, never resolved
  through ``PATH``.

On Linux the program ``ml-confine`` of this repository enforces the same roots.
It receives them as JSON, and this module only writes its command line and finds
out whether it works on this host.

**What this does not do.** Neither backend is a container: there are no CPU,
memory, PID or wall-clock limits, so they do not stop a fork bomb -- the
roadmap's resource-exhaustion criterion needs `DockerWorkspace`, not this. They
confine one process tree on one machine. `NullSandbox` remains the default and
is trusted-callers-only.
"""

from __future__ import annotations

import json
import os
import platform
import selectors
import shlex
import signal
import stat
import subprocess
import time
from collections.abc import Callable, Iterable, Sequence
from contextlib import suppress
from functools import partial
from pathlib import Path
from typing import Any, Protocol

__all__ = [
    "SANDBOX_EXEC",
    "Sandbox",
    "NullSandbox",
    "UnavailableSandbox",
    "SandboxUnavailable",
    "SeatbeltSandbox",
    "ConfineSandbox",
    "default_sandbox",
    "default_unreadable_roots",
]

# Hardcoded, never resolved through PATH.
SANDBOX_EXEC = "/usr/bin/sandbox-exec"
#: Where `ml-confine` is looked for, in this order, unless `MINILOOP_CONFINE`
#: names it. Not resolved through PATH either.
CONFINE_PROGRAMS = ("/usr/local/bin/ml-confine", "/usr/bin/ml-confine")
_CONFINE_CHECK_SECONDS = 10
_CONFINE_CHECK_BYTES = 10_000
_SHELL = "/bin/sh"
#: More than the longest path that a system opens.
_GIT_LINK_BYTES = 8192

# Re-granted after `(deny default)` so a shell can still start, read system
# libraries, and report a sane machine. Trimmed from the upstream base policy to
# what a POSIX shell and common build tooling touch.
_BASE_POLICY = """(version 1)
(deny default)

; child processes inherit this policy
(allow process-exec)
(allow process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))

; a process that cannot write /dev/null cannot redirect output
(allow file-write-data
  (require-all
    (path "/dev/null")
    (vnode-type CHARACTER-DEVICE)))

; machine facts: without these, tooling that probes the CPU or hostname fails
(allow sysctl-read)
(allow mach-lookup)
(allow ipc-posix-sem)
(allow user-preference-read)

; interactive tools expect a tty
(allow pseudo-tty)
(allow file-read* file-write* file-ioctl (literal "/dev/ptmx"))
"""

# Appended only when network access is granted. Its absence is the denial.
_NETWORK_POLICY = """
(allow network-outbound)
(allow network-inbound)
(allow system-socket)
"""


class Sandbox(Protocol):
    """Turn a shell command into the argv that should actually be executed."""

    #: True when commands are genuinely confined by this backend. Declared
    #: rather than inferred from the class name, so a new backend has to answer
    #: the question rather than inherit an assumption.
    confined: bool

    def argv(self, command: str) -> list[str]: ...

    def for_workspace(self, workspace: Path | str) -> "Sandbox":
        """Return a sandbox bound to `workspace`.

        A sandbox that bakes in a workspace path goes silently wrong the moment
        the agent moves -- `Agent.enter_workspace` switches into a per-task
        worktree, and a stale writable root denies every write in the new one.
        Rebinding is therefore part of the protocol, not the caller's job.
        """
        ...

    @property
    def describe(self) -> str: ...


class NullSandbox:
    """Run on the host with no confinement. Trusted callers only."""

    confined = False

    def argv(self, command: str) -> list[str]:
        return [_SHELL, "-c", command]

    def for_workspace(self, workspace: Path | str) -> "NullSandbox":
        return self  # nothing is bound, so nothing needs rebinding

    @property
    def describe(self) -> str:
        return "none (host execution)"


class SandboxUnavailable(RuntimeError):
    """Confinement was asked for and cannot be provided; the text says why."""


class UnavailableSandbox(NullSandbox):
    """Inert, but says *why* -- which is a different fact from "not configured".

    An operator who wrote `sandbox=default_sandbox(ws)` and one who configured
    nothing were previously indistinguishable: both showed `NullSandbox` in the
    posture and drew the same audit finding, though their remedies have nothing
    in common. One needs to pass a sandbox; the other needs what the reason
    names, a different host or a container, and passing a sandbox will not help.
    """

    def __init__(self, reason: str) -> None:
        self.reason = reason

    def for_workspace(self, workspace: Path | str) -> "UnavailableSandbox":
        return self

    @property
    def describe(self) -> str:
        return f"unavailable: {self.reason}"


def _resolve(path: Path | str) -> str:
    return str(Path(path).expanduser().resolve())


def _worktree_git_dir(workspace: str) -> Path | None:
    """Where a repository keeps the state of the linked worktree in `workspace`.

    A linked worktree's ``.git`` is a file ``gitdir: <repo>/.git/worktrees/<name>``,
    and git writes the index, refs and objects under ``<repo>/.git`` -- outside
    the worktree directory. The main worktree's ``.git`` is a directory inside the
    workspace and needs nothing added.

    The file is part of the workspace, so a confined command can make it claim any
    repository. Git also keeps the opposite link, outside the workspace:
    ``<repo>/.git/worktrees/<name>/gitdir`` holds the path of the worktree's
    ``.git``. Only a repository that names this workspace there is believed.
    Everything else that the file may say means ``None``. It is never an error, or a
    command could keep the next session in its workspace from starting.
    """

    marker = os.path.join(workspace, ".git")
    try:
        link = _read_git_link(marker)
        if not link.startswith("gitdir: ") or link == "gitdir: ":
            return None
        named = os.path.join(workspace, link.removeprefix("gitdir: "))
        # `realpath` would follow any number of links; the system soon gives up.
        os.stat(named)
        gitdir = Path(os.path.realpath(named, strict=True))
        if gitdir.parts[-3:-1] != (".git", "worktrees"):
            return None
        # No backend can be given a path that is not text.
        str(gitdir).encode()
        worktree = _read_git_link(gitdir / "gitdir")
    except (OSError, ValueError):
        return None
    # Git writes the real path, or one relative to `gitdir`. Links in it are not
    # followed: a command could put one where a worktree of some other repository
    # used to be inside this workspace, and lead that path to its own `.git`.
    if not os.path.isabs(worktree):
        worktree = os.path.normpath(gitdir / worktree)
    if worktree == marker:
        return gitdir
    return None


def _read_git_link(path: Path | str) -> str:
    """The text of a file by which git links a worktree and its repository.

    A command may have put anything there: a pipe that keeps the reader waiting, a
    link to a device, a file of any size.
    """

    def open_quickly(path, flags):
        if not hasattr(os, "O_NOFOLLOW") or not hasattr(os, "O_NONBLOCK"):
            raise OSError("cannot safely open git links on this platform")
        return os.open(path, flags | os.O_NOFOLLOW | os.O_NONBLOCK)

    with open(path, "rb", opener=open_quickly) as file:
        if not stat.S_ISREG(os.fstat(file.fileno()).st_mode):
            raise OSError(f"{path} is not a file")
        data = file.read(_GIT_LINK_BYTES + 1)
        if len(data) > _GIT_LINK_BYTES:
            raise OSError("git link too long")
        return data.decode().rstrip("\r\n")


class _RootedSandbox:
    """What the confining backends share: how roots are resolved, bound and shown.

    A backend adds `confined`, `argv`, the `_label` that `describe` begins with,
    and `_with_roots`, which makes the same backend for other roots.
    """

    def __init__(
        self,
        *,
        writable_roots: Iterable[Path | str],
        unreadable_roots: Iterable[Path | str] = (),
        allow_network: bool = False,
        _extra_writable: Iterable[Path | str] = (),
    ) -> None:
        self.writable_roots = [_resolve(p) for p in writable_roots]
        self.unreadable_roots = [_resolve(p) for p in unreadable_roots]
        self.allow_network = allow_network
        # Roots that are not the workspace survive a rebind; the workspace root
        # is replaced by it.
        self._extra_writable = [_resolve(p) for p in _extra_writable]
        for extra in self._extra_writable:
            if extra not in self.writable_roots:
                self.writable_roots.append(extra)
        # A git worktree's index, refs and objects live in the repository's
        # shared `.git`, outside the worktree directory, so confining writes to
        # the worktree alone breaks every `git` command that writes -- commit,
        # add, checkout fail with `Operation not permitted` on
        # `.git/worktrees/<name>/index.lock`. The harness itself provisions a
        # worktree per session for isolation (`worktree_workspace_factory`), so
        # a sandbox that makes git unusable there confines the very layout it set
        # up. Allow the shared git dir; only the repository's git *metadata* is
        # added, never its working files, so worktrees stay isolated from each
        # other. Re-detected here rather than carried, so `for_workspace` -- which
        # rebuilds the sandbox on a worktree switch -- picks up the new one.
        #
        # What git keeps inside a writable root needs no root of its own, and it
        # proves nothing: the commands that are to be confined can write it.
        for root in list(self.writable_roots):
            gitdir = _worktree_git_dir(root)
            if gitdir is not None and not self._can_write(gitdir / "gitdir"):
                self.writable_roots.append(str(gitdir.parent.parent))
        if not self.writable_roots:
            raise ValueError(
                "a sandbox with no writable root cannot run a shell; pass the "
                "session workspace"
            )

    def _can_write(self, path: Path | str) -> bool:
        return any(Path(path).is_relative_to(root) for root in self.writable_roots)

    def for_workspace(self, workspace: Path | str) -> Sandbox:
        """Rebind the workspace root, keeping policy and any extra roots."""

        target = _resolve(workspace)
        if self.writable_roots == [target]:
            return self
        return self._with_roots(
            writable_roots=[target],
            unreadable_roots=self.unreadable_roots,
            allow_network=self.allow_network,
            _extra_writable=self._extra_writable,
        )

    @property
    def describe(self) -> str:
        net = "network allowed" if self.allow_network else "network denied"
        return (
            f"{self._label} (write: {', '.join(self.writable_roots)}; "
            f"no-read: {', '.join(self.unreadable_roots) or 'none'}; {net})"
        )

    def preview(self, command: str = "true") -> str:
        """Render the exact command line, for auditing a configuration."""

        return " ".join(shlex.quote(part) for part in self.argv(command))


class SeatbeltSandbox(_RootedSandbox):
    """macOS Seatbelt confinement via ``sandbox-exec``.

    Writes are confined to ``writable_roots``; reads are allowed everywhere
    except ``unreadable_roots``; network egress is denied unless
    ``allow_network`` is set.
    """

    confined = True
    _label = "seatbelt"

    def _with_roots(self, **roots: Any) -> Sandbox:
        return SeatbeltSandbox(**roots)

    # -- availability ------------------------------------------------------
    @staticmethod
    def available() -> bool:
        return platform.system() == "Darwin" and os.path.exists(SANDBOX_EXEC)

    # -- policy ------------------------------------------------------------
    def _policy_and_params(self) -> tuple[str, list[str]]:
        params: list[str] = []
        lines = [_BASE_POLICY]

        # Reads: broad, minus the explicitly protected roots.
        if self.unreadable_roots:
            clauses = []
            for index, root in enumerate(self.unreadable_roots):
                key = f"NOREAD_{index}"
                params.append(f"{key}={root}")
                # Both clauses: `subpath` alone does not cover the root itself.
                clauses.append(
                    f'(require-not (literal (param "{key}"))) '
                    f'(require-not (subpath (param "{key}")))'
                )
            lines.append(
                "; reads allowed except the protected roots\n"
                f"(allow file-read* (require-all {' '.join(clauses)} ))"
            )
        else:
            lines.append("; reads allowed\n(allow file-read*)")

        # Writes: only under the declared roots.
        write_clauses = []
        for index, root in enumerate(self.writable_roots):
            key = f"WRITE_{index}"
            params.append(f"{key}={root}")
            write_clauses.append(f'(subpath (param "{key}"))')
        lines.append(
            "; writes confined to the declared roots\n"
            f"(allow file-write* {' '.join(write_clauses)})"
        )

        if self.allow_network:
            lines.append(_NETWORK_POLICY)

        return "\n".join(lines), params

    def argv(self, command: str) -> list[str]:
        policy, params = self._policy_and_params()
        argv = [SANDBOX_EXEC, "-p", policy]
        for param in params:
            argv += ["-D", param]
        argv += [_SHELL, "-c", command]
        return argv


class ConfineSandbox(_RootedSandbox):
    """Linux confinement via ``ml-confine``, whose absolute path is ``program``.

    The other parameters are those of `SeatbeltSandbox`.
    """

    confined = True
    _label = "confine"

    def __init__(self, *, program: Path | str, **roots: Any) -> None:
        super().__init__(**roots)
        if not os.path.isabs(program):
            raise ValueError(
                f"ml-confine must be named by an absolute path, not {program}"
            )
        # What a command can replace, the program or a link that names it, decides
        # whether the next command is confined. Links are followed once, here.
        named = os.path.join(_resolve(os.path.dirname(program)), os.path.basename(program))
        self.program = _resolve(named)
        for path in (named, self.program):
            if self._can_write(path):
                raise SandboxUnavailable(
                    f"{path} is inside a writable root, where the commands it "
                    "confines could replace it"
                )
        try:
            self._policy().encode()
        except UnicodeEncodeError as exc:
            raise ValueError(
                "ml-confine cannot be given a root whose path is not UTF-8"
            ) from exc

    def _with_roots(self, **roots: Any) -> Sandbox:
        return ConfineSandbox(program=self.program, **roots)

    def _policy(self) -> str:
        return json.dumps(
            {
                "version": 1,
                "writable_roots": self.writable_roots,
                "unreadable_roots": self.unreadable_roots,
                "allow_network": self.allow_network,
            },
            ensure_ascii=False,
            separators=(",", ":"),
        )

    def argv(self, command: str) -> list[str]:
        return [self.program, "--policy", self._policy(), "--", _SHELL, "-c", command]


def _find_confine() -> str:
    """Where ``ml-confine`` is on this host, or `SandboxUnavailable`."""

    named = os.environ.get("MINILOOP_CONFINE")
    if named and not os.path.isabs(named):
        raise SandboxUnavailable(f"MINILOOP_CONFINE must be an absolute path, not {named}")
    places = (named,) if named else CONFINE_PROGRAMS
    for place in places:
        if os.path.isfile(place):
            return place
    raise SandboxUnavailable(
        f"ml-confine, which confines commands on Linux, is not at {' or '.join(places)}; "
        "install it, name its absolute path in MINILOOP_CONFINE, or use a container"
    )


def _check_diagnostics(process: subprocess.Popen, timeout: float) -> str:
    """Drain a bounded diagnostic before reaping the process group leader.

    A child holding stderr open after the leader exits is still subject to the
    same deadline. Until we reap the leader its group can safely be stopped.
    """

    deadline = time.monotonic() + timeout
    data = bytearray()
    with selectors.DefaultSelector() as ready:
        ready.register(process.stderr, selectors.EVENT_READ)
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not ready.select(remaining):
                raise subprocess.TimeoutExpired(process.args, timeout)
            chunk = os.read(process.stderr.fileno(), _CONFINE_CHECK_BYTES + 1 - len(data))
            if not chunk:
                break
            data.extend(chunk)
            if len(data) > _CONFINE_CHECK_BYTES:
                raise SandboxUnavailable(
                    f"{process.args[0]} --check exceeded {_CONFINE_CHECK_BYTES} bytes of diagnostics"
                )
    process.wait(timeout=max(0, deadline - time.monotonic()))
    return data.decode("utf-8", errors="replace")


def _working_confine(program: str, **roots: Any) -> ConfineSandbox:
    """A sandbox whose program has just confined a command on this host."""

    # The constructor refuses a program that a command in these roots could have
    # replaced. Such a one must not be run at all, so the check comes second.
    sandbox = ConfineSandbox(program=program, **roots)
    program = sandbox.program
    try:
        process = subprocess.Popen(
            [program, "--check"],
            # It has no use for the credentials in this environment.
            env={"PATH": os.environ.get("PATH", "")},
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
    except OSError as exc:
        raise SandboxUnavailable(f"{program} cannot be started: {exc.strerror}") from exc
    with process:
        try:
            said = _check_diagnostics(process, _CONFINE_CHECK_SECONDS)
        except BaseException as exc:
            # start_new_session makes the child's PID its group ID. On macOS
            # getpgid can no longer find an exited leader, even while a child
            # still holds stderr. The unreaped leader reserves the group ID.
            if process.returncode is None:
                with suppress(OSError):
                    os.killpg(process.pid, signal.SIGKILL)
                with suppress(OSError):
                    process.kill()
            # The context manager closes the pipe and reaps the leader.
            if not isinstance(exc, subprocess.TimeoutExpired):
                raise
            raise SandboxUnavailable(
                f"{program} --check did not finish within {_CONFINE_CHECK_SECONDS} seconds"
            ) from None
    if process.returncode != 0:
        said = " ".join(said.split()).removeprefix("ml-confine: ")
        raise SandboxUnavailable(
            f"{program} cannot confine commands on this host: "
            + (said or f"exit status {process.returncode}")
        )
    return sandbox


def _host_backend() -> Callable[..., Sandbox]:
    """What turns roots into a sandbox on this system, or `SandboxUnavailable`."""

    system = platform.system()
    if system == "Darwin":
        if not SeatbeltSandbox.available():
            raise SandboxUnavailable(f"{SANDBOX_EXEC} is missing on this macOS host")
        return SeatbeltSandbox
    if system == "Linux":
        return partial(_working_confine, _find_confine())
    raise SandboxUnavailable(
        f"there is no backend for {system}: Seatbelt needs macOS and ml-confine needs "
        "Linux, so confinement needs a container"
    )


def unavailable_reason() -> str | None:
    """Why confinement cannot be provided here, or `None` when it can."""

    try:
        # The question does not depend on the root, so any that holds nothing will do.
        _host_backend()(writable_roots=[os.devnull])
    except SandboxUnavailable as exc:
        return str(exc)
    return None


#: Credential stores a workspace shell has no business reading. Reads are allowed
#: broadly -- a shell that cannot read `/bin/sh` or the dynamic linker is
#: not a shell -- and confines only writes. But a confined shell can still
#: `cat ~/.ssh/id_rsa` and `cp` it into the writable workspace, where the agent
#: reads it back and hands it to the model: write-confinement without a read
#: deny-list protects the disk and leaks the keys. The module always documented
#: "a read deny-list for the paths that actually matter" -- and then the factory
#: supplied none, so out-of-box confinement had exactly this gap. These are
#: denied by default; an operator who genuinely needs one in the sandbox (SSH
#: git, say) passes `protect_credentials=False` or builds the sandbox directly.
#: Most hosts lack some of these paths, and a backend has to accept that.
_HOME_CREDENTIAL_PATHS = (
    ".ssh", ".aws", ".gnupg", ".kube", ".config/gcloud", ".netrc",
    ".docker/config.json", ".config/gh",
)


def default_unreadable_roots() -> list[Path]:
    """Well-known credential paths under the current user's home."""

    home = Path.home()
    return [home / relative for relative in _HOME_CREDENTIAL_PATHS]


def default_sandbox(
    workspace: Path | str,
    *,
    unreadable_roots: Sequence[Path | str] = (),
    allow_network: bool = False,
    require: bool = False,
    protect_credentials: bool = True,
) -> Sandbox:
    """Best confinement available here; on Linux, `ml-confine` is tried out first.

    With `require=True` this raises rather than degrading -- the same discipline
    the server applies to an unauthenticated public bind: a deployment that
    depends on confinement should fail to start, not discover the gap in an
    audit. Without it the result is an `UnavailableSandbox`, which runs commands
    on the host but reports *why* it is inert instead of impersonating a
    deliberate choice to run unconfined.

    `protect_credentials` adds a default read deny-list for the host's credential
    stores (`default_unreadable_roots`), so confinement protects the SSH and
    cloud keys a read-broad sandbox would otherwise expose, not just the disk.
    """

    try:
        backend = _host_backend()
        roots = list(unreadable_roots)
        if protect_credentials:
            roots = [*default_unreadable_roots(), *roots]
        return backend(
            writable_roots=[workspace],
            unreadable_roots=roots,
            allow_network=allow_network,
        )
    except SandboxUnavailable as exc:
        if require:
            raise
        return UnavailableSandbox(str(exc))

#: The module's runtime-invariant posture (tools/verify_invariants.py).
NO_RUNTIME_INVARIANT = (
    "No runtime invariant: confinement is enforced by the operating system, which cannot be asserted from inside the process it confines."
)
