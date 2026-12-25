# Codex harness comparison, rounds 268-277: delivery evidence

Five gaps found by reading Codex at `f70b6e7` were closed in Python and Go, on top
of mini-loop `531106a`. What each round changed, and what the reviews found, is in
[the hardening notes](../HARDENING_NOTES.md); the survey with its source references
and the gaps left open is in [the parity plan](../CODEX_PARITY_PLAN.md). The Rust
proposal is [a design only](../RUST_PORT_DESIGN.md): no Rust code was written, built
or run.

| Round | Change | Default |
| --- | --- | --- |
| 268 | Compaction keeps the user's messages, plan and runtime facts | on |
| 269 | Every `subagent_start` gets exactly one end with a status | on |
| 270 | SSE resume uses the event number and reports real holes | on |
| 271 | One token budget for a turn and everything it delegates | **off** (`MINILOOP_TURN_TOKEN_BUDGET=0`) |
| 272 | `AGENTS.md` of a bound workspace reaches the model | **off** (`MINILOOP_PROJECT_DOC_MAX_BYTES=0`) |

No dependency was added. The canonical README map, its JSON specification and the
generated HTML were updated together. No architecture part was added or removed, so
the layered base image is unchanged.

## Independent reviews

Each review was made by readers who had not written the code, and a second reader
tried to refute every finding before it was accepted.

| Review | Subject | Outcome |
| --- | --- | --- |
| First | rounds 268-272 | 23 confirmed, 3 more raised |
| Second | the fixes of round 273 | 29 confirmed, 2 of them the same defect |
| Third | the fixes of round 274 | 22 confirmed, 2 pairs the same defect |
| Fourth | the fixes of round 275 | 10 confirmed, one a serious regression of round 275 |
| Fifth | the fixes of round 276 | 10 confirmed, 2 pairs the same defect, none serious |

All confirmed findings were fixed, or the sentence that they showed to be false was
corrected. The fixes of round 277 were not reviewed again by separate readers. The final
mutation run then showed one more defect, older than these rounds: a session deleted
during a turn came back at the next start. It is fixed and pinned.

## Final gates

All on the final code, one at a time. Afterwards only this record and the generated
research index were written.

| Gate | Result | Peak RSS |
| --- | --- | --- |
| `.venv/bin/python -m pytest -q` | 2,512 passed, 28 skipped | 341 MB |
| `verify_invariants.py` | 79 modules, passed | 23 MB |
| `verify_scans.py` | 19 scanning guards anchored | 72 MB |
| `verify_guards.py` | 462 of 462 mutations caught | 211 MB |
| `export_go_contracts.py --check` | **one file differs**: `python-worktrees.json` | 310 MB |
| `export_go_unicode.py --check` | current | not measured |
| `go vet ./...` | passed | 195 MB |
| `go test -parallel=2 ./...` | 52 packages passed, **1 failed** | 249 MB |
| `go test -race -parallel=2 ./...` | 50 packages passed, **3 failed**, no data race | 336 MB |
| `research-site`: `npm run content`, `npm test` | 25 documents, 5 of 5 tests | 785 MB |
| Archify `deliver ... --quality showcase` | 9 of 9 checks, 0 errors, 0 warnings | not measured |

The three failing Go packages also failed before the first edit, on `531106a`:

- `worktrees`: `TestActualPythonLifecycleFactoryAndTaskBinding/unborn` compares an error
  text of Git. Git 2.54.0 on this host words it differently from the recorded fixture.
  The exporter difference is the same text. The fixture was left as committed.
- `cmd/miniloop` (`TestActualCLIRebuildsSourceRetainsPortAndReloadsDotenv`) and `reload`
  (`TestNativeEventsActualSourceRecipes`) time out while they wait for macOS file events.
  Both passed in the final plain run and failed in the final race run. In the run before
  it was the other way round for `cmd/miniloop`. No code of either package was changed.

`python-watchfiles.json` records real file events and differs from run to run. It was
left out of the export and of its check.

The new Go tests of rounds 273 to 277 were also run against 26 single mutations of a
private copy of `go/`. All 26 were caught, one of them only after a missing test was added. There is no permanent Go
counterpart of `verify_guards.py`; this was a one-time check.

## Not checked

- No real model was called. Whether answers improve is not measured, and neither is what
  the retained messages cost.
- Nothing ran on Linux. The confinement in the Rust proposal, its system-call filter
  included, is derived from documentation and from Codex's source.
- Two processes on one store were tested with two managers in one test process and one
  SQLite file, not with a real rolling deployment.
- The site was built with Node 22.12.0, below its declared minimum of 22.13.0.

## Resource controls

Heavy runs were serial at `nice -n 10`, with `GOMAXPROCS=2`, `GOFLAGS=-p=1`,
`go test -parallel=2`, `GOMEMLIMIT=2GiB` and pytest without xdist. Peak RSS above is
the largest single process as reported by `/usr/bin/time -l`, not the sum of the
process tree. The memory pressure level of the host
(64 GiB) was 1, normal, whenever it was read. No run was stopped for its resource use.

## Image generation

Built-in ImageGen edited `docs/mini-loop-layered-architecture.png` into the
[iteration overlay](codex-harness-r8-r12-2026-12-25.png). The right panel names the
five changes and marks the two that are off by default. The
[exact prompt](codex-harness-r8-r12-2026-12-25.prompt.txt) and the
[repair prompt](codex-harness-r8-r12-2026-12-25.repair.prompt.txt) are kept; the
repair removed a duplicated lane. The image is illustrative. The README Mermaid is
authoritative, and its generated page was
[rendered and inspected](codex-harness-r8-r12-2026-12-25/canonical-preview.png).

## After the merge with `ca79a2f`

`main` on the remote had 21 more commits, mostly in `go/assistant`. They were merged, not
rebased. Only the review note in `README.md` and the generated research index conflicted;
both notes were kept and the index was generated again. The Python tree is the one that
was checked above, so the mutation guards and the invariant check were not repeated.

| Gate on the merged tree | Result |
| --- | --- |
| `.venv/bin/python -m pytest -q` | 2,512 passed, 28 skipped, in the second run |
| `verify_scans.py` | passed |
| `export_go_contracts.py --check` | the same one file differs |
| `go vet ./...` | passed |
| `go test -parallel=2 ./...` | 51 packages passed, 2 failed: `reload`, `worktrees` |
| `go test -race -parallel=2 ./...` | 51 packages passed, 2 failed: the same two, no data race |

The first Python run had one failure, the timing test
`test_write_cost_does_not_grow_with_the_store`. Twelve repeated measurements each of the
code before and after this work showed the same cost and no growth with the store.
