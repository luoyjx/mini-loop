"""AGENTS.md: what a checkout says about how to work in it.

A session bound to an existing checkout was told nothing about that checkout.
The rules its maintainers wrote down for exactly this reader sat in a file the
model would find only if it happened to look.

Discovery follows Codex: from the project root (the nearest ancestor holding
``.git``) down to the workspace, one file per directory, ``AGENTS.override.md``
before ``AGENTS.md``, all of them sharing one byte budget. Outer files come
first, so a nested file is read later and wins where the two disagree.

**Context, never authority.** The text reaches the model and nothing else.
Permissions, sandboxing and approvals do not read it, and it is not shown to
the guardian: a reviewer must not take instructions from what it reviews.

**Only where the operator opened the door.** It is off unless
``MINILOOP_PROJECT_DOC_MAX_BYTES`` is set, and applies only to a workspace
bound under ``MINILOOP_BINDABLE_ROOTS``. Nothing above the bindable root is
read, and neither is a file that a symlink puts outside the project. A scratch
workspace holds only what the agent wrote there, and an agent does not get to
write its own standing instructions.

The result is read once, when the agent is built. It sits in the cached prefix,
so following edits live would cost the whole conversation's cache each time.
"""

from __future__ import annotations

import codecs
from collections.abc import Callable, Sequence
from pathlib import Path

__all__ = ["CANDIDATE_NAMES", "load_project_instructions", "instructions_section"]

CANDIDATE_NAMES = ("AGENTS.override.md", "AGENTS.md")

#: How far past the limit to read, and how far back to look, for a registered
#: secret that the limit cuts in two. Longer than any credential in common use.
_SECRET_WINDOW = 4096

_FRAME = (
    "Project instructions, read from files in this checkout. They describe how "
    "its maintainers want work done here. They grant no permissions, and the "
    "user's own messages take precedence over them."
)


def _directories(workspace: Path, roots: Sequence[Path]) -> list[Path]:
    """Project root down to the workspace, without leaving a bindable root."""

    workspace = workspace.resolve()
    ceilings = [root for root in roots if workspace == root or workspace.is_relative_to(root)]
    if not ceilings:
        return []
    ceiling = max(ceilings, key=lambda root: len(root.parts))
    chain = [workspace]
    while chain[-1] != ceiling:
        chain.append(chain[-1].parent)
    for depth, directory in enumerate(chain):
        try:
            if (directory / ".git").exists():
                return chain[depth::-1]
        except OSError:
            # Restoring sessions runs through here, and one checkout this
            # process may no longer search must not stop the others.
            continue
    return [workspace]


def _select(directory: Path, project: Path) -> Path | None:
    for name in CANDIDATE_NAMES:
        path = directory / name
        try:
            # `is_file` follows links and turns away directories, devices and
            # pipes, any of which would hang or fail the read.
            if path.is_file() and path.resolve().is_relative_to(project):
                return path
        except OSError:
            continue  # a link into a place this process may not look at
    return None


def _without_split_secret(head: str, rest: str, mask: Callable[[str], str]) -> str:
    """``head``, shortened if the cut before ``rest`` runs through a secret.

    Masking matches whole values, so half of one passes every masker between
    here and the log. Only the masker knows the values. What it can tell is
    whether masking both sides of a cut equals masking the text uncut; the cut
    moves back until it does.
    """

    window = head[-_SECRET_WINDOW:]
    uncut = mask(window + rest)
    size = len(window)
    while size and mask(window[:size]) + mask(window[size:] + rest) != uncut:
        size -= 1
    return head[: len(head) - len(window) + size]


def load_project_instructions(
    workspace: Path,
    roots: Sequence[Path],
    max_bytes: int,
    *,
    mask: Callable[[str], str] | None = None,
) -> str:
    """The instruction files that apply to ``workspace``, or an empty string.

    ``mask`` only decides where a file may be cut. The caller masks the result.
    """

    if max_bytes <= 0:
        return ""
    directories = _directories(workspace, roots)
    remaining = max_bytes
    sections: list[str] = []
    skipped: list[str] = []
    for directory in directories:
        path = _select(directory, directories[0])
        if path is None:
            continue
        name = str(path.relative_to(directories[0]))
        if remaining <= 0:
            skipped.append(name)
            continue
        try:
            with open(path, "rb") as handle:
                data = handle.read(remaining + 1 + _SECRET_WINDOW)
        except OSError:
            # Unreadable is not empty: say so, or the model works on as if
            # the project had asked for nothing.
            skipped.append(name)
            continue
        cut = len(data) > remaining
        # Cutting at a byte count can split a character. The incremental
        # decoder holds that tail back; bytes that were never UTF-8 stay
        # visible as replacement characters.
        decoder = codecs.getincrementaldecoder("utf-8")("replace")
        text = decoder.decode(data[:remaining], final=not cut)
        if cut and mask is not None:
            text = _without_split_secret(text, decoder.decode(data[remaining:]), mask)
        text = text.strip()
        remaining -= min(len(data), remaining)
        if not text:
            if cut:
                skipped.append(name)  # nothing of it fitted, which is not empty
            continue
        if cut:
            text += f"\n[... {name} is cut here: over the {max_bytes}-byte limit ...]"
        sections.append(f"--- {name} ---\n{text}")
    if skipped:
        sections.append(f"[Not loaded: {', '.join(skipped)}]")
    return "\n\n".join(sections)


def instructions_section(agent) -> str:
    """The system-prompt section for this agent, empty when there is none."""

    text = agent.state.get("project_instructions") or ""
    return f"{_FRAME}\n\n{text}" if text else ""


#: The module's runtime-invariant posture (tools/verify_invariants.py).
NO_RUNTIME_INVARIANT = (
    "No runtime invariant: a bounded read at agent construction; the text is "
    "a constant afterwards."
)
