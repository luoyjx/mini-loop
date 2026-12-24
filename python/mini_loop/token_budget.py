"""One token budget for a turn and everything it delegates.

`max_turns` bounds rounds, and each subagent gets its own `subagent_max_rounds`
on top. Neither bounds spend: with delegation two levels deep the round limits
multiply, and a round costs whatever its context happens to weigh. This is the
one number that covers the whole tree.

Modelled on Codex's rollout budget, with the same two consequences:

* **The gate is on starting work, not on finishing it.** Usage is known only
  once a response arrives, so calls already in flight complete and are charged.
  A turn can therefore end over its limit by what was running when it crossed.
* **Cached input is free.** Re-reading a stable prefix is what the cache is
  for; charging it would punish long sessions for behaving well. The charge is
  uncached input (cache writes included) plus output.

The scope is one `Agent.run`. Subagents, reviewers and decision queries made
during it share the object; teammates and workflow workers run turns of their
own and get a budget of their own.
"""

from __future__ import annotations

from typing import Any

__all__ = ["TokenBudget", "TokenBudgetExhausted", "billable_tokens", "REMINDER_PERCENT"]

#: The model is told once, while it can still use the remainder to finish.
REMINDER_PERCENT = 80

_BILLABLE_FIELDS = ("input_tokens", "cache_creation_input_tokens", "output_tokens")


class TokenBudgetExhausted(RuntimeError):
    """The turn has spent its tokens; no further model call may start."""


def billable_tokens(usage: Any) -> int | None:
    """What one response costs, or None when the provider did not say."""

    counts = []
    for name in _BILLABLE_FIELDS:
        value = usage.get(name) if isinstance(usage, dict) else getattr(usage, name, None)
        if isinstance(value, int) and not isinstance(value, bool) and value >= 0:
            counts.append(value)
    return sum(counts) if counts else None


class TokenBudget:
    """Shared by reference across a delegation tree on one event loop."""

    def __init__(self, limit: int) -> None:
        if limit < 1:
            raise ValueError("a token budget must be positive")
        self.limit = limit
        self.used = 0

    @property
    def exhausted(self) -> bool:
        return self.used >= self.limit

    @property
    def nearly_exhausted(self) -> bool:
        return self.used * 100 >= self.limit * REMINDER_PERCENT

    def require(self) -> None:
        if self.exhausted:
            raise TokenBudgetExhausted(
                f"turn token budget exhausted ({self.used} of {self.limit})"
            )

    def charge(self, tokens: int) -> None:
        self.used += tokens

    def reminder(self) -> str:
        return (
            f"<reminder>This turn has used {self.used} of its {self.limit} tokens, "
            "shared with everything it delegates. Finish or hand over what you "
            "have; no new work starts once it is spent.</reminder>"
        )


#: The module's runtime-invariant posture (tools/verify_invariants.py).
NO_RUNTIME_INVARIANT = (
    "No runtime invariant: the counter only grows, and the gate that reads it "
    "runs immediately before every model call."
)
