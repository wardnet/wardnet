# Web UI end-to-end tests (Playwright)

Playwright suite covering Wardnet's three frontend surfaces, all embedded
in `wardnetd` via rust-embed and served on one origin:

| Project      | Surface                | Path          |
| ------------ | ---------------------- | ------------- |
| `admin-site` | desktop admin SPA      | `/admin/`     |
| `admin-app`  | admin mobile PWA       | `/admin-app/` |
| `user-app`   | device-keyed user PWA  | `/`           |

The harness (epic #614, PW-0) is established; feature coverage lands per
A/B/C-stage sub-issue. Each surface keeps a `smoke.spec.ts` canary
alongside its feature specs — `admin-site/` carries the desktop SPA
coverage (dashboard, devices, DHCP, login, setup, layout, not-found) and
`admin-app/pwa-shell.spec.ts` covers the mobile PWA shell (manifest +
installability, the service-worker offline shell, tab-bar nav, and
`/admin-app/login` + shared admin-session reuse). The `user-app/` specs
cover the device-keyed PWA shell + identity (`pwa-shell`, `identity`, C1
#626) and the device flows (`routing`, `status`, `stats`, `settings`, C2
#627).

## Run

```sh
make e2e-ui      # build web → real-asset daemon image → compose → run suite
make e2e-all     # daemon (Vitest) + web-ui (Playwright)
```

The suite runs against a dedicated, self-seeded `wardnetd-ui` instance
(`compose.ui.yaml`) — isolated from the API/kernel Vitest suite under
`../daemon` — across **two runner containers**:

- `ui_runner` (wardnet_mgmt) drives the **admin-site** and **admin-app**
  projects; its report lands in `reports/`.
- `ui_runner_lan` (wardnet_lan + wardnet_mgmt) drives the device-keyed
  **user-app** project through the LAN-side TLS proxy; its report lands
  in `reports/lan/` (`REPORT_SUBDIR=lan`).

`make e2e-ui` runs them sequentially against the one shared daemon and
fails if either does.

### LAN-side runner + proxy (`ui_runner_lan` / `tls_proxy_lan`, C1 #626)

The user-app (`/`) is **device-keyed**: the daemon resolves
`GET /api/devices/me` from the request's *source IP*
(`middleware.rs::resolve_auth_context` — raw TCP peer, no
`X-Forwarded-For` trust). But service workers only register over HTTPS,
and an L7 TLS proxy re-originates the connection, so the daemon would see
the proxy's IP, not the browser-runner's.

We turn that into the mechanism: `tls_proxy_lan` lives only on
`wardnet_lan` at a fixed IP (`10.91.0.20`) and forwards to the daemon's
LAN IP, so every user-app request reaches the daemon from that one IP.
The `seed-lan-device` setup project warms the proxy (a throwaway request
forces a proxy→daemon hop that packet-capture discovery observes) and
polls until `10.91.0.20` is a discovered device. The user-app then sees a
real HTTPS origin **and** a non-null `devices/me`. The no-device/null
case (`identity.spec.ts`) is exercised by navigating the same runner to
the mgmt proxy origin (`wardnetd-ui-tls`), whose IP is not a device.

### LAN client (`test_debian`)

A real Debian container running `wardnet-test-agent client serve` on `:3001`
is attached to `wardnet_lan`. DHCP-lease specs drive it via
`fixtures/dhcp.ts:seedDhcpLease` (calls `/dhcp/renew` until a daemon-issued
address lands on `eth0`). `ui_runner` depends on it with
`condition: service_started`, not `service_healthy` — a flaky client should
fail only the leases spec, not abort the whole suite. The IPAM range
(`.2–.15`) sits below the pool the spec sets (`.100–.150`), so any `.100+`
address is unambiguously daemon-issued. Agent helpers in `fixtures/dhcp.ts`
are ported from `source/end2end-tests/daemon/tests/helpers.ts` because this
harness deliberately avoids importing the daemon package. The DNS query-log
spec (`dns-logs.spec.ts`) also drives it — `fixtures/dns-logs.ts:resolveViaAgent`
calls `/dns/resolve` against the daemon's LAN IP (`10.91.0.1`) so the daemon
resolves and therefore logs the query.

### Blocklist fixture server (`blocklist_server`)

A static HTTP server (Caddy `file-server`, same pinned image as `tls_proxy`)
on `wardnet_mgmt` at the fixed IP `10.90.0.20`, serving
`fixtures/blocklist/hosts.txt`. The ad-blocking spec (`adblocking.spec.ts`)
adds a blocklist pointing at `http://10.90.0.20/hosts.txt`
(`WARDNET_BLOCKLIST_FIXTURE_URL`) and forces an update; the **daemon** fetches
and parses it, so this exercises the real download path (the daemon's
downloader uses a plain `reqwest` client — no HTTPS/SSRF guard). The URL uses
the server's IP, not its Docker service name, because the daemon is itself the
DNS resolver on this stack. `ui_runner` depends on it with
`condition: service_healthy`.

## Why a self-signed TLS proxy (HTTPS)

Two things need a *secure context*: the daemon's session cookie is set
`Secure` (`crates/wardnetd-api/src/api/auth.rs`), and both PWAs register
service workers. The browser therefore needs a real HTTPS origin.

The daemon's own `:443` can't provide it here — it's **503-gated**
behind a placeholder certificate until a real ACME cert is issued, which
needs DDNS and is infeasible in a compose stack (`:7411` is the
always-on plain-HTTP surface). So a **Caddy sidecar (`tls_proxy`)**
terminates TLS with an auto-generated self-signed cert (`tls internal`)
and reverse-proxies to each daemon's `:7411`; Playwright trusts it via
`ignoreHTTPSErrors`. The browser hits `https://wardnetd-ui-tls` /
`https://wardnetd-ui-fresh-tls` (Caddy routes by Host/SNI).

This replaced an earlier plain-HTTP +
`--unsafely-treat-insecure-origin-as-secure` approach: that flag is
ignored by headless Chromium (playwright#22944, so the `Secure` cookie
was dropped) and hung under `xvfb` when run headed. Real TLS keeps the
suite headless and makes the cookie + service workers work natively.

Node-side seeding (`global.setup`) still talks to the daemon's
plain-HTTP `:7411` directly — it reads the login token from the response
body and never relies on the cookie, avoiding self-signed-TLS handling
in Node.

## Auth

The `setup` project seeds the admin and completes the wizard over the
REST API (plain `fetch` — see `fixtures/seed.ts` for why not the
source-only `@wardnet/js` SDK), then writes `.auth/admin.json` carrying
the `wardnet_session` cookie (built from the login token). The
`admin-site` and `admin-app` projects reuse it via `storageState`.
`user-app` is unauthenticated (device-keyed); it runs on the LAN-side
runner and depends on the `seed-lan-device` project instead (see "LAN-side
runner + proxy" above).

## Spec ordering (`stateful/`)

The suite runs single-worker against one shared daemon, and Playwright
runs spec files in lexicographic path order. Specs that **restart the
daemon** (currently `power.spec.ts` and `backups.spec.ts`) live under
`tests/admin-site/stateful/`, whose path sorts after every read-only
spec — so the destructive restarts run last and a slow/flaky restart
can't cascade into the read-only specs. Put any future restart/reboot/
shutdown spec there too; keep order-independent specs at the top level.

The mirror case is the visual-regression specs (`_visual.spec.ts`): the `_`
prefix sorts *before* every feature spec, so they run **first**, capturing
the pristine seeded state before any spec mutates it or restarts the daemon
(see "Visual regression snapshots" below).

## Local overrides

- `WARDNET_UI_BASE_URL` — daemon base URL the browser hits (default
  `http://wardnetd-ui:7411`; e.g. `http://localhost:7411` against a
  locally port-mapped daemon).

## Visual regression snapshots (V1, #628)

A thin layer of Playwright screenshot baselines guards representative pages
against unintended visual regressions (broken CSS, layout shifts, the
pending branding re-skin). The specs are the `@visual`-tagged tests that
live alongside each surface's feature specs:

| Surface      | Page(s) snapshotted                        |
| ------------ | ------------------------------------------ |
| `admin-site` | Dashboard, Ad Blocking, Login              |
| `admin-app`  | Dashboard                                  |
| `user-app`   | Home                                       |

They run inside the existing projects (no new project), so they inherit
each surface's `baseURL`, device, and seeded state — no extra topology.

### Where baselines live

Baselines are committed under **`snapshots/`** (not Playwright's default
co-located `*-snapshots/` folders). The runner image *COPYs* `tests/` at
build time, so a co-located baseline would be baked into the image and
impossible to regenerate; instead `snapshots/` is **bind-mounted** into both
runners (like `reports/`). The mount shadows anything in the image, so
comparison reads the committed host baselines and an update run writes back
to the host. `playwright.config.ts` points there via
`snapshotPathTemplate: "snapshots/{projectName}/{arg}{ext}"`.

Baselines are **Linux/Chromium** images generated in the pinned Playwright
runner container. **Never commit baselines generated on a dev host** — font
rendering differs and every CI comparison would fail. Always regenerate
through the Make target below.

### Determinism

`toHaveScreenshot` defaults (`playwright.config.ts` → `expect`) disable
animations and hide the caret. Genuinely dynamic content — live DNS
query / blocked counters, uptime/CPU/memory/disk system tiles, last-updated
timestamps, live status/stats — is **masked** at each call site
(`toHaveScreenshot({ mask: [...] })`), *not* absorbed by widening pixel
tolerance (`maxDiffPixelRatio` is a small antialiasing cushion only).
Seed-deterministic values (device / tunnel counts) are left visible. Each
visual spec is self-contained: it seeds or masks anything it depends on and
runs before the `stateful/` restart specs, so it never observes another
spec's mutations.

### Updating baselines

After an **intentional** UI change, regenerate and review the diff:

```sh
make e2e-ui-update-snapshots   # PW_UPDATE_SNAPSHOTS=1 → updateSnapshots:"all"
git status source/end2end-tests/web-ui/snapshots/   # inspect changed PNGs
git add source/end2end-tests/web-ui/snapshots/
```

This reuses the exact `e2e-ui` stack bring-up but sets `PW_UPDATE_SNAPSHOTS=1`
in both runners, so Playwright rewrites every baseline into the bind-mounted
`snapshots/`. A normal `make e2e-ui` run stays comparison-only
(`updateSnapshots:"none"`): a **missing or mismatched** baseline fails the
run. On failure Playwright writes actual/diff images under `reports/` /
`test-results/`, which upload as the existing CI artifact.

The very first baselines are bootstrapped the same way — run
`make e2e-ui-update-snapshots` once and commit `snapshots/`.

**Bootstrapping without a local stack.** The daemon runs as systemd-in-a-
container, which needs a runtime that delegates cgroups to it (Docker, or a
Linux host); it does not boot under a stock macOS **podman** VM. If you can't
run the stack locally, harvest the baselines from CI instead: push the specs
with no `snapshots/`, let the `e2e-ui` job run (the visual tests fail with "a
snapshot doesn't exist"), download the **`end2end-tests-ui-reports`**
artifact, and copy the generated `reports/test-results/**/*-actual.png` files
into `snapshots/<project>/…` under their baseline names (drop the `-actual`
suffix). Those actuals are rendered in the same pinned Linux runner CI
compares in, so they're valid baselines. Commit them and the job goes green.

## Selector convention

This is the **authoritative** selector convention for the whole web-ui
Playwright suite. `.agentic-toolkit/definitions/rules/testing.md` links here; the rationale is
recorded in
[`docs/adr/0015-e2e-selector-convention.md`](../../../docs/adr/0015-e2e-selector-convention.md).

**`data-testid` is the primary locator.** Locate every element with
`page.getByTestId(...)`, then **additionally assert** the human-facing
label / role / text where it is meaningful. The testid keeps locators
stable across the pending branding re-skin and copy/DOM churn (a spec
only changes when the contract changes); the extra label assertion
preserves accessibility/intent coverage.

Rules:

1. **Attribute**: `data-testid` (Playwright's zero-config default — no
   `testIdAttribute` override).
2. **Naming**: flat, kebab-case, area-prefixed — `nav-devices`,
   `mobile-menu-trigger`, `stat-devices`, `page-title`, `login-username`,
   `notfound-page`. Per-surface project scoping prevents cross-surface
   clashes, so no namespacing.
3. **Placement**: declare testids on **app components** (admin-site /
   admin-app / user-app) and the shared `@wardnet/web` components (e.g.
   `LoginForm`); forward them through `@wardnet/ui` primitives via their
   existing `...props` spread (`Button`, `Input`, `StatTile` already
   forward). Complex primitives that expose several independently-targetable
   slots (e.g. `data-table` with `searchTestId`, `addTestId`,
   `rowActionsTestId`; `DataTableGroup.testId`; `RowAction.testId`) use
   explicit named props instead of a single spread — the principle is the
   same: consumers supply testids, the primitive never hardcodes them.
4. **Label assertion**: assert a label/role/text only on elements that
   carry a meaningful one — interactive controls (`toContainText`,
   `toHaveRole`, `toHaveAttribute("aria-current", …)`) and headings
   (asserted via `getByRole("heading", …)`, which doubles as both the
   step gate and the label). Structural containers get a testid but no
   text assertion.
5. **Scope**: add testids as specs need them. Don't pre-seed testids for
   elements no spec exercises.

A note on `getByRole("heading", …)` in the setup wizard: each step
transition is gated on the next step's heading. The heading is the
meaningful label, so the role-based assertion satisfies rule 4 — the
interactive controls within the step are still located by testid.
