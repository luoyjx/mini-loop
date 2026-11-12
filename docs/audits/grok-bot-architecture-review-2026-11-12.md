# Grok Bot architecture comparison delivery evidence

The [maintained report](../GROK_BOT_ARCHITECTURE_REVIEW.md) compares the attached
Grok Bot reconstruction with mini-loop at `99c5721`. It records eight scoped
findings, existing strengths, non-goals and acceptance criteria. No runtime,
dependency declaration, default, scheduling authority or canonical topology changed.

The README review baseline and report link were updated. Research Atlas was
regenerated from `docs/*.md`, adding the report and reconciling three already
stale records with their existing Markdown sources; those source reports were
not edited. The generated Git metadata is refreshed after the report commit.

## Checks performed

- Focused Python regression: **53 passed**, two existing WebSocket deprecation
  warnings. Files: `test_actions_durable.py`, `test_durable_approvals.py`,
  `test_subagent_provider.py`, `test_subagent_depth.py`,
  `test_compaction_provenance.py`, `test_compaction_pairing.py`,
  `test_compaction_failure.py`, `test_event_stream.py`, `test_mcp_boundary.py`.
- Deterministic compaction input projection: a 90,148-character serialized
  history becomes an 80,000-character summary input; the early sentinel is
  absent and the recent request remains. This checks the input transformation,
  not model behavior or the complete compaction lifecycle.
- `cd research-site && npm run content`: **24 documents indexed**.
- `cd research-site && npm test`: content check, production build and **5/5
  rendered HTML tests passed**. The initial attempt stopped because `vinext`
  was absent. `npm ci --no-audit --no-fund` installed the existing lockfile;
  `package.json` and `package-lock.json` are unchanged.
- Environment limitation: tests ran with Node **22.12.0**, below the project's
  declared **22.13.0** minimum. Installation reported engine warnings; actual
  build/tests passed, but this is not a supported-Node-version acceptance claim.
- Archify `deliver architecture docs/mini-loop-system.architecture.json
  docs/mini-loop-system.architecture.html --quality showcase --json`:
  **9/9 checks, zero errors and warnings**. Regeneration left the canonical
  specification and HTML byte-identical to baseline.
- The regenerated HTML was rendered in a separate headless Chrome profile;
  its default light viewport was inspected. No full interaction regression or
  revalidation of every zoomed diagram region is claimed.
- README and report outlines were checked using `ast-outline`; local report
  links and `git diff --check` are checked before commit.

The exact source hashes, commands, resource receipts and projection observation
are in [the evidence manifest](grok-bot-architecture-review-2026-11-12.evidence.json).
Original logs and the canonical screenshot are in
[`grok-bot-architecture-review-2026-11-12/`](grok-bot-architecture-review-2026-11-12/).

## Resource controls and scope

Host capacity was 64 GiB with normal macOS memory pressure (level 1). Validation
ran serially at `nice -n 10`, with an owned-process-tree budget of 2 GiB and Node
heap target of 768 MiB. RSS and pressure were sampled every 0.5 seconds; these
are sampled observations, not hard cgroup limits. The wrapper would stop only
the owned process group on excess RSS, increased pressure or a ten-minute limit.

Sampled peak tree RSS: focused pytest 84.16 MiB, dependency installation
363.17 MiB, successful site check 801.53 MiB, and Chrome preview 1,122.50 MiB.
All observed pressure levels were 1; no resource stop occurred. Short commands
may finish between samples, so their receipts do not imply a measured true peak.

The full Python suite and Go test/vet were not rerun for this documentation-only
change. Package/scanner/guard verification was not triggered because their
sources and targets were unchanged. No Grok runtime, live model, paid API,
external tool effect or production service was exercised.

## Image generation

Built-in ImageGen edited `docs/mini-loop-layered-architecture.png` into the
[review overlay](grok-bot-architecture-review-2026-11-12.png). The right panel
marks proposed improvements, explicitly not implemented capabilities. The
canonical base remains unchanged because no architecture parts changed.

The [initial exact prompt](grok-bot-architecture-review-2026-11-12.prompt.txt)
and [repair prompt](grok-bot-architecture-review-2026-11-12.repair.prompt.txt)
are retained. One repair removed a cropped reference and duplicated assistant
row. The final overlay was visually inspected; the full reference overview
and readable review cards are present. The diagram remains illustrative; source
contracts and the canonical Mermaid are authoritative.
