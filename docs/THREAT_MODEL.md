# Threat model

Read this before writing, reviewing or triaging code that touches access, secrets, personal data,
logging, untrusted input or network exposure. To report a vulnerability, see
[SECURITY.md](../SECURITY.md).

Crate paths are under `source/daemon/crates/`. ADRs are in [adr/](adr/).

## What this is and where it runs

Wardnet is a privacy gateway one household runs on its own hardware, usually a Raspberry Pi. The daemon,
`wardnetd`, is the network's DNS server and, when chosen, its DHCP server. It routes each device's
traffic directly or through a WireGuard tunnel, and serves the web interfaces that manage it. It runs as
the unprivileged user `wardnet` with three network capabilities (`deploy/wardnetd.service`).

A second program, `wardnet-postupgrade-runner`, runs as root before the daemon starts and does one job:
check a staged release's signature and swap the binary.

## What we protect

1. Control of the gateway: whoever administers it decides where every device's traffic and DNS goes.
2. Secrets in the secret store: tunnel private keys, the TLS and ACME keys, the key that identifies the
   box to the cloud, and provider tokens.
3. The household's DNS history, which shows what each device looks up.
4. The release signing key, which decides what an update installs.
5. The gateway staying up: when it is down, the house has no internet.

## Who is trusted

- **The operator**: whoever has root on the box, with its files and environment. Root ranks above an
  admin session. A restore cannot carry over the settings `wardnet_common::config_restore` marks as
  deploy-time only, and the edge channel needs a setting only root can write (ADR-0023).
- **An admin**: a household user with the admin role, or the holder of an API key.
- **Maintainers** of this repository.
- **A dependency, once added.** Adding one means vetting it. After that it is trusted in every job, its
  install scripts included, and in jobs that sign or publish.

Trust in a party does not extend to the content of a change under review. That is untrusted whoever
wrote it.

Not trusted, though they hold an identity:

- **A household member** has an account and no admin rights.
- **A device** is recognised by the source address of its request. That is attribution, not
  authentication, and never gives admin rights, even on a device an admin owns (ADR-0031).
- **Wardnet's cloud service** publishes DNS records and relays traffic. It cannot grant access to the
  home network, and account recovery is local only (ADR-0031).

Also untrusted: pull requests, forks, issue text and anything fetched from the network.

## Untrusted input

| Input | Enters at | Before it is used |
|---|---|---|
| Requests from the network | `wardnetd-api/src/api/` | the caller is resolved in `middleware.rs`, and the service method checks the role |
| DNS, DHCP, ARP and mDNS packets, and the host names in them | `wardnetd/src/dns/`, `wardnetd/src/dhcp/`, `wardnetd/src/packet_capture_pnet.rs`, `wardnetd/src/mdns_observer.rs` | parsed as data; a name a device gives itself is only a label |
| Answers from upstream DNS servers | `wardnetd/src/dns/` | a public name that answers with a private address is refused, by default |
| Private DNS connections from the internet | `wardnetd/src/dns/dot.rs` | the token in the TLS server name must match a grant, or the connection closes unanswered (ADR-0029) |
| Frames relayed from the cloud | `wardnetd-services/src/cloud/tunneller_runner.rs` | passed only to the local Private DNS and WireGuard ports |
| Blocklists an admin subscribed to | `wardnetd-services/src/dns_filter/blocklist_downloader.rs` | parsed as filter rules, under a time limit |
| Release manifests and archives | `wardnetd-services/src/update/`, `wardnet-postupgrade-runner/src/verify.rs` | the signature is checked against the key built into the binary; the root runner always checks it |
| Backup files | `wardnetd-services/src/backup/archiver.rs` | size and key-derivation cost are capped, secret paths validated, settings merged through `config_restore` |
| Names, slugs and pages under the cloud's shared user domain | outside this repository | treated as user content, never as part of this site (ADR-0005) |

## Entry points

| Entry point | Who can call it |
|---|---|
| Web interface and API over plain HTTP, port 7411 | the home network, inbound WireGuard peers included. It stays available as the way back in when HTTPS is not (ADR-0010, ADR-0016) |
| The same over HTTPS, port 443 | the same; answers 503 until a real certificate is active |
| Redirect to HTTPS, port 80 | the same |
| DNS, and DHCP when enabled | the same |
| Private DNS, port 853, when enabled | the internet, with a token |
| Inbound WireGuard, when enabled | a device already discovered on the local network and given a key (ADR-0022) |

These API routes need no session: health, basic information, setup status, first-run setup, login, and
the routes a device uses about itself (its own rule, access requests, DNS events, push subscription and
Private DNS profile). First-run setup refuses once a user exists. Every other route needs a session or an
API key, and its service decides whether the role is enough.

## Logs, errors and telemetry

- May be logged: opaque IDs, MAC and IP addresses and interface names
  ([logging rules](../.agentic-toolkit/definitions/rules/logging.md)).
- May be logged, at any level: the website names a household looks up. The box and its logs belong to the
  operator.
- A request or user object is logged only when redacted.
- Every method that takes an ID assumes it is opaque, so that ID is safe to log. Passing an email address,
  a name or another contact detail as an ID is the caller's error.
- Never logged: passwords, session, enrolment and Private DNS tokens, API keys, private keys and anything
  else from the secret store; contact details, email addresses included.
- The DNS query log is a feature with its own table, readable by an admin only. It is not a log file.
- Export to OpenTelemetry or Pyroscope is off until the operator turns it on, and sends the same records.

## Mechanisms to reuse

- **Access**: `require_admin()`, `require_authenticated()` and the self-service guards in
  `wardnetd-services/src/auth_context.rs`, called first in the service method.
  `AuthenticatedUser::from_validated_session` is called only from the files
  `source/daemon/build-support/check-auth-constructors.sh` allows.
- **Secrets**: `SecretStore` in `wardnetd-data/src/secret_store.rs`. What it holds
  never goes in SQLite, a log or a response, and leaves the box only inside an encrypted backup.
- **Redaction**: a type that holds a secret writes its own `Debug` that prints `[REDACTED]`, as in
  `wardnet-common/src/config.rs`, with a test.
- **Running a program**: `CommandExecutor`, with an argument list and never a shell.
- **SQL**: `sqlx` with bound parameters, in `wardnetd-data` only.
- **Updates**: the `ReleaseVerifier` trait for the daemon's check, and the root runner's own.
- **Passwords and tokens**: `wardnetd-services/src/auth/password.rs` (Argon2id for passwords; session
  tokens are stored hashed) and the login limits in `auth/rate_limit.rs`.

## Secrets in CI

- **Rule:** a stored secret is used only through a GitHub environment, and only one protected to the `main`
  branch. The token GitHub gives each job is not a stored secret.
- **Rule:** every third-party action or download is pinned.

## Accepted risks

| Risk | Why it is accepted | Holds as long as |
|---|---|---|
| Until setup is finished, whoever on the home network opens the setup page first becomes the admin | the operator runs setup on their own network, right after installing | port 7411 is reachable only from the home network, and setup refuses once a user exists |
| Admins can always log in over unencrypted HTTP on port 7411, where someone listening on the home network could read the password | it is the way back in when HTTPS fails (ADR-0010) | the same |
| A device on the local network can take another's address and use its self-service settings | those settings are low-stakes (ADR-0031) | device identity never grants admin rights |
| Devices on the same subnet can reach each other whatever their zone | that traffic never passes the gateway; separating it is the access point's job (ADR-0019) | traffic that does pass the gateway is still filtered by zone |
| Isolating members of a zone works only for devices that use the address settings they are given | enforcing it would take ARP spoofing, which Wardnet does not do (ADR-0021) | traffic that does pass the gateway is still filtered by zone |
| Control of the project's GitHub organisation is control of the release signing key | acceptable for a single-maintainer project ([SECURITY.md](../SECURITY.md)) | GitHub's organisation protections stay on |
| Edge builds are released without vetting | they are signed, and opting in needs root on the box (ADR-0023) | an admin session alone cannot choose the edge channel |
| Login limits are lost on restart | they are kept in memory on purpose (ADR-0031) | the limits still count per account and per address |
| A network's public name can be found in certificate logs | the name is not the credential; the Private DNS token is (ADR-0029) | nothing treats the name as a secret |
| The owner's own tools, such as gt and lydite, run in CI at moving versions | they have the same owner as this repository | everything from anyone else is pinned |
| Minor and patch dependency updates merge without a person reading them | the waiting period gives a bad release time to be noticed | the waiting period and passing checks stay, and a major update needs a person |
| `/health` answers anyone | the monitoring that restarts a stuck daemon needs it (ADR-0014) | it carries no secret and no household data |

## Out of scope

- Anyone with root on the box, or with physical access to it.
- Traffic that does not pass through the gateway.
- The cloud service's own code, which is in another repository.

## Judging a finding

1. Does the attacker it needs already hold a trusted position above, without going through a change under
   review? Then it is a correctness bug at most, not a vulnerability.
2. Does untrusted input reach something it can harm, without the handling stated above? Then it is a
   vulnerability.
3. Is its whole harm an accepted risk, under the stated condition? Then it is settled.
4. Is it not covered here? Say so, and judge it on its own.
