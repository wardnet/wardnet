# Wardnet — Development guide

This guide covers how to build and run Wardnet, and how the project is put together. For the contribution process — reporting bugs, the PR flow, review expectations, licensing — see [CONTRIBUTING.md](../CONTRIBUTING.md). For the project overview and user-facing install instructions, see the [README](../README.md).

## Project status

Wardnet is in active development. The first stable release, [`2026.07.00`](https://github.com/wardnet/wardnet/releases/tag/v2026.07.00), shipped in July 2026 (see [`CALVER`](../CALVER)). It is daily-driven: a Raspberry Pi CM5 running Wardnet is the gateway for my own home LAN, on the same signed release you'd install. It's still a young project, so expect to read the source occasionally if you hit rough edges. Roadmap, known bugs, and feature ideas are tracked as [GitHub issues](https://github.com/wardnet/wardnet/issues) and grouped by [milestones](https://github.com/wardnet/wardnet/milestones); cross-cutting work lives in pinned umbrella issues.

### What works today

- WireGuard tunnel CRUD with NordVPN provider integration, on-demand interface bring-up and idle teardown
- Per-device routing policy (direct / specific tunnel / network default), applied via `ip rule` source routing + nftables
- DNS leak prevention on tunnel-routed devices: upstream queries egress via the tunnel using a `SO_BINDTODEVICE`-bound socket
- Built-in DHCP server with leases, static reservations, and conflict detection
- Built-in DNS server with network-wide ad blocking, allowlist, custom rules, per-device filter profiles, and a per-device kill switch that logs what it would have blocked
- Local/authoritative DNS with conditional forwarding
- Network Zones with nftables-enforced egress and admin-UI gating, optional per-zone subnets and member isolation
- Device detection (ARP, OUI lookup, departure tracking, randomised-MAC detection)
- Daemon-owned TLS with automatic certificate renewal
- Daemon-side auto-update with signature verification and crash-loop rollback, across stable/beta/edge channels
- Three-layer watchdog: health monitor, health-gated `sd_notify` soft restart, and an ungated `/dev/watchdog` hard reboot
- Encrypted backup and restore
- Admin site, User PWA, and Admin mobile PWA, with Web Push notifications
- Stats pipeline with time-series and top-N queries; live DNS query log
- REST + WebSocket API with session + API-key auth
- `wctl` CLI and a Go SDK, with tabular and `--json` output on every command
- OpenTelemetry trace/log/metric export and Pyroscope continuous profiling (opt-in)
- Signed releases via tag-driven CI, published on GitHub Releases and mirrored at [`wardnet.network/releases/`](https://wardnet.network)

### What's not done yet

- Gateway resilience beyond the watchdog (e.g. keepalived failover)
- Scheduled routing
- IPv6 across the routing path (policy routing is IPv4-only today)

### Known caveats when in use

- Switching a device between routing targets flushes conntrack and injects a short-lived TCP RST rule so stale sockets die immediately rather than hanging for 30–60s. It is a mitigation, not a cure: a device that doesn't retransmit inside the ~1.5s window can still wait out its own TCP timeout. See [#77](https://github.com/wardnet/wardnet/issues/77).
- Network Zone enforcement acts on traffic Wardnet routes. On a flat shared subnet, same-subnet peer-to-peer traffic never reaches Wardnet and so is not gated — that is the access point's job, or the per-zone-subnet isolation rung. See [ADR 0019](adr/0019-network-zone-enforcement.md).
- Conntrack flushing shells out to the `conntrack` binary; without it installed, routing changes still apply but existing flows may linger on the previous path.

## Architecture

```
source/
├── daemon/                 # Rust workspace
│   └── crates/
│       ├── wardnet-common/    # Shared types (devices, tunnels, routing, DHCP, DNS, update, events, API DTOs, config)
│       ├── wardnetd-data/     # Data access layer (repository traits + SQLite implementations, migrations, keystore)
│       ├── wardnetd-services/ # Business logic layer (auth, device, tunnel, DHCP, DNS, routing, system, logging, VPN)
│       ├── wardnetd-api/      # HTTP API layer (axum handlers, middleware, state)
│       ├── wardnetd/          # Daemon binary (Linux-specific backends + startup)
│       └── wardnetd-mock/     # Local dev binary (full API, no-op network backends, in-memory SQLite)
├── sdk/
│   ├── wardnet-js/        # @wardnet/js — TypeScript SDK (browser + Node)
│   └── wardnet-go/        # wardnet.network/go — Go SDK (hand-crafted public API over an internal generated REST client)
├── wctl/                  # github.com/wardnet/wardnet/source/wctl — Cobra CLI built on the Go SDK
├── web-ui/                # React 19 + TypeScript frontend (embedded into daemon via rust-embed)
└── site/                  # Public marketing site (wardnet.network) + release manifests
```

### Daemon (`wardnetd`)

Layered architecture with dependency injection via traits. Every boundary is a trait, including infrastructure (`TunnelInterface`, `KeyStore`, `EventPublisher`, `FirewallManager`, `PolicyRouter`, `CommandExecutor`, `PacketCapture`, `DhcpSocket`, `NordVpnApi`, etc.) so unit tests can stub any dependency.

```
wardnetd (main.rs)   →  wires real Linux backends, calls init_services(), starts axum server
                              │
wardnetd-api         │  AppState + Axum router: thin handlers, extract request, call service
                              ↓
wardnetd-services    │  Service structs implementing traits (AuthService, DeviceService, ...)
                              ↓
wardnetd-data        │  RepositoryFactory + repository traits (AdminRepository, DeviceRepository, ...)
                              ↓
SQLite               │  Parameterised queries only (`.bind()`), never string interpolation

wardnet-common       ─  Shared types, config, events — referenced by all crates above
wardnetd-mock        ─  Dev binary: same wardnetd-api/services/data stack, no-op Linux backends
```

- **Handlers never touch the database** — they call services; services call repositories.
- **Every service method enforces authentication** as its first operation (`auth_context::require_admin()?` or `require_authenticated()?`).
- **Background tasks** (idle tunnel teardown, DHCP cleanup, DNS runner, update checker) wrap service calls in `auth_context::with_context(...)` to establish a system identity (`admin_id: Uuid::nil()`).

### Web UI

React 19 + Vite 8 + Tailwind CSS 4 + TanStack Query 5 + React Router 7. Component layering:

- `core/ui/` — shadcn/ui primitives; never modify directly, re-pull via shadcn CLI.
- `compound/` — compositions of core components; props only, no API calls.
- `features/` — use-case views; data via props + callbacks, no direct service calls.
- `layouts/` — page shells with navigation.
- `pages/` — route-level; wire TanStack Query hooks to feature components.

All business logic lives in `@wardnet/js`. Components are pure presentation. Hooks in `src/hooks/` bridge the SDK and React.

## Tech stack

| Component       | Technology                                                    |
|-----------------|---------------------------------------------------------------|
| Daemon          | Rust 1.100, axum 0.8, SQLite (sqlx 0.8)                        |
| Web UI          | React 19, TypeScript 5.9, Vite 8, Tailwind CSS 4              |
| SDK             | TypeScript 5.9, zero runtime dependencies, native `fetch`     |
| Package manager | Yarn 4 (via Corepack)                                         |
| Auth            | argon2id (passwords / API keys), SHA-256 (session tokens)     |
| Tunnels         | WireGuard (Linux kernel module)                               |
| DNS             | hickory-dns                                                   |
| DHCP            | dhcproto                                                      |
| Observability   | OpenTelemetry (traces/logs/metrics), Pyroscope (profiling)    |
| Targets         | `aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-gnu`       |

## Getting started

### Prerequisites

- Rust 1.100+ (pinned via `rust-toolchain.toml`)
- Node.js 25+
- Yarn 4 (enabled via `corepack enable`)
- **Daemon checks on macOS**: Podman or Docker. The daemon uses Linux-only kernel interfaces (netlink, rtnetlink) and cannot compile natively on macOS — `make check-daemon` runs checks inside a Linux container automatically.

### First-time setup

```sh
make init
```

Installs yarn dependencies for the SDK, web UI, and marketing site. The Rust toolchain is pinned via `rust-toolchain.toml`; cross-compilation for `aarch64-unknown-linux-gnu` is exercised by CI when building release artefacts.

### Build

```sh
make build           # web UI + daemon (host target)
make build-web       # web UI only
make build-daemon    # daemon only (host target)
make image           # build the production container image (downloads latest release)
make image-multiarch # build linux/amd64 + linux/arm64 production images via buildx
```

### Run locally

```sh
make run-dev       # runs wardnetd-mock + web UI dev server, browser opens to localhost:7412
```

The mock daemon serves the full API with no-op network backends and an in-memory SQLite database seeded with demo devices and tunnels. Useful for UI work without touching real infrastructure. To exercise the real Linux backends (WireGuard, DHCP, DNS), run the production image — see the [README](../README.md) for the `docker run` requirements.

### Checks

```sh
make check          # all (SDK + web + site + daemon — format, lint, type-check, tests)
make check-web      # web UI typecheck + lint + format
make check-site     # public site typecheck + format + tests
make check-daemon   # daemon format + clippy + tests (auto: native on Linux, container on macOS)
make check-sdk      # SDK typecheck + format
make coverage-daemon  # line-coverage summary (same container auto-detection)
```

Run `make check` locally before every `git push`. CI runs the same targets.

### Direct commands

```sh
cd source/daemon && cargo build                         # daemon build (Linux only)
cd source/daemon && cargo test --workspace              # daemon tests
cd source/daemon && cargo clippy --all-targets -- -D warnings
cd source/web-ui && yarn dev                            # web UI dev server (port 7412)
cd source/web-ui && yarn build                          # web UI production build
cd source/sdk/wardnet-js && yarn type-check             # SDK check
cd source/site && yarn dev                              # marketing site
```

### `wctl` — CLI

```sh
cd source/wctl && go build ./... && go test ./...   # build + test the CLI
cd source/wctl && go run ./cmd/wctl status         # run against the daemon in ~/.config/wardnet/wctl.toml
cd source/sdk/wardnet-go && go test ./...          # Go SDK the CLI is built on
```

`source/wctl` consumes the SDK through a `replace wardnet.network/go =>
../sdk/wardnet-go` directive, so local SDK edits are picked up without a
publish step.

Every command takes `--json`, so anything the admin UI shows is also
scriptable: `status`, `devices`, `tunnels`, `dns`, `dhcp`, `logs`, `system`,
`update`, and `backup`. Two of those have shapes worth knowing:

- `wctl logs` writes the stored log file to stdout; `wctl logs --follow`
  streams live entries to **stderr** until interrupted, leaving stdout free
  for the surrounding pipeline. `--level` and `--target` filter the live
  stream server-side.
- The `dns` blocklist, allowlist, and rule subcommands are scoped to a DNS
  filter profile. `--profile` takes a name or an ID and defaults to
  `Ad Blocking`, so `wctl dns blocklists list` shows the same lists as the
  admin UI's Ad Blocking page.

Outside consumers `go get wardnet.network/go`, which resolves through a
generated mirror. Go finds a module by subtracting the `go-import` meta tag's
root-path from the module path, so a module named `wardnet.network/go` has to
sit at the *root* of the repository it is fetched from — a subdirectory of this
monorepo cannot be named. So `release-go-sdk.yml` force-pushes
`source/sdk/wardnet-go` to [wardnet/wardnet-go](https://github.com/wardnet/wardnet-go)
with `git subtree split` on every SDK release, and
`source/marketing-site/public/go/index.html` serves the meta tag pointing there.

That mirror is generated and read-only — issues, wiki, projects, discussions,
and pull requests are all disabled on it, and its `main` is overwritten on
every release. Never commit to it; edit `source/sdk/wardnet-go` here.

**The SDK carries its own version**, in `source/sdk/wardnet-go/VERSION`, and it
is *not* the daemon's CalVer. It also releases on its own cadence: bump that
file, merge, then push a `wardnet-go@x.y.z` tag matching it — the same shape as
`@wardnet/js@x.y.z`. The daemon's `v<CalVer>` tag does not publish the SDK, so
an SDK-only fix ships without waiting for a daemon release. The publish job
fails if the tag and the VERSION file disagree, and fails if that version is
already on the mirror.

Keeping the SDK off CalVer is not bookkeeping preference — Go's semantic import versioning
requires any module at major ≥ 2 to end its path in `/vN`, so a CalVer version
like `2026.08.00` (major 2026) would demand `module wardnet.network/go/v2026`,
an import path that changes every January. Staying on `0.x` keeps the path
stable, which is exactly why `k8s.io/client-go` is versioned `v0.x.y`. The
publish job refuses to run if VERSION reaches major ≥ 2 without a matching
suffix in `go.mod`.

Release tags on the mirror are immutable, enforced by a repository ruleset.
This is not just hygiene: the Go checksum database records a module version's
hash the first time anyone fetches it, so re-tagging a published version makes
every consumer fail verification with a checksum mismatch instead of picking up
the change. A bad release is superseded by a new version, never replaced.

### Version management

Project version lives in the [`VERSION`](../VERSION) file at the repo root. Bumping it requires propagating the change into the daemon's Cargo workspace and all three `package.json` files:

```sh
# Edit VERSION, then:
make sync-version
cargo check   # refresh daemon Cargo.lock
(cd source/sdk/wardnet-js && yarn install)
(cd source/web-ui && yarn install)
(cd source/site && yarn install)

# `make check-version` is the CI gate — run it locally to verify everything agrees.
make check-version
```

The `WARDNET_VERSION` env var seen by the daemon at compile time is derived from `git describe --tags --always --dirty` in [`source/daemon/build-support/version.rs`](../source/daemon/build-support/version.rs). On a clean `v0.2.0` tag this produces `0.2.0`; mid-development it produces `0.2.1-dev.5+gabc1234`.

## Cutting a release

1. Bump `VERSION`, run `make sync-version`, commit.
2. Write release notes in `docs/releases/vX.Y.Z.md` (use a previous release as a template).
3. Annotated tag: `git tag -a vX.Y.Z -m "..."`.
4. Push: `git push && git push --tags`.
5. The [Release workflow](../.github/workflows/release.yml) builds the daemon for every matrix target, signs each tarball with minisign, and publishes a GitHub Release with the `tarball + .sha256 + .minisig` for each target. It also attaches the committed `docs/openapi.json` and its `.sha256` as release assets so external consumers can download the OpenAPI spec for a specific daemon version.
6. The [Release workflow](../.github/workflows/release.yml) also calls [`build-site.yml`](../.github/workflows/build-site.yml), which regenerates `public/releases/stable.json`, `public/releases/beta.json`, and `public/releases/openapi-versions.json` from the GitHub API, then hands the bundle to [`deploy-site.yml`](../.github/workflows/deploy-site.yml) for publication to GitHub Pages. The daemon's auto-update runner (v0.3.0+) reads the stable/beta manifests; the site's docs page uses `openapi-versions.json` to list distinct published specs (deduped by content hash).

SemVer pre-release tags (`vX.Y.Z-beta.N`, `vX.Y.Z-rc.N`) are automatically flagged as GitHub pre-releases and feed the `beta` channel. Clean `vX.Y.Z` tags feed `stable`.

For signing-key setup and rotation, see [`deploy/keys/README.md`](../deploy/keys/README.md).

## Conventions

### Rust

- **Tests live in separate files** — `src/<layer>/tests/<module>.rs` with `#[cfg(test)] mod tests;` in the layer's `mod.rs`. Never inline `#[cfg(test)]` blocks in source files.
- **Traits everywhere** — every layer boundary is a trait. Service tests use hand-written mock structs (no mocking libraries).
- **SQL** — parameterised queries only (`.bind()`), never string interpolation.
- **Errors** — `AppError` in `wardnetd-services` maps cleanly to HTTP. Use `thiserror` for error types.
- **Logging** — `tracing` macros only. When you include a structured field, also include its value in the message text so plain-text readers get the same information. See [CLAUDE.md](../CLAUDE.md#logging-guidelines) for the rule.
- **Doc comments** on every public trait, struct, and enum.
- **`#[must_use]`** on pure accessor methods (enforced by clippy pedantic).

### Web UI / SDK

- Prettier + ESLint enforced in CI.
- React Router 7 imports from `react-router`, not `react-router-dom`.
- Strict component layering — see [Architecture](#architecture) above.

### Git

- Branch naming: `feature/<description>`, `fix/<description>`, `chore/<description>`.
- Conventional commits (`feat:`, `fix:`, `chore:`, `refactor:`, `docs:`, `test:`).
- Run `make check` before every push.
- `make check-version` must pass — CI gate.

## Continuous integration

CI is governed by [gt](https://github.com/pedromvgomes/gt). A single
orchestrator, [`.github/workflows/ci-orchestration.yml`](../.github/workflows/ci-orchestration.yml),
serves both pull requests and pushes to `main`; it is rendered by
`gt repo sync` from [`.gt-repo.yaml`](../.gt-repo.yaml) and should not be
hand-edited. It replaced the former `pr.yml` and `ci.yml`, which duplicated
the same leaf list and had to be kept in lockstep by hand.

The orchestrator calls three stage workflows. Those stage files are *ours* —
gt creates them once and never touches them again — and each composes the
reusable `workflow_call` leaves described below:

| stage | file | contains |
|---|---|---|
| preflight | [`ci-preflight.yml`](../.github/workflows/ci-preflight.yml) | detect-changes + check-version; decides which later stages run |
| build | [`ci-build.yml`](../.github/workflows/ci-build.yml) | the six build leaves |
| end2end | [`ci-end2end.yml`](../.github/workflows/ci-end2end.yml) | tests-e2e |

Beside the stages, gt renders a `lydite` job (and `lydite-baseline` on pushes
to `main`) that runs [lydite](https://github.com/lydite/lydite) over the
components declared in [`.lydite/components.yml`](../.lydite/components.yml):
every suite instrumented, coverage gated against the baseline recorded on
`main`, plus linters, vulnerability, SAST and licence scans. It publishes the
`lydite/referral` status; a referred pull request is cleared with a
`/lydite clear` comment, answered by `gt-lydite-clearance.yml`.

`ci-gate` aggregates every stage and lydite, and is the single required check. Every
`write` scope the pipeline grants is indexed and justified in
[ci-token-permissions.md](ci-token-permissions.md). Note that
`end2end` is declared `independent_stages` in the spec: its suite rebuilds the
daemon from source inside Docker and consumes nothing the build stage
produces, so it runs alongside `build` rather than after it.

The leaves, unchanged by the migration:

1. `preflight` — detect-changes + check-version.
2. `build-daemon` — [reusable leaf](../.github/workflows/build-daemon.yml). Lints, runs `cargo test --workspace`, verifies OpenAPI drift, builds the embedded web UI, cross-compiles `wardnetd` (x86_64 + aarch64) and `wardnetd-mock` (x86_64), uploads tarballs as artifacts.
3. `build-go` — [reusable leaf](../.github/workflows/build-go.yml). For both Go modules: verifies `go.mod`/`go.sum` are tidy, regenerates the SDK's REST client and fails on drift, then builds, runs `go test -race`, vets, and lints. Also cross-compiles `wctl` for all four released targets, so a broken release surfaces on the PR rather than mid-tag.
4. `build-site` — [reusable leaf](../.github/workflows/build-site.yml). Lints + type-checks, builds the marketing site, uploads `site-dist`.
5. `tests-e2e` — [reusable leaf](../.github/workflows/tests-e2e.yml). Stub today; consumes daemon + site artifacts.

[`.github/workflows/cubit.yml`](../.github/workflows/cubit.yml) records the performance baseline on pushes to `main`, and can be dispatched on demand. It is deliberately *outside* the gt pipeline: cubit is advisory and must never gate a merge, whereas every stage in the orchestrator is waited on by `ci-gate`.

[`.github/workflows/release.yml`](../.github/workflows/release.yml) runs on `v*.*.*` tag pushes: `resolve` → the same build leaves → `tests-e2e` → [`deploy-site.yml`](../.github/workflows/deploy-site.yml) (publishes the `site-dist` bundle to GitHub Pages) → [`release-daemon.yml`](../.github/workflows/release-daemon.yml) (renames tarballs with the version, signs each with minisign, cross-compiles the `wctl` binaries, publishes the GitHub Release) → [`release-go-sdk.yml`](../.github/workflows/release-go-sdk.yml) (mirrors the Go SDK to `wardnet/wardnet-go` and tags it, stable releases only).

[`.github/workflows/deploy-site.yml`](../.github/workflows/deploy-site.yml) is a reusable `workflow_call` leaf: it downloads a pre-built `site-dist` artifact and publishes it to GitHub Pages. It is invoked from `release.yml` only.

Fuzzing is handled by two separate workflows driven by cron and the [ClusterFuzzLite](../.clusterfuzzlite/README.md) setup:

- [`.github/workflows/fuzzing-scheduled.yml`](../.github/workflows/fuzzing-scheduled.yml) runs every 12 hours in batch mode against the fuzz targets under `source/daemon/fuzz/`, files GitHub Issues on new crashes.
- [`.github/workflows/fuzzing-maintenance.yml`](../.github/workflows/fuzzing-maintenance.yml) runs weekly for coverage reports + corpus pruning.

[`.github/workflows/scorecard.yml`](../.github/workflows/scorecard.yml) runs OpenSSF Scorecard weekly.

Shared setup steps live in composite actions under [`.github/actions/`](../.github/actions/).

## Agent collaboration

AI coding agents (Claude Code, Codex, Copilot) have detailed instructions in:

- [`.agentic-toolkit/repo.md`](../.agentic-toolkit/repo.md) — the project index every agent reads
- [`.agentic-toolkit/definitions/rules/`](../.agentic-toolkit/definitions/rules/) — the conventions every change is held to
- [`docs/agents/`](agents/) — the architecture and reference docs the index points at

`agtk sync` renders these (with the shared stacks the manifest composes) into
the gitignored `CLAUDE.md`, `AGENTS.md`, `.claude/` and `.agents/`. Edit the
sources, never the rendered files, and keep them up to date when the project
structure or conventions change.

## License

The daemon is [GPL-3.0-or-later](../LICENSE); the SDK and frontends are MIT.
See [LICENSING.md](../LICENSING.md).
