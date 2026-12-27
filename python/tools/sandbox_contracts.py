"""Capture actual Source sandbox construction and selection.

No command is confined here. The only programs that run are the small scripts below,
which stand in for `ml-confine` when the selection asks it to `--check` itself.
"""

import os
from pathlib import Path
from unittest.mock import patch

from mini_loop.sandbox import (
    CONFINE_PROGRAMS, ConfineSandbox, NullSandbox, SandboxUnavailable, SeatbeltSandbox,
    UnavailableSandbox, default_sandbox, default_unreadable_roots, unavailable_reason,
)

WORKS = "#!/bin/sh\nexit 0\n"
EXPLAINS = "#!/bin/sh\necho 'ml-confine: bwrap is not installed' >&2\nexit 3\n"
SILENT = "#!/bin/sh\nexit 3\n"


def _text(value, root):
    return str(value).replace(str(root), "<ROOT>")


def _place(files, links=(), *, mode=0o600):
    """Write files, and symbolic links, with the directories that they need."""

    for path, content in dict(files).items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
        path.chmod(mode)
    for path, target in dict(links).items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.symlink_to(target)


def _markers(scratch) -> list:
    """Which `.git` files open the metadata of a repository to a workspace."""

    rows = []

    def record(name, files, links=()):
        root = scratch / name
        files = {root / path: content.replace("<ROOT>", str(root)) for path, content in files.items()}
        links = {root / path: root / target for path, target in dict(links).items()}
        (root / "workspace").mkdir(parents=True)
        _place(files, links)
        roots = dict(writable_roots=[root / "workspace"])
        writable = SeatbeltSandbox(**roots).writable_roots
        assert ConfineSandbox(program=root / "ml-confine", **roots).writable_roots == writable
        rows.append(dict(
            name=name,
            files={_text(path, root): _text(content, root) for path, content in files.items()},
            links={_text(path, root): _text(target, root) for path, target in links.items()},
            writable=[_text(path, root) for path in writable]))

    marker, admin = "workspace/.git", "repo/.git/worktrees/unit/gitdir"
    linked, ours = "gitdir: ../repo/.git/worktrees/unit\n", "<ROOT>/workspace/.git\n"
    record("relative", {marker: linked, admin: ours})
    record("absolute", {marker: "gitdir: <ROOT>/repo/.git/worktrees/unit\n", admin: ours})
    record("registered-relative", {marker: linked, admin: "../../../../workspace/.git\n"})
    record("leading-space", {marker: " " + linked, admin: ours})
    record("missing-space", {marker: linked.replace(": ", ":"), admin: ours})
    record("trailing-space", {marker: linked.rstrip() + " \n", admin: ours})
    record("crlf", {marker: linked.replace("\n", "\r\n"), admin: ours.replace("\n", "\r\n")})
    record("wrong-parent", {marker: "gitdir: ../repo/metadata/worktrees/unit\n",
                            "repo/metadata/worktrees/unit/gitdir": ours})
    record("submodule", {marker: "gitdir: ../repo/.git/modules/unit\n",
                         "repo/.git/modules/unit/gitdir": ours})
    record("later-valid-line", {marker: "gitdir: ../wrong/unit\n" + linked, admin: ours})
    record("unicode-line-break", {marker: "ignored\u2028" + linked, admin: ours})
    record("empty", {marker: "", admin: ours})
    record("directory", {marker + "/HEAD": "ref: refs/heads/main\n"})
    # A command in the workspace can write every one of these markers. The repository
    # has not registered this workspace, so none of them opens it.
    record("unregistered", {marker: linked, "repo/.git/worktrees/unit/HEAD": ""})
    record("registered-elsewhere", {marker: linked, admin: "<ROOT>/another/.git\n"})
    record("registered-directory", {marker: linked, admin: "<ROOT>/workspace\n"})
    record("registered-below-through-link", {marker: linked, admin: "<ROOT>/workspace/nested/.git\n"},
           {"workspace/nested": "workspace"})
    record("marker-is-link", {"another/.git": linked, admin: "<ROOT>/another/.git\n"},
           {marker: "another/.git"})
    record("marker-is-link-to-registered", {"another/.git": linked, admin: ours},
           {marker: "another/.git"})
    record("registration-is-link", {marker: linked, "workspace/registration": ours},
           {admin: "workspace/registration"})
    # Already writable, so it is no root of its own.
    record("repository-inside", {marker: "gitdir: nested/.git/worktrees/unit\n",
                                 "workspace/nested/.git/worktrees/unit/gitdir": ours})
    return rows


def sandbox_contracts(scratch) -> dict:
    root = (Path(scratch) / "sandbox").resolve()
    root.mkdir(parents=True)
    home = root / "home"
    home.mkdir()
    workspace = root / "workspace"
    workspace.mkdir()
    linked = root / "linked"
    alternate = root / "alternate"
    alias = root / "alias"
    files = {
        linked / ".git": "gitdir: ../repo/.git/worktrees/linked\n",
        root / "repo/.git/worktrees/linked/gitdir": f"{linked}/.git\n",
        alternate / ".git": "gitdir: ../other/.git/worktrees/alternate\n",
        root / "other/.git/worktrees/alternate/gitdir": "../../../../alternate/.git\n",
    }
    links = {alias: workspace}
    _place(files, links)
    program = root / "opt/ml-confine"
    command = "printf '%s\\n' 'hello; $(false)'"

    def text(value):
        return _text(value, root)

    def paths(values):
        return [text(value) for value in values]

    def observe(sandbox):
        result = dict(kind=type(sandbox).__name__, confined=sandbox.confined,
                      describe=text(sandbox.describe),
                      argv=[text(part) for part in sandbox.argv(command)],
                      reason=getattr(sandbox, "reason", None))
        if result["reason"] is not None:
            result["reason"] = text(result["reason"])
        if isinstance(sandbox, (SeatbeltSandbox, ConfineSandbox)):
            result.update(writable=paths(sandbox.writable_roots),
                          unreadable=paths(sandbox.unreadable_roots),
                          extra=paths(sandbox._extra_writable),
                          allow_network=sandbox.allow_network,
                          preview=text(sandbox.preview(command)))
        return result

    cases = []
    recipes = [
        ("plain", [workspace], [], [], False, workspace),
        ("protected-network", [workspace], [home / ".ssh", home / ".netrc"], [], True, alternate),
        ("duplicates-extra", [workspace, workspace, root / "ordinary"],
         [home / ".ssh", home / ".ssh"], [root / "extra", workspace], False, alternate),
        ("extra-only", [], [], [root / "extra"], False, workspace),
        ("policy-syntax-path", [root / 'quote\" (allow default) ; space'],
         [root / "protected\nnewline"], [], False, alternate),
        ("json-text-path", [root / "wörk \\ \x1f\x7f <&> \u2028 日本"], [root / "tab\t"], [], False, workspace),
        ("linked-worktree", [linked], [], [], False, alternate),
        ("symlink-and-missing", [alias / "missing" / ".."], [], [], False, alias),
        ("home-expansion", ["~/project"], ["~/.aws"], [], False, workspace),
    ]
    selections = []

    def select(name, system, *, binary=False, programs=(), links=(), variable=None, protect=(True,)):
        """What `default_sandbox` chooses on a host with these programs and settings."""

        programs, links = dict(programs), dict(links)
        _place(programs, links, mode=0o700)
        named = {} if variable is None else {"MINILOOP_CONFINE": str(variable)}
        with patch("mini_loop.sandbox.platform.system", return_value=system), patch(
            "mini_loop.sandbox.os.path.exists", return_value=binary
        ), patch("mini_loop.sandbox.CONFINE_PROGRAMS", tuple(
            f"{root}{place}" for place in CONFINE_PROGRAMS
        )), patch.dict("os.environ", named):
            reason = unavailable_reason()
            for credentials in protect:
                for require in (False, True):
                    row = dict(name=name, system=system, binary_exists=binary,
                               programs={text(path): script for path, script in programs.items()},
                               links={text(path): text(target) for path, target in links.items()},
                               variable=None if variable is None else text(variable),
                               protect_credentials=credentials, require=require,
                               available=reason is None,
                               unavailable_reason=None if reason is None else text(reason))
                    try:
                        sandbox = default_sandbox(workspace, unreadable_roots=[root / "operator"],
                                                  allow_network=True, require=require,
                                                  protect_credentials=credentials)
                        row.update(result=observe(sandbox), error=None)
                    except SandboxUnavailable as exc:
                        row.update(result=None, error=dict(kind=type(exc).__name__, message=text(exc)))
                    selections.append(row)
        for path in [*links, *programs]:
            path.unlink()

    with patch.object(Path, "home", return_value=home), patch.dict("os.environ", {"HOME": str(home)}):
        os.environ.pop("MINILOOP_CONFINE", None)
        for name, writable, unreadable, extra, network, target in recipes:
            roots = dict(writable_roots=writable, unreadable_roots=unreadable,
                         _extra_writable=extra, allow_network=network)
            for sandbox in (SeatbeltSandbox(**roots), ConfineSandbox(program=program, **roots)):
                rebound = sandbox.for_workspace(target)
                cases.append(dict(name=name, writable=paths(writable), unreadable=paths(unreadable),
                                  extra=paths(extra), allow_network=network, target=text(target),
                                  before=observe(sandbox), after=observe(rebound),
                                  same_instance=rebound is sandbox))
        credential_roots = paths(default_unreadable_roots())
        with patch("mini_loop.sandbox.platform.system", return_value="Darwin"), patch(
            "mini_loop.sandbox.os.path.exists", return_value=True
        ):
            factory_defaults = observe(default_sandbox(workspace))
        both = (True, False)
        local, system = (Path(f"{root}{place}") for place in CONFINE_PROGRAMS)
        select("seatbelt", "Darwin", binary=True, protect=both)
        select("seatbelt-missing", "Darwin", protect=both)
        select("no-backend", "Windows")
        select("not-installed", "Linux", binary=True)
        select("installed-locally", "Linux", programs={local: WORKS}, protect=both)
        select("installed-by-the-system", "Linux", programs={system: WORKS})
        select("installed-twice", "Linux", programs={local: WORKS, system: SILENT})
        select("installed-as-a-link", "Linux", programs={program: WORKS}, links={local: program})
        select("explains", "Linux", programs={local: EXPLAINS, system: WORKS})
        select("silent", "Linux", programs={system: SILENT})
        select("named", "Linux", programs={program: WORKS, local: SILENT}, variable=program)
        select("named-empty", "Linux", programs={local: WORKS}, variable="")
        select("named-but-missing", "Linux", programs={local: WORKS}, variable=program)
        select("named-relative", "Linux", programs={local: WORKS}, variable="ml-confine")
        # These work, but a command in this workspace could replace the program or the link.
        inside = workspace / "ml-confine"
        select("named-in-the-workspace", "Linux", programs={inside: WORKS}, variable=inside)
        select("named-by-a-link-in-the-workspace", "Linux", programs={program: WORKS},
               links={inside: program}, variable=inside)

    errors = []

    def refuse(name, build):
        try:
            build()
        except (ValueError, SandboxUnavailable) as exc:
            errors.append(dict(name=name, kind=type(exc).__name__, message=text(exc)))
        else:
            raise AssertionError(name)

    refuse("empty-writable", lambda: SeatbeltSandbox(writable_roots=[]))
    refuse("relative-program", lambda: ConfineSandbox(program="ml-confine", writable_roots=[workspace]))
    refuse("program-in-writable-root",
           lambda: ConfineSandbox(program=workspace / "bin/ml-confine", writable_roots=[workspace]))
    null = NullSandbox()
    unavailable = UnavailableSandbox("fixture unavailable")
    return dict(command=command, program=text(program), confine_programs=list(CONFINE_PROGRAMS),
                files={text(path): text(content) for path, content in files.items()},
                links={text(path): text(target) for path, target in links.items()},
                cases=cases, selections=selections, markers=_markers(root / "markers"),
                credential_roots=credential_roots, factory_defaults=factory_defaults, errors=errors,
                null=observe(null), unavailable=observe(unavailable),
                null_rebind_same=null.for_workspace(alternate) is null,
                unavailable_rebind_same=unavailable.for_workspace(alternate) is unavailable)
