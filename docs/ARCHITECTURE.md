# Architecture

Read this before moving a module boundary, adding a dependency between modules or adding a component.
This is the map. How each subsystem works inside is in
[agents/architecture.md](agents/architecture.md), terms are defined in [CONTEXT.md](../CONTEXT.md), and
the reasons are in [adr/](adr/).

## Overview

Wardnet is a gateway a household runs on its own hardware. One daemon, `wardnetd`, answers DNS and DHCP,
routes each device's traffic directly or through a WireGuard tunnel, and serves an HTTP API. Three web
interfaces and a command-line client use that API. All state is on the box, in SQLite and a secret store.

## Code map

```mermaid
flowchart LR
  apps[admin-site, admin-app, user-app] --> web[web] --> js[sdk/wardnet-js]
  apps --> js
  wctl --> go[sdk/wardnet-go]
  js -->|HTTP| api
  go -->|HTTP| api
  subgraph daemon
    bin[wardnetd] --> api[wardnetd-api] --> services[wardnetd-services] --> data[wardnetd-data]
    data --> common[wardnet-common]
  end
```

Under `source/daemon/crates/`:

| Where | Purpose | Depends on |
|---|---|---|
| `wardnet-common` | shared types, configuration, events, API request and response types | no other crate here |
| `wardnetd-data` | repositories, SQLite and its migrations, the secret store | `wardnet-common` |
| `wardnetd-services` | business logic, access checks, background runners, and the traits the platform must supply | `wardnetd-data` |
| `wardnetd-api` | HTTP and WebSocket routes, the caller's identity, serving the web files | `wardnetd-services` |
| `wardnetd` | the Linux program: netlink firewall and routing, DNS and DHCP servers, TLS, watchdog | all of the above |
| `wardnetd-mock` | the daemon with no-op network backends, for development on any machine | the same, not `wardnetd` |
| `wardnet-postupgrade`, `wardnet-postupgrade-runner` | the root program that swaps the binary after an update | nothing from `wardnetd` |
| `wardnet-test-agent`, `wardnet-test-support` | test tooling | |

Elsewhere in `source/`:

| Where | Purpose |
|---|---|
| `admin-site` | the full admin interface, at `/admin/` |
| `admin-app`, `user-app` | installable apps for admins, at `/admin-app/`, and for household members, at `/app/` |
| `web` | components and hooks the three interfaces share |
| `sdk/wardnet-js`, `sdk/wardnet-go` | API clients |
| `wctl` | the command-line client |
| `marketing-site` | the public website and user documentation |
| `end2end-tests` | tests against the running system |

## Invariants

- **Invariant:** calls go from handler to service to repository. A handler holds no SQL and no business
  logic. ([workflow rules](../.agentic-toolkit/definitions/rules/workflow.md))
- **Invariant:** a service that needs another domain's data asks that domain's service, not its
  repository. The few services and runners that hold another domain's repository are listed in
  [agents/architecture.md](agents/architecture.md) and are not extended.
- **Invariant:** a service method checks the caller before doing anything else, apart from the exceptions
  the [auth rules](../.agentic-toolkit/definitions/rules/auth.md) name. A handler's check never
  replaces it. (`wardnetd-services/src/tests/auth_context.rs`)
- **Invariant:** an authenticated user is built only where a session or API key was validated.
  (`source/daemon/build-support/check-auth-constructors.sh`)
- **Invariant:** code that needs Linux or root is in `wardnetd`, behind a trait `wardnetd-services`
  declares, so `wardnetd-mock` runs without it.
- **Invariant:** the firewall is changed through netlink, never by running `nft`. (ADR-0013)
- **Invariant:** the daemon changes and removes only its own firewall table. (ADR-0028)
- **Invariant:** zone enforcement stays outside the routing engine, which knows nothing of zones.
  (ADR-0019)
- **Invariant:** the hardware watchdog does not depend on the health checks, and a failure outside the
  gateway, such as remote access, never makes the daemon unhealthy. (ADR-0014, ADR-0036)
- **Invariant:** a device not marked managed has nothing an admin configured, so it can be removed
  without checking further. (ADR-0032)
- **Invariant:** nothing probes a device on the network unless an admin asked for it. (ADR-0025)
- **Invariant:** no endpoint exists to serve one screen. Clients combine resource endpoints. (ADR-0002)
- **Invariant:** the committed `docs/openapi.json` matches the daemon, and both SDKs' generated code
  matches it. (`make check-openapi`, `make check-sdk-openapi`, `make check-go-openapi`)
- **Invariant:** every configuration key is classified for restore.
  (`wardnet-common/src/tests/config_restore.rs`)

## Boundaries

- **Trust**: who may call what, and which input is untrusted, is in [THREAT_MODEL.md](THREAT_MODEL.md).
- **Root**: only the post-upgrade runner runs as root. The daemon has network capabilities and nothing
  more.
- **Cloud**: the daemon is a client of the services in the `wardnet-cloud` repository, through
  `wardnetd-services/src/cloud/`. The gateway works without them.
- **Design system**: `@wardnet/styles`, `@wardnet/ui` and `@wardnet/brand` are published by the
  `wardnet-design-system` repository. How they are applied is in [DESIGN.md](../DESIGN.md).

## Releases

- **Rule:** every release goes through toleo: merging the release pull request on `main` is the release.
  This repository still releases from tags; moving it is tracked in
  [issue 1700](https://github.com/wardnet/wardnet/issues/1700).
- **Rule:** a Go library has no mirror repository. It is served from its source repository through
  [go-vanity](https://github.com/vipengele/go-vanity). The Go SDK is still published through a generated
  mirror; moving it is tracked in [issue 1701](https://github.com/wardnet/wardnet/issues/1701).

## Cross-cutting concerns

- **Identity**: `wardnetd-api/src/api/middleware.rs` resolves the caller once and sets a task-local
  context. A background runner calls services under `AuthContext::system()`.
- **Events**: services announce changes on an in-process event bus, and runners react to them.
- **Tracing**: every background component opens its own span
  ([observability rules](../.agentic-toolkit/definitions/rules/observability.md)).
- **Errors**: services return `AppError`, which `wardnetd-api` turns into a response.
- **Time-based work** runs in a runner that holds services, starts with the daemon and stops on
  cancellation.

## What this is not

- Not a cloud product: the cloud adds remote access and names, and is never needed to route traffic.
- Not a replacement for the access point: devices on one subnet reach each other without passing the
  gateway. VLANs are not supported. (ADR-0018)
- Not an mDNS reflector. (ADR-0021)
