# Go public surface inventory

## 2026-12-27 addition

Python now exports `ConfineSandbox` alongside `SeatbeltSandbox`.
`sandbox.NewConfine` constructs the Go backend. The platform factories
select it only after a successful probe. The counts below describe the
dated baseline and exclude this addition.

## Current inventory acceptance — 2026-10-13

Review baseline: accepted main `82b14bf`. **Original P0 inventory acceptance is
satisfied**: all 12 README capability/default rows have Python-test mappings;
the inventory includes 49 Settings fields, 44 HTTP operations, three SDK
producers and the captured SQLite schema (`go/testdata/python-sqlite-schema.sql`).
The 157 public exports now have 52 name matches and 105 explicit
rename/composition candidates, with zero missing namespace bindings. The
[helper overlay](docs/audits/go-public-helpers-namespace-2026-10-13.json) resolves
the six former lookup omissions. Candidate mapping is not full semantic proof;
behavioral acceptance stays in G1–G7 and the [current matrix](GO_PARITY_MATRIX.md#current-acceptance-index--2026-10-13).

The accepted [role-policy receipt](docs/audits/go-role-policy-profiles-2026-10-13.json)
records zero findings across 465 production files / 1473 named types, 1206 public
roots, 278 private roots and 172 package variables. Its body inventory contains
51 packages / 22288 declarations / 130 observations. The
[individual boundary dispositions](docs/audits/go-body-boundary-dispositions-2026-10-13.json)
have owner review: no open dynamic representation was found retained in
repository-owned domain/service fields in the recorded Darwin profile. Error
wrapper propagation, panic rethrow, request-local SSE wire buffers and three
generated CGO declarations remain explicit. This does not declare all G0
complete or prove arbitrary error internals, total memory bounds or other platforms.

The [new resource-budget receipt](docs/audits/go-performance-resource-budget-2026-10-13.json)
and [three-pair fake-HTTP report](docs/benchmarks/go-port-fake-http-resource-budget-2026-10-13.json)
add performance and Python/tooling evidence. Go/vet/race/coverage were not rerun;
accepted Darwin coverage remains app **89.41%**, all Go **89.16%**. Required gaps
include default CPython parser approval plus its 62-case native consumer, two
Unicode-host direct/SSE cases, and full Linux gates in the fixed environment.
Other finite unaccepted matrix rows remain; this list does not narrow G7.
Historical checkpoints below keep their original evidence and limits.

## 2026-10-13 public role profiles and child capability isolation

Branch `codex/go-role-policy-profiles`, review baseline `fabe9bd`. Source capture
is committed as `0f5c95b`; implementation is `0671295`. Segmented delivery
evidence is recorded in the validation receipt.
Preserve the
original P0/P1/G0–G7 scope. An actual Source/native probe found the same `İ` role
selects a read tool in Python but a write tool in Go when an `i` profile follows.
The retained before logs prove a capability-selection divergence. This slice
captures 34 public policy selections, seven real fresh child runs and six
invalid capability registrations from the current Python implementation.

Role lookup uses the existing Python Unicode strip/lower implementation,
including dotted-I expansion and contextual final sigma. Ordered profile entries
first preserve raw mapping keys (last value at first insertion position), then
resolve normalized key collisions. Empty role/profile capability text is legal;
capability names are literal and are not lowercased or trimmed. Actual tool
registration still refuses empty/all-Python-whitespace capabilities. Valid tool
capabilities form a detached set, preserving first occurrence order in Go.
Uncategorized tools remain excluded. Unknown roles retain Source diagnostic
quoting. Child labels use lower on the original role without stripping whitespace.

Model `task` role admission remains closed, Explore runs readonly, every child
runs with peer authority without inherited human grants, and depth admission
still precedes construction. No new default, dependency, service or topology.
Only trusted callers supply custom role profiles. Selection does not bypass the
ToolGate or widen owner/workspace scope.

Acceptance: **required gates complete for this slice; full migration remains open**.
Validation is segmented across the retained `resumed` and `completion` cohorts:
12 earlier stages plus seven missing stages, 19 total. Eighteen pass; consumer
inspection exits 1 only for the unreferenced default Python parser. All recorded
Go/Python/JSON/dependency input fingerprints match across the segments. The two
README/EXTENDING status-reference edits between them are explicitly hashed;
this is not one uninterrupted 19-stage cohort.

Source export passes 252 files; 252 of 253 consumer candidates have observed
passing roots. Four type audits have zero findings: 465 production files / 1473
named types, 1206 public roots, 278 private roots and 172 package variables.
Body inventory retains 51 packages / 22288 declarations / 130 open observations.
Actual role selections, child effects, model result blocks and observer flags
pass. The initial mistaken new-test inference and its correction are retained.

Full ordinary Go, vet, complete race, full Python, invariants, 19 scan guards,
two Explore guards, one depth guard and diff checks pass.
Python: 2253 passed, 28 skipped, 96 warnings, 24 subtests passed in 111.61s (0:01:51).
Fresh Darwin statement coverage: app **89.41%** (33575/37551),
all Go **89.16%** (33941/38066), Provider **86.67%** (1522/1756).
Only the complete successful race profile contributes; interrupted profiles are
excluded. These statements do not cover Python, native C, child-process interiors,
branches, other platforms or complete migration acceptance.

Both earlier host-pressure stops and empty remaining-process lists are retained.
The continuation observed 120 consecutive normal-pressure seconds before running
only missing gates, with unchanged selectors/timeouts/limits. Heavy stages stayed
serial: nice 10, Go concurrency 2/build parallelism 1, serial pytest, 512MiB soft
Go target and 3GiB sampled task-tree RSS budget. Across all retained cohorts,
peak RSS was 590608 KiB (576.8 MiB); accepted-gate peak was
479488 KiB (468.2 MiB). Peak sampled CPU was 295.5%,
with two isolated above-250% samples, not a sustained 30-second breach. No new resource
stop occurred during completion. Sampling and GOMEMLIMIT are not OS hard caps,
and these results do not establish the cause of the earlier host pressure.

[Validation receipt](docs/audits/go-role-policy-profiles-2026-10-13.json),
[coverage](docs/audits/go-coverage-role-policy-profiles-2026-10-13.json),
[validation continuation image](docs/audits/go-role-policy-validation-infographic-2026-10-13.png)
and [exact prompt](docs/audits/go-role-policy-validation-infographic-2026-10-13.prompt.txt).
The first [role-change image](docs/audits/go-role-policy-profiles-infographic-2026-10-13.png)
is retained. Archify passed 9/9; no new rendered-browser acceptance.
Broader dynamic objects/custom mappings/concurrent mutation, original P0/P1/G0–G7,
public/default/host/platform/performance and historical timing closure stay open.

The base image stays unchanged. README/JSON changes annotate
existing session/catalogue selection; a sibling image highlights L2 tool resources and L3 Session/Context.
The two incomplete cohorts remain under `var/go-role-policy-profiles-2026-10-13/`
(`verified` and `resumed`); `completion` contains the successful missing gates.

## Public RunContext constructor follow-up — 2026-10-13

Review baseline `2ca0266`: 70 actual Source `Agent.run` cases compare 14
constructor recipes across five new-message/peer modes through public Go APIs.
Optional actor/parent and explicit empty provenance survive real tools and event
correlation. Human channel/stamp use `*string` (nil defaults, explicit empty
retained); callers that initialize either field must migrate to pointers.
Standalone peer construction fixes nonhuman authority and accepts no approvals.
Snapshots cannot restore live authority. Separate native tests cover detached
inputs/snapshots, rejected zero contexts, two managed archive profiles and a
peer with capability membership being refused by real goal create/resume tools.

Final cohort: 1715 frozen program and architecture inputs remained unchanged
across 19 serial stages. Eighteen passed; the consumer inventory exited 1 solely
for the unreferenced default Python parser awaiting approval. Source export has
251 files; all 251 referenced consumer candidates passed, including the new
70-case public constructor fixture. Separate native controls cover copied
inputs/snapshots, zero-value refusal, two managed archive profiles, and actual
peer goal-create/resume refusal despite workflow capability membership.

Full Go tests, vet and race with atomic coverage passed. Python: 2252 passed,
28 skipped, 96 warnings and 24 subtests in 90.81s. Invariants, 19 scan guards,
the goal-authority and cron-authority mutation guards, and diff checks passed.
All four type audits have zero findings: 465 production files / 1473 named
types, 1206 public roots, 278 private roots and 172 package variables. Body
inventory retains 51 packages / 22282 declarations / 130 open observations.

Fresh Darwin statement coverage: application 89.40%
(33564/37545), all Go 89.15% (33930/38060), Provider 86.67%
(1522/1756). These are current observed statement totals; this context
change does not claim causation for Provider coverage movement. Python, native C,
subprocess interiors, branches and other platforms are outside this metric.

No resource stop occurred. Nice 10, Go concurrency 2 / build parallelism 1,
serial pytest and a 512MiB Go soft target were used with a 3GiB sampled owned-tree
budget and host-pressure monitoring. Peak owned RSS was 578960 KiB (565.4 MiB).
Sampled CPU briefly reached 299.3%; the sustained 250% / 30-second stop threshold
was not reached. These are sampled controls, not hard process/OS memory caps.
Historical temporal/platform failures and original P0/P1/G0–G7, broader public,
default parser, host/performance/release acceptance remain open.

[Validation receipt](docs/audits/go-public-run-context-2026-10-13.json),
[coverage](docs/audits/go-coverage-public-run-context-2026-10-13.json),
[iteration image](docs/audits/go-public-run-context-infographic-2026-10-13.png)
and [exact prompt](docs/audits/go-public-run-context-infographic-2026-10-13.prompt.txt).
Archify passed 9/9 with no errors/warnings; no new rendered-browser acceptance.

Arbitrary Python dataclass overrides, non-text objects, full public namespace,
P0/P1/G0–G7, default parser, host/platform/performance/release acceptance remain
open. The previous batch evidence below is historical; its RunContext candidate
is now covered only within the bounded text/capability scope above.

## Batch step admission follow-up — 2026-10-13

Review baseline `fbe8ad4`: 32 actual Source batch profiles now compare per-call
output hashing and whole-batch step admission. Ordinary UTF-8 faults stop later
exclusive calls, let scheduled parallel peers finish, and admit no ledger prefix
or result history. Parent cancellation retains repair. No public namespace or
default was added. Explicit RunContext constructor/derivation semantics remain
an open public review candidate; current normal-profile evidence does not prove
omitted versus explicit-empty provenance or independent peer construction.

Final cohort: 1711 frozen inputs unchanged across 19 stages; 18 passed and
consumer inventory exited 1 solely for the unreferenced default Python parser.
Fresh Source export has 250 files; 251 consumer fixtures include the separate
Linux capture, with 250 candidate callers observed passing. All four type audits
report zero findings: 465 production files / 1472 package types, 1205 public
roots, 278 private roots and 172 package variables. Body inventory retains
51 packages / 22277 declarations / 130 open observations.
Full Go tests, vet and race with atomic coverage passed. Python: 2251 passed,
28 skipped, 96 warnings and 24 subtests in 164.24s. Invariants, 19 scan guards,
five batch guards, one barrier guard and diff checks passed.

Darwin statement coverage: application 89.39% (33557/37539), all Go 89.14%
(33923/38054), Provider 86.45% (1518/1756). Provider coverage is unchanged
from the preceding completed cohort. These are statement observations, not
Python/native C/subprocess/branch/cross-platform or whole-migration coverage.

Resource evidence: the first Source export was stopped at host memory pressure
warning; it is preserved as resource-blocked. After 60 seconds of normal host
pressure, a separate cohort completed with the same limits and no resource stop.
All heavy stages ran serially with nice 10, GOMAXPROCS=2, build parallelism 1,
test parallelism 2, and the 512MiB Go soft memory target. Maximum sampled owned
RSS was 609488 KiB (595.2 MiB); sampled CPU reached 298.3% briefly without the
sustained 250% / 30-second stop condition. The guard is sampled protection, not
an OS hard cap. The original failing native profiles and cancellation regression
remain recorded; no assertion or timeout was relaxed.

[Iteration receipt](docs/audits/go-batch-step-boundary-2026-10-13.json),
[coverage receipt](docs/audits/go-coverage-batch-step-boundary-2026-10-13.json),
[resource controls](docs/audits/validation-resource-controls-2026-10-13.json),
[iteration image](docs/audits/go-batch-step-boundary-infographic-2026-10-13.png)
and [exact image prompt](docs/audits/go-batch-step-boundary-infographic-2026-10-13.prompt.txt).


## Public spill text follow-up — 2026-10-13

Review baseline115f147:25 additional public budget and8 actual AST Agent Source profiles compare
public ToolResultBudget. Original UTF-8 errors precede budget and every effect;
guarded directory creation precedes clock/mask; callback/output faults preserve
partial files and original messages. Result IDs retain Source surrogate code-point
sanitizing and100-character limits. No namespace-count or default changes. The
previous61 profiles remain unchanged. [Evidence](docs/audits/go-public-helper-text-2026-10-13.json).
Broader public/default/host/filesystem/platform/P0/P1/G0–G7 scope remains open.

Final verified cohort:1706 inputs unchanged across20 stages;19 pass, consumer
inventory exits1 only for the unreferenced default parser. Fresh Source249 files;
consumer250 including a separate Linux fixture has249 observed passing candidates.
All33 new Source budget/AST Agent profiles and previous61 helpers pass; old eight
AST Tool/SDK fields remain unchanged. Go full/vet/race+atomic; Python2250 passed,
28 skipped,96 warnings,24 subtests in100.26s. Four type audits remain465 production/
1472 named,1205 public/278 private roots/172 variables withzero findings. Body51
packages/22278 declarations/130 open observations. Invariants,19 scans,18 memory,
one budget-spill andone spill-masking guard and diff pass. Darwin statements:
app89.38% (33553/37538), all89.14%
(33919/38053), Provider86.45%
(1518/1756). No C/subprocess/Python/branch/all-platform coverage claim.
First ordinary cohort failed five AST roots and was stopped during race. New
actual Source loops and substantive raw-hash/transcript repair precede this
separate verified cohort; failed logs/frozen inputs remain. No threshold relaxed
or unchanged retry-to-green. Base unchanged; built-in imagegen highlights Context
preflight/hash and Files directory primitive; Archify9/9, zero errors/warnings.
No new rendered-browser acceptance. Provider observed coverage is86.45% versus86.67% previously: unchanged retry-wait/cancellation spans lose five covered statements and gain one. The exact span delta is retained; no threshold change or percentage-raising retry. Other historical temporal failures and original
full public/default/provider/filesystem/host/platform/performance/release remain open.

## Historical public-helper evidence — 2026-10-13

Review baseline: local main `3269424`; original P0/P1/G0–G7 scope is preserved.
The root namespace inventory remains157 exports:52 name candidates and105
explicit rename/composition candidates after resolving the previous six lookup
omissions. Namespace lookup is not full semantic parity. The original machine
inventory is retained; the [public helper overlay](docs/audits/go-public-helpers-namespace-2026-10-13.json)
records six exact current declarations and the bounded proof scope.

41 actual public memory-helper Source profiles and20 result-budget profiles now
compare typed public Go calls from an external test package. Exact constants,
defaults, zero/negative slicing and thresholds, request text/budgets/purposes,
load events, unchanged transcripts, stored origins, foreign owners and partial
write effects are covered. `agent.TrajectorySchema` already existed; the previous
lookup omitted its alias. `agent.UnknownResult` exposes the existing exact text.
Typed helper inputs have no arbitrary state map or untyped payload.

The twelve README posture rows, s01–s20 curriculum,49 Settings fields,44 HTTP
operations and three SDK producers retain the previous audit's limits. The full
feature CLI's default diagnostics backend still awaits explicit approval. The
SQLite driver approval does not approve that backend. Broader provider IDNA/
custom transport, body observations, temporal/platform/performance/release and
original final acceptance remain unproven.

Frozen verification: 1701 inputs unchanged across20 stages;
19 pass and the consumer inventory exits1 only for the unreferenced default
parser fixture. Fresh Source248 files; consumer inventory249 including the
separate Linux fixture has248 observed passing candidate tests. Go full/vet/
race+atomic pass; Source2248 passed,28 skipped,96 warnings and24 subtests in90.14s.
All19 scans,18 memory guards,one budget-spill andone spill-masking guard pass.
Types465 production files/1472 named,1205 public/278 private roots/172 variables,
zero findings. Body51 packages/22268 declarations/130 open observations; the new
recover observation is transient and discarded, not domain state. Darwin app
statements89.40% (33534/37511), all Go89.15%
(33900/38026), Provider86.67%
(1522/1756). No branch/C/subprocess/Python/all-platform coverage claim.
Built-in imagegen iteration saved with exact prompt; base unchanged. Archify9/9,
zero errors/warnings; no new rendered-browser review. Historical temporal failures
remain unexplained, with no thresholds relaxed; this is a distinct frozen cohort.

[Original inventory](docs/audits/go-public-default-inventory-2026-10-13.json);
[public helper evidence](docs/audits/go-public-helpers-2026-10-13.json).

## Resolved public bindings and their limits

| Public Python name | Public Go counterpart | Current evidence |
|---|---|---|
| `TRAJECTORY_SCHEMA_VERSION` | `agent.TrajectorySchema` | Exact Source value; existing writer uses the same public constant. |
| `UNKNOWN_RESULT` | `agent.UnknownResult` | Exact Source value; existing recovery paths retain the same internal alias. |
| `tool_result_budget` | `agent.ToolResultBudget` | Detached typed messages, bound workspace, explicit defaults, masked disk writes and all-or-original transcript replacement. |
| `select_relevant_memories` | `agent.SelectRelevantMemories` | Explicit bound store/model callback; Source index rules and slicing; initial-list/fallback faults propagate. |
| `prepare_memory_context` | `agent.PrepareMemoryContext` | Explicit enablement and typed load sender; no transcript or automatic-capture mutation. |
| `consolidate_memories` | `agent.ConsolidateMemories` | Explicit caller store and threshold; preserved origins, Source containment and no replacement rollback. |

The native context requires a bound store/workspace and typed callbacks. Caller
callback/store lifetime, serialization and lifecycle locking remain explicit.
Arbitrary Python agents, malformed dictionaries, unusual host stacks and broader
public namespace behavior are not certified by these61 bounded profiles.

## README capability and test index

| Capability | Source default | Python test files | Go test candidates |
|---|---|---|---|
| Async agent loop, workspace tools, session isolation, REST/SSE console | **On** | `test_transcript_contract.py`, `test_two_tenant_isolation.py`, `test_server.py` | `go/agent/runtime_test.go`, `go/httpapi/server_test.go` |
| Prompt caching and stuck detection | **On** | `test_caching.py`, `test_stuck.py` | `go/agent/loop_contract_test.go` |
| Local trajectory recording | **On** | `test_trajectory.py`, `test_trajectory_ownership.py` | `go/launcher/trajectory_test.go` |
| Comprehensive s09–s20 feature bundle | **Off** | `test_features.py` | `go/agent/manager_features_test.go`, `go/launcher/features_test.go` |
| HTTP authentication | **Off on loopback** | `test_auth.py` | `go/httpapi/server_test.go` |
| Sandbox, secret registry, SQLite state | **Null boundaries** | `test_sandbox.py`, `test_storage.py`, `test_tool_pipeline.py` | `go/sandbox/contracts_test.go`, `go/sqlitestate/store_test.go`, `go/agent/gate_test.go` |
| Owner-scoped skills, memory, and personal-skill publication | **Off** | `test_user_resource_lifecycle.py`, `test_memory_tenant_isolation.py` | `go/userresources/resolver_test.go`, `go/launcher/memory_test.go` |
| Token-efficiency pipeline and semantic code tools | **Off** | `test_token_efficiency.py`, `test_ast_context.py` | `go/efficiency/request_test.go`, `go/launcher/ast_test.go` |
| Guardian approval reviewer | **Off** | `test_guardian.py`, `test_guardian_wiring.py` | `go/launcher/guardian_test.go` |
| Typed decisions: choice, score, and noul | **Off, including the full feature bundle** | `test_decisions.py`, `test_decision_replay.py` | `go/decisions/contracts_test.go`, `go/launcher/decisions_test.go` |
| Declarative workflow MVP | **Off, process-local** | `test_workflows.py`, `test_workflow_routes.py` | `go/workflows/engine_test.go`, `go/launcher/workflows_test.go` |
| Verified execute → verify → fold loop | **Library-only** | `test_verified_loop_service.py`, `test_verified_shadow.py` | `go/verifiedloop/service_test.go` |

These are verified paths and candidate tests, not proof of every feature field,
default, lifecycle, public caller or inter-feature combination. Full feature
composition keeps workflows, AST and decisions independent; the diagnostics
backend is the known default CLI gap.

## Root export inventory

| Python export | Source module | Go namespace candidates | Evidence status |
|---|---|---|---|
| `DecisionError` | `decisions` | `decisions.Error` | Rename/composition candidate; semantic review required |
| `DecisionValidationError` | `decisions` | `decisions.ValidationError` | Rename/composition candidate; semantic review required |
| `DecisionProvider` | `decisions` | `decisions.Provider` | Rename/composition candidate; semantic review required |
| `DecisionRequest` | `decisions` | `decisions.Request` | Rename/composition candidate; semantic review required |
| `DecisionResult` | `decisions` | `decisions.Result` | Rename/composition candidate; semantic review required |
| `JevDecisionProvider` | `decisions` | `decisions.JevProvider` | Rename/composition candidate; semantic review required |
| `LLMDecisionProvider` | `decision_llm` | `agent.LLMDecisionProvider` | Name candidate; semantic review required |
| `validate_result` | `decisions` | `decisions.ValidateResult` | Name candidate; semantic review required |
| `install_decisions` | `decision_tools` | `agent.ManagerServices`, `agent.RuntimeConfig`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `Agent` | `agent` | `agent.NewRuntimeSession`, `agent.Session` | Rename/composition candidate; semantic review required |
| `AgentSession` | `session` | `agent.ManagedSession` | Rename/composition candidate; semantic review required |
| `SessionManager` | `manager` | `agent.SessionManager` | Name candidate; semantic review required |
| `Settings` | `config` | `config.Settings` | Name candidate; semantic review required |
| `load_settings` | `config` | `config.Load` | Rename/composition candidate; semantic review required |
| `build_client` | `config` | `launcher.New`, `provider.New` | Rename/composition candidate; semantic review required |
| `TrajectoryStore` | `trajectory` | `trajectory.New`, `trajectory.Store` | Rename/composition candidate; semantic review required |
| `TRAJECTORY_SCHEMA_VERSION` | `trajectory` | `agent.TrajectorySchema` | Explicit candidate; bounded public helper evidence |
| `RunContext` | `run_context` | `agent.RunContext` | 70 actual Source constructor/derivation and live tool/event cases; typed text/capability scope only; arbitrary dataclass overrides and non-text inputs open |
| `EXPLICIT_HUMAN` | `run_context` | `agent.AuthorityExplicitHuman` | Rename/composition candidate; semantic review required |
| `PEER_AGENT` | `run_context` | `agent.AuthorityPeerAgent` | Rename/composition candidate; semantic review required |
| `UNTRUSTED` | `run_context` | `agent.AuthorityUntrusted` | Rename/composition candidate; semantic review required |
| `WORKFLOW_LAUNCH` | `run_context` | `agent.CapabilityWorkflowLaunch` | Rename/composition candidate; semantic review required |
| `WORKFLOW_MANAGE` | `run_context` | `agent.CapabilityWorkflowManage` | Rename/composition candidate; semantic review required |
| `ActionRecord` | `actions` | `agent.ActionRecord` | Name candidate; semantic review required |
| `ActionJournalConflict` | `actions` | `agent.ActionJournalConflict` | Name candidate; semantic review required |
| `InMemoryActionJournal` | `actions` | `agent.InMemoryActionJournal` | Name candidate; semantic review required |
| `DurableActionJournal` | `actions` | `agent.StoredActionJournal` | Rename/composition candidate; semantic review required |
| `UNKNOWN_RESULT` | `actions` | `agent.UnknownResult` | Explicit candidate; bounded public helper evidence |
| `Tool` | `registry` | `agent.ToolDefinition` | Rename/composition candidate; semantic review required |
| `ToolRegistry` | `registry` | `agent.ToolCatalog` | Rename/composition candidate; semantic review required |
| `ToolCatalogSnapshot` | `registry` | `agent.ToolCatalogSnapshot` | Name candidate; semantic review required |
| `ToolContext` | `registry` | `agent.ToolAuthority`, `agent.ToolCall` | Rename/composition candidate; semantic review required |
| `ToolCall` | `registry` | `agent.ToolCall` | Name candidate; semantic review required |
| `Hook` | `registry` | `agent.AfterHook`, `agent.BeforeHook`, `agent.GuardHook`, `agent.ResultObserver` | Rename/composition candidate; semantic review required |
| `Hooks` | `registry` | `agent.GateHooks` | Rename/composition candidate; semantic review required |
| `PermissionHook` | `permissions` | `agent.PermissionPolicy`, `agent.ToolGate` | Rename/composition candidate; semantic review required |
| `PermissionRule` | `permissions` | `agent.PermissionRule` | Name candidate; semantic review required |
| `default_hooks` | `permissions` | `agent.DefaultPermissionPolicy`, `agent.NewToolGate` | Rename/composition candidate; semantic review required |
| `TokenAuth` | `auth` | `httpapi.TokenAuth` | Name candidate; semantic review required |
| `NullAuth` | `auth` | `httpapi.NullAuth` | Name candidate; semantic review required |
| `Principal` | `auth` | `httpapi.Principal` | Name candidate; semantic review required |
| `load_auth` | `auth` | `httpapi.AuthFromEnvironment` | Rename/composition candidate; semantic review required |
| `build_id` | `identity` | `launcher.CurrentBuild` | Rename/composition candidate; semantic review required |
| `runtime_identity` | `identity` | `launcher.Inspect` | Rename/composition candidate; semantic review required |
| `audit` | `audit` | `audit.Check` | Rename/composition candidate; semantic review required |
| `render_audit` | `audit` | `audit.Render` | Rename/composition candidate; semantic review required |
| `Finding` | `audit` | `audit.Finding` | Name candidate; semantic review required |
| `Harness` | `harness` | `agent.ManagerServices`, `agent.RuntimeConfig`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `Compactor` | `compaction` | `agent.Compactor` | Name candidate; semantic review required |
| `DefaultCompactor` | `compaction` | `agent.DefaultCompactor` | Name candidate; semantic review required |
| `CachePolicy` | `caching` | `agent.CachePolicy` | Name candidate; semantic review required |
| `DefaultCachePolicy` | `caching` | `agent.DefaultCachePolicy` | Name candidate; semantic review required |
| `NullCachePolicy` | `caching` | `agent.NullCachePolicy` | Name candidate; semantic review required |
| `runtime_facts` | `prompts` | `agent.SystemContext` | Rename/composition candidate; semantic review required |
| `runtime_facts_injector` | `caching` | `agent.MessageInjector` | Rename/composition candidate; semantic review required |
| `StuckDetector` | `stuck` | `agent.StuckDetector` | Name candidate; semantic review required |
| `DefaultStuckDetector` | `stuck` | `agent.DefaultStuckDetector` | Name candidate; semantic review required |
| `NullStuckDetector` | `stuck` | `agent.NullStuckDetector` | Name candidate; semantic review required |
| `StuckSignal` | `stuck` | `agent.StuckSignal` | Name candidate; semantic review required |
| `StuckThresholds` | `stuck` | `agent.StuckThresholds` | Name candidate; semantic review required |
| `ToolStep` | `stuck` | `agent.ToolStep` | Name candidate; semantic review required |
| `Sandbox` | `sandbox` | `shell.Sandbox` | Name candidate; semantic review required |
| `ConfineSandbox` | `sandbox` | `sandbox.ConfineSandbox` | Explicit Linux backend, shared helper |
| `SeatbeltSandbox` | `sandbox` | `sandbox.SeatbeltSandbox` | Rename/composition candidate; semantic review required |
| `NullSandbox` | `sandbox` | `sandbox.NullSandbox` | Rename/composition candidate; semantic review required |
| `default_sandbox` | `sandbox` | `sandbox.NewDefault` | Rename/composition candidate; semantic review required |
| `SecretRegistry` | `secrets` | `secrets.Registry` | Rename/composition candidate; semantic review required |
| `NullSecretRegistry` | `secrets` | `secrets.Null` | Rename/composition candidate; semantic review required |
| `DEFAULT_SECRET_PATTERNS` | `secrets` | `secrets.DefaultPatterns` | Rename/composition candidate; semantic review required |
| `MASK` | `secrets` | `secrets.Mask` | Name candidate; semantic review required |
| `StateStore` | `storage` | `agent.StateStore` | Name candidate; semantic review required |
| `SQLiteStateStore` | `storage` | `sqlitestate.Store` | Rename/composition candidate; semantic review required |
| `NullStateStore` | `storage` | `agent.StateStore` | Rename/composition candidate; semantic review required |
| `SessionRecord` | `storage` | `agent.SessionRecord` | Name candidate; semantic review required |
| `StorageSchemaError` | `storage` | `sqlitestate.SchemaError` | Rename/composition candidate; semantic review required |
| `STORAGE_SCHEMA_VERSION` | `storage` | `sqlitestate.SchemaVersion` | Rename/composition candidate; semantic review required |
| `UserResourceResolver` | `user_resources` | `userresources.Resolver` | Rename/composition candidate; semantic review required |
| `UserResources` | `user_resources` | `userresources.Resources` | Rename/composition candidate; semantic review required |
| `LayeredSkillLoader` | `skills` | `skills.LayeredCatalog` | Rename/composition candidate; semantic review required |
| `SkillLoader` | `skills` | `skills.Catalog` | Rename/composition candidate; semantic review required |
| `Toolset` | `tools` | `shell.Executor`, `workspace.Files` | Rename/composition candidate; semantic review required |
| `CommandResult` | `tools` | `shell.Result` | Rename/composition candidate; semantic review required |
| `TodoManager` | `agent` | `agent.TodoManager` | Name candidate; semantic review required |
| `default_registry` | `builtins` | `agent.NewWorkspaceToolCatalog` | Rename/composition candidate; semantic review required |
| `explore_registry` | `builtins` | `agent.CapabilityRoleToolPolicy` | Rename/composition candidate; semantic review required |
| `worker_registry` | `builtins` | `agent.CapabilityRoleToolPolicy` | Rename/composition candidate; semantic review required |
| `full_registry` | `builtins` | `agent.ManagerConfig`, `agent.ManagerServices` | Rename/composition candidate; semantic review required |
| `default_injectors` | `builtins` | `agent.ManagerServices`, `agent.RuntimeConfig` | Rename/composition candidate; semantic review required |
| `default_system_builder` | `prompts` | `agent.DefaultSystemBuilder` | Name candidate; semantic review required |
| `sections_builder` | `prompts` | `agent.SystemBuilder` | Rename/composition candidate; semantic review required |
| `estimate_tokens` | `compaction` | `agent.EstimateTokens` | Name candidate; semantic review required |
| `microcompact` | `compaction` | `agent.MicroCompact` | Name candidate; semantic review required |
| `snip_compact` | `compaction` | `agent.SnipCompact` | Name candidate; semantic review required |
| `tool_result_budget` | `compaction` | `agent.ToolResultBudget` | Explicit candidate; bounded public helper evidence |
| `AstContextConfig` | `ast_context` | `astcontext.Config` | Rename/composition candidate; semantic review required |
| `AstContextProbe` | `ast_context` | `astcontext.Probe` | Rename/composition candidate; semantic review required |
| `AstContextResult` | `ast_context` | `astcontext.Result` | Rename/composition candidate; semantic review required |
| `AstOutlineAdapter` | `ast_context` | `astcontext.Adapter` | Rename/composition candidate; semantic review required |
| `install_ast_context_tools` | `ast_context` | `agent.ManagerServices`, `agent.RuntimeConfig` | Rename/composition candidate; semantic review required |
| `ComponentDescriptor` | `token_efficiency` | `efficiency.Descriptor` | Rename/composition candidate; semantic review required |
| `ComponentStage` | `token_efficiency` | `efficiency.Stage` | Rename/composition candidate; semantic review required |
| `Lossiness` | `token_efficiency` | `efficiency.Lossiness` | Name candidate; semantic review required |
| `OptimizationMode` | `token_efficiency` | `efficiency.Mode` | Rename/composition candidate; semantic review required |
| `OptimizationStatus` | `token_efficiency` | `efficiency.Status` | Rename/composition candidate; semantic review required |
| `OptimizationReceipt` | `token_efficiency` | `efficiency.Receipt` | Rename/composition candidate; semantic review required |
| `MaskedObservation` | `token_efficiency` | `efficiency.MaskedObservation` | Name candidate; semantic review required |
| `MaskedRawArtifactStore` | `token_efficiency` | `efficiency.RawStore` | Rename/composition candidate; semantic review required |
| `ObservationReducer` | `token_efficiency` | `efficiency.ObservationReducer` | Name candidate; semantic review required |
| `RequestContext` | `token_efficiency` | `efficiency.RequestContext` | Name candidate; semantic review required |
| `RequestContextOptimizer` | `token_efficiency` | `efficiency.RequestOptimizer` | Rename/composition candidate; semantic review required |
| `ResponsePolicy` | `token_efficiency` | `efficiency.ResponsePolicy` | Name candidate; semantic review required |
| `TokenEfficiencyRegistry` | `token_efficiency` | `efficiency.Registry` | Rename/composition candidate; semantic review required |
| `TokenEfficiencyRuntime` | `token_efficiency` | `efficiency.Runtime` | Rename/composition candidate; semantic review required |
| `DeterministicLosslessReducer` | `token_efficiency` | `efficiency.DeterministicLosslessReducer` | Name candidate; semantic review required |
| `ConciseResponsePolicy` | `token_efficiency` | `efficiency.ConciseResponsePlanner` | Rename/composition candidate; semantic review required |
| `ConciseResponsePolicySettings` | `token_efficiency` | `efficiency.StableResponseSettings` | Rename/composition candidate; semantic review required |
| `install_token_efficiency_tools` | `token_tools` | `agent.InstallTokenArtifactTool` | Rename/composition candidate; semantic review required |
| `RoleToolPolicy` | `tool_policy` | `agent.RoleToolPolicy` | Name candidate; semantic review required |
| `CapabilityRoleToolPolicy` | `tool_policy` | `agent.CapabilityRoleToolPolicy` | 34 public selections, seven actual children and six invalid tool-capability registrations captured; declared text profiles only; actual selection/child effects and complete required gates pass |
| `DefaultRecovery` | `recovery` | `agent.DefaultRecovery` | Name candidate; semantic review required |
| `DirectRecovery` | `recovery` | `agent.DirectRecovery` | Name candidate; semantic review required |
| `TaskStore` | `tasks` | `tasks.Store` | Rename/composition candidate; semantic review required |
| `install_tasks` | `tasks` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `BackgroundManager` | `background` | `background.Manager` | Rename/composition candidate; semantic review required |
| `install_background` | `background` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `background_injector` | `background` | `agent.MessageInjector` | Rename/composition candidate; semantic review required |
| `is_slow_operation` | `background` | `background.IsSlowOperation` | Name candidate; semantic review required |
| `should_run_background` | `background` | `background.ShouldRunBackground` | Name candidate; semantic review required |
| `MemoryStore` | `memory` | `memory.Store` | Rename/composition candidate; semantic review required |
| `install_memory` | `memory` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `memory_system_builder` | `memory` | `agent.SystemBuilder` | Rename/composition candidate; semantic review required |
| `select_relevant_memories` | `memory` | `agent.SelectRelevantMemories` | Explicit candidate; bounded public helper evidence |
| `prepare_memory_context` | `memory` | `agent.PrepareMemoryContext` | Explicit candidate; bounded public helper evidence |
| `consolidate_memories` | `memory` | `agent.ConsolidateMemories` | Explicit candidate; bounded public helper evidence |
| `CronScheduler` | `cron` | `cron.Scheduler` | Rename/composition candidate; semantic review required |
| `install_cron` | `cron` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `MessageBus` | `teams` | `teams.Bus` | Rename/composition candidate; semantic review required |
| `ProtocolState` | `teams` | `teams.ProtocolState` | Name candidate; semantic review required |
| `install_teams` | `teams` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `team_injector` | `teams` | `agent.MessageInjector` | Rename/composition candidate; semantic review required |
| `worktree_workspace_factory` | `worktrees` | `agent.WorktreeWorkspaceFactory` | Name candidate; semantic review required |
| `remove_worktree` | `worktrees` | `worktrees.Manager.Remove` | Rename/composition candidate; semantic review required |
| `WorktreeManager` | `worktrees` | `worktrees.Manager` | Rename/composition candidate; semantic review required |
| `install_worktrees` | `worktrees` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `MCPClient` | `mcp` | `agent.MCPClient` | Name candidate; semantic review required |
| `InProcessMCP` | `mcp` | `mcp.InProcessClient` | Rename/composition candidate; semantic review required |
| `StdioMCP` | `mcp` | `mcp.StdioClient` | Rename/composition candidate; semantic review required |
| `install_mcp` | `mcp` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
| `register_mcp` | `mcp` | `agent.MCPRegistry.Register` | Rename/composition candidate; semantic review required |
| `WorkflowDefinition` | `workflows` | `workflows.Definition` | Rename/composition candidate; semantic review required |
| `WorkflowNode` | `workflows` | `workflows.Node` | Rename/composition candidate; semantic review required |
| `WorkflowRun` | `workflows` | `workflows.WorkflowRun` | Name candidate; semantic review required |
| `WorkflowEngine` | `workflows` | `workflows.WorkflowEngine` | Name candidate; semantic review required |
| `WorkflowService` | `workflows.service` | `agent.WorkflowService` | Rename/composition candidate; semantic review required |
| `WorkflowLaunchResult` | `workflows.service` | `agent.WorkflowLaunchResult` | Rename/composition candidate; semantic review required |
| `FreshAgentRunner` | `workflows` | `agent.FreshWorkflowRunner` | Rename/composition candidate; semantic review required |
| `InMemoryWorkflowStore` | `workflows` | `workflows.InMemoryStore` | Rename/composition candidate; semantic review required |
| `install_workflows` | `workflows.tools` | `agent.ManagerServices`, `launcher.Options` | Rename/composition candidate; semantic review required |
