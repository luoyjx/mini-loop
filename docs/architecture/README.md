# Focused architecture views

The canonical whole-system model remains the Mermaid in the repository
[README](../../README.md) and the generated
[interactive system map](../mini-loop-system.architecture.html). The large
[layered base image](../mini-loop-layered-architecture.png) is an overview and
navigation aid, not the preferred surface for reading individual labels.

These focused views split that overview by runtime or deployment path. They do
not introduce new components, connections, defaults, persistence claims, or
authority boundaries.

| View | Scope | Interactive | PNG preview | Editable source |
| --- | --- | --- | --- | --- |
| Python core | Entry, authority, session, agent, context, tools and state | [HTML](python-core.html) | [PNG](python-core.png) | [JSON](python-core.architecture.json) |
| Rust core | CLI, HTTP/SSE, session, approvals, model, store and Linux helper | [HTML](rust-core.html) | [PNG](rust-core.png) | [JSON](rust-core.architecture.json) |
| Go runtime | Managed runtime, context, tool gate, child agents and evidence | [HTML](go-runtime.html) | [PNG](go-runtime.png) | [JSON](go-runtime.architecture.json) |
| Deep Agents server | Authenticated API, queue, worker, graph and persistence | [HTML](deepagents-server.html) | [PNG](deepagents-server.png) | [JSON](deepagents-server.architecture.json) |
| Temporal prototype | Default-off prototype workflow, activities and fixture | [HTML](temporal-prototype.html) | [PNG](temporal-prototype.png) | [JSON](temporal-prototype.architecture.json) |
| Current Task server | Production API, Temporal History, Workflow, Activity and trace | [HTML](task-server.html) | [PNG](task-server.png) | [JSON](task-server.architecture.json) |
| Go personal assistant | Channel, remote channels, fleet host, store, routing, workers, tools and connector | [HTML](personal-assistant.html) | [PNG](personal-assistant.png) | [JSON](personal-assistant.architecture.json) |

Use the HTML artifacts for zooming, path tracing, light/dark themes and export.
Use the PNGs for quick previews in Markdown or review tools. Regenerate each
HTML artifact from its adjacent `*.architecture.json`; do not hand-edit the
generated HTML.

The Rust view was added on 2026-12-27 and passed all nine showcase checks.
The standalone SVG and its matching section in the system map were inspected in Chrome.

The original six specifications were validated with Archify's `showcase` profile against
repository revision `16ee882d9761d9b2c81e17214821da97e6e443b8`. Each passed
all nine layout checks with zero errors and zero warnings. Visual inspection used
the committed 1800 px PNG renders.

After D10 added the opt-in Telegram, Discord and email channels, the Go
personal-assistant view was revalidated against revision
`dbaf48affe5889ebfc991208b28480853c4c53c2`. It passed all nine checks with zero
errors and zero warnings. Its 1800 px PNG was re-rendered from a 900 px
dark-theme viewport at 2x.

After D11 added the opt-in multi-tenant fleet host, the Go personal-assistant
view was revalidated against revision
`bb03f225bb64d695f07355e299b37897bbd962c8`. It passed all nine checks with zero
errors and zero warnings, and Archify verified its 23 source references at that
revision. Its 1800 px PNG was re-rendered from a 900 px dark-theme viewport at
2x.

After D12 added the push relay, the long-poll page and one-transaction turn
settlement, the Go personal-assistant view was revalidated against revision
`2e4d0619093acdbe70df418e08fa3668bd360796`. It gained a Push Relay node and a
dashed wake-hint edge to the fleet host. It passed all nine checks with zero
errors and zero warnings, and Archify verified its 26 source references at that
revision. Its 1800 px PNG was re-rendered from a 900 px dark-theme viewport at
2x, and no node's text leaves its box.

After D13 let several fleet processes serve one data directory, the Go
personal-assistant view was revalidated against revision
`5721b3c118ab7faf00178039315c56264b60192b`. The Fleet Host node names the
opt-in nodes and cites `fleet_cluster.go`. The view passed all nine checks with
zero errors and zero warnings, and Archify verified its 26 source references at
that revision. Its 1800 px PNG was re-rendered from a 900 px dark-theme
viewport at 2x, and no node's text leaves its box.

After D14 put the fleet's registry and tenants in PostgreSQL, the Go
personal-assistant view was revalidated against revision
`97391eb305d0ec38e9db8b52bcbff59df0055405`. It gains an opt-in PostgreSQL node,
citing `fleet_db.go` and `fleet_vault.go`, and a dashed checkpoint edge from
the Fleet Host. The view passed all nine checks with zero errors and zero
warnings. Its 1800 px PNG was re-rendered from a 900 px dark-theme viewport at
2x, and no node's text leaves its box.

After D15 spread the tenants' pages over shards and moved absent tenants to an
archive store, the Go personal-assistant view was revalidated against revision
`6b57d05b4f814bf85aaf26ccdffe676ab0d2a67c`. The PostgreSQL node is now Fleet
Storage, "opt-in · shards + archive", and cites `fleet_vault.go`,
`fleet_shards.go` and `fleet_cold.go`: a node may cite three files, so
`fleet_db.go` is no longer among them. Its edge from the Fleet Host reads
"checkpoints · tiers". The view passed all nine checks with zero errors and
zero warnings, and Archify verified its 29 source references at that revision.
Its 1800 px PNG was re-rendered from a 900 px dark-theme viewport at 2x, and no
node's text leaves its box.

After D16 kept the bulk of a tenant's large files in the archive store, the Go
personal-assistant view was revalidated against revision
`22b59f5cc513a174c0828cd5548da7fc0ac60f98`. Only its subtitle changed: cold
tenants and large files go to the archive store. Fleet Storage keeps its three
sources, and its edge from the Fleet Host, "checkpoints · tiers", now covers the
tier by size as well as by age. The view passed all nine checks with zero
errors and zero warnings, and Archify verified its 29 source references at that
revision. Its 1800 px PNG was re-rendered from a 900 px dark-theme viewport at
2x, and no node's text leaves its box.
