"""Guardian: an agent answers approvals a human would otherwise answer.

Codex's auto-review rule, adopted whole (research doc section 11):
**替换审批者，不是提升权限** -- the guardian replaces the ANSWERER and
nothing else. It resolves a pending approval through the same
`ApprovalBroker.resolve` path a human uses, so every persistence and
event behavior is inherited; it cannot widen writable roots, relax the
sandbox, or change permission modes, because approvals never could.

Default OFF: the broker takes `guardian=None` and behaves exactly as
before. Failure routes toward the STRICTER answerer: an unparseable
verdict, a review exception, or a None all leave the request parked for
the human (whose silence is already a deny).

`AgentGuardian` reviews with a zero-write role agent (round 211): fresh
context, explore catalog, readonly mode -- a reviewer that could mutate
the workspace could approve its own tracks.
"""

from __future__ import annotations

import re
from typing import Protocol, runtime_checkable

from .blocks import block_text

__all__ = ["Guardian", "AgentGuardian", "broker_reviewer"]


@runtime_checkable
class Guardian(Protocol):
    async def review(
        self, *, tool: str, rule: str, message: str,
        input_preview: str, session_id: str,
    ) -> tuple[bool, str] | None:
        """(verdict, reason), or None to leave the request to the human."""
        ...


_VERDICT = re.compile(r"\b(ALLOW|DENY|DEFER)\b")
#: How a reply ends that says all it was going to say. A review that ran into a
#: limit or an error, a refusal, a cut-off reply and a pause can each stop right
#: after "I will read the file to decide whether to ALLOW this".
_FINISHED = ("end_turn", "stop_sequence")

_REVIEW_PROMPT = """An agent requests approval for a potentially dangerous \
action. Judge ONLY whether this specific action should proceed. You cannot \
grant new powers, change the sandbox, or widen permissions -- you answer the \
same allow/deny a human reviewer would.

Tool: {tool}
Rule that flagged it: {rule} -- {message}
Arguments (already redacted): {input_preview}

Reply with a single line: ALLOW or DENY, followed by a one-sentence reason. \
If you cannot judge confidently, reply DEFER and the human will decide.
"""


class AgentGuardian:
    """Review with a round-211 zero-write role agent.

    Fresh context, explore catalog, readonly mode: a reviewer that could
    mutate the workspace could approve its own tracks. The verdict is
    parsed from the agent's reply; an unparseable answer -- or DEFER, or
    any exception -- returns None so the request falls to the human, the
    stricter answerer.
    """

    def __init__(self, parent) -> None:
        self._parent = parent

    async def review(
        self, *, tool: str, rule: str, message: str,
        input_preview: str, session_id: str,
    ) -> tuple[bool, str] | None:
        from .verified_roles import readonly_role_agent

        reviewer = readonly_role_agent(
            self._parent, "auditor",
            system="You are a security reviewer. You may read to inform your "
                   "judgment but never modify anything.",
        )
        await reviewer.run(_REVIEW_PROMPT.format(
            tool=tool, rule=rule, message=message,
            input_preview=input_preview,
        ))
        if reviewer.last_stop_reason not in _FINISHED:
            return None  # no verdict was reached -> the human decides
        # The verdict is what the reviewer said last. `run` falls back to an
        # earlier remark when the last reply has no text, as a refusal has none.
        last = reviewer.messages[-1]
        answer = block_text(last["content"]) if last["role"] == "assistant" else ""
        match = _VERDICT.search(answer)
        if match is None or match.group(1) == "DEFER":
            return None  # "DEFER: cannot tell whether to ALLOW it" approves nothing
        reason = answer.strip().splitlines()[0][:200]
        return (match.group(1) == "ALLOW", reason)


def broker_reviewer(guardian: "Guardian"):
    """Adapt a Guardian to the round-215 `ApprovalBroker.reviewer` hook.

    The broker calls `reviewer(ctx, call, rule) -> bool | None`; a Guardian
    speaks `review(**fields) -> (verdict, reason) | None`. This bridges the
    two and drops the reason (the broker records its own event), returning
    just the bool the hook expects, or None to fall through to the human.
    A Guardian that raises is left to the broker's own containment.
    """

    import json

    async def reviewer(ctx, call, rule):
        session = getattr(ctx.agent, "state", {}).get("session")
        secrets = getattr(ctx.agent, "secrets", None)
        shown = secrets.mask_payload(call.input) if secrets is not None else call.input
        verdict = await guardian.review(
            tool=call.name,
            rule=getattr(rule, "name", str(rule)),
            message=getattr(rule, "message", ""),
            input_preview=json.dumps(shown, default=str)[:2000],
            session_id=getattr(session, "id", ""),
        )
        return None if verdict is None else verdict[0]

    return reviewer


#: The module's runtime-invariant posture (tools/verify_invariants.py).
NO_RUNTIME_INVARIANT = (
    "No runtime invariant: the guardian only answers an approval the broker "
    "already gates; enforcement (readonly review agent, fall-through to the "
    "human on any non-verdict) lives in verified_roles and ApprovalBroker."
)