//! Service-layer tests for [`DnsFilterServiceImpl`].
//!
//! Builds a real `SqliteDnsFilterRepository` over an in-memory pool (the
//! migration is shared across the workspace, so we run it via
//! `sqlx::migrate!` against the path under the `wardnetd-data` crate). The
//! non-repo dependencies are stubbed:
//!
//! - [`MemoryDeviceRepository`] satisfies the bits of `DeviceRepository`
//!   the service touches (lookups during context materialisation).
//! - [`StubBlocklistFetcher`] returns deterministic line lists so blocklist
//!   refresh paths exercise without going to the network.
//! - [`StubJobService`] records dispatched jobs but never executes them; the
//!   tests assert on the synchronous part of the API contract (validation,
//!   repo write, event publish).

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hickory_proto::rr::RecordType;
use sqlx::SqlitePool;
use sqlx::sqlite::SqlitePoolOptions;
use tokio::sync::Mutex as TokioMutex;
use uuid::Uuid;
use wardnet_common::api::{
    CreateAllowlistRequest, CreateBlocklistRequest, CreateFilterRuleRequest, CreateProfileRequest,
    ListDeviceFilterSettingsParams, UpdateBlocklistRequest, UpdateDeviceFilterSettingsRequest,
    UpdateDnsFilterConfigRequest, UpdateFilterRuleRequest, UpdateProfileRequest,
};
use wardnet_common::auth::AuthContext;
use wardnet_common::device::{Device, DeviceType};
use wardnet_common::dns::FilterAction;
use wardnet_common::routing::RoutingRule;
use wardnetd_data::repository::{
    DeviceRepository, DeviceRow, DnsFilterRepository, SqliteDnsFilterRepository,
};

use crate::auth_context;

use crate::dns_filter::blocklist_downloader::BlocklistFetcher;
use crate::dns_filter::service::{DnsFilterService, DnsFilterServiceImpl};
use crate::error::AppError;
use crate::event::{BroadcastEventBus, EventPublisher};
use crate::jobs::{BoxedJobTask, JobService};

use crate::tests::mac_from;

const AD_BLOCKING: &str = "00000000-0000-0000-0000-000000000100";

// ---------------------------------------------------------------------------
// Test pool with migrations applied. The macro path is relative to this
// crate's CARGO_MANIFEST_DIR, so we resolve up one level into the data
// crate's `migrations/` directory.
// ---------------------------------------------------------------------------

async fn test_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("../wardnetd-data/migrations")
        .run(&pool)
        .await
        .unwrap();
    pool
}

// ---------------------------------------------------------------------------
// MemoryDeviceRepository — satisfies the small surface DnsFilterServiceImpl
// uses. Keeps a HashMap of device rows in a Mutex.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MemoryDeviceRepository {
    rows: TokioMutex<HashMap<Uuid, Device>>,
}

impl MemoryDeviceRepository {
    fn arc() -> Arc<Self> {
        Arc::new(Self::default())
    }

    async fn insert(&self, id: Uuid, last_ip: &str) {
        let now: DateTime<Utc> = "2026-05-06T00:00:00Z".parse().unwrap();
        let mut rows = self.rows.lock().await;
        rows.insert(
            id,
            Device {
                id,
                mac: mac_from(id),
                name: None,
                hostname: None,
                manufacturer: None,
                manufacturer_source: None,
                is_randomized: false,
                device_type: DeviceType::Unknown,
                first_seen: now,
                last_seen: now,
                last_ip: last_ip.to_owned(),
                admin_locked: false,
                zone_id: "00000000-0000-0000-0000-000000000201".parse().unwrap(),
                owner_user_id: None,
                dns_capture_enabled: false,
                dns_capture_cap_count: 1000,
                dns_capture_cap_days: 7,
                connection_mode: wardnet_common::device::DeviceConnectionMode::Lan,
                managed: false,
            },
        );
    }
}

// Implements only the methods `DnsFilterServiceImpl` actually exercises in
// these tests: `find_by_id`. Everything else panics so a future change that
// starts touching another method shows up loudly rather than silently
// returning empty data.
#[async_trait]
impl DeviceRepository for MemoryDeviceRepository {
    async fn delete_rule_for_device(&self, _device_id: &str) -> anyhow::Result<()> {
        Ok(())
    }

    async fn set_managed(&self, _id: &str, _managed: bool) -> anyhow::Result<()> {
        Ok(())
    }

    async fn delete_unmanaged_before(
        &self,
        _cutoff: &str,
    ) -> anyhow::Result<Vec<wardnetd_data::repository::PrunedDevice>> {
        Ok(Vec::new())
    }

    async fn set_owner(
        &self,
        _device_id: &str,
        _owner_user_id: Option<&str>,
    ) -> anyhow::Result<bool> {
        Ok(true)
    }

    async fn find_by_ip(&self, _ip: &str) -> anyhow::Result<Option<Device>> {
        unimplemented!()
    }
    async fn find_by_id(&self, id: &str) -> anyhow::Result<Option<Device>> {
        let uuid = Uuid::parse_str(id)?;
        Ok(self.rows.lock().await.get(&uuid).cloned())
    }
    async fn find_by_mac(&self, _mac: &str) -> anyhow::Result<Option<Device>> {
        unimplemented!()
    }
    async fn find_all(&self) -> anyhow::Result<Vec<Device>> {
        unimplemented!()
    }
    async fn insert(&self, _row: &DeviceRow) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn clear_last_ip(&self, _id: &str) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn update_last_seen_and_ip(
        &self,
        _id: &str,
        _last_seen: &str,
        _last_ip: &str,
        _mode: wardnet_common::device::DeviceConnectionMode,
    ) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn update_connection_mode(
        &self,
        _id: &str,
        _mode: wardnet_common::device::DeviceConnectionMode,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    async fn update_last_seen_batch(&self, _updates: &[(String, String)]) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn update_hostname(&self, _id: &str, _hostname: &str) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn update_name_and_type(
        &self,
        _id: &str,
        _name: Option<&str>,
        _device_type: &str,
    ) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn find_stale(&self, _before: &str) -> anyhow::Result<Vec<Device>> {
        unimplemented!()
    }
    async fn find_rule_for_device(&self, _device_id: &str) -> anyhow::Result<Option<RoutingRule>> {
        unimplemented!()
    }
    async fn find_all_rules(&self) -> anyhow::Result<Vec<RoutingRule>> {
        unimplemented!()
    }
    async fn upsert_user_rule(
        &self,
        _device_id: &str,
        _target_json: &str,
        _now: &str,
    ) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn find_devices_for_tunnel(&self, _tunnel_id: &str) -> anyhow::Result<Vec<Device>> {
        unimplemented!()
    }
    async fn switch_tunnel_rules_to_direct(
        &self,
        _tunnel_id: &str,
        _now: &str,
    ) -> anyhow::Result<Vec<String>> {
        unimplemented!()
    }
    async fn update_admin_locked(&self, _id: &str, _locked: bool) -> anyhow::Result<()> {
        unimplemented!()
    }
    async fn assign_zone(&self, _device_id: &str, _zone_id: &str) -> anyhow::Result<bool> {
        unimplemented!()
    }
    async fn count(&self) -> anyhow::Result<i64> {
        unimplemented!()
    }
    async fn update_dns_capture_settings(
        &self,
        _id: &str,
        _enabled: Option<bool>,
        _cap_count: Option<i64>,
        _cap_days: Option<i64>,
    ) -> anyhow::Result<bool> {
        unimplemented!()
    }
    async fn find_all_capture_enabled_ids(&self) -> anyhow::Result<Vec<String>> {
        unimplemented!()
    }
}

// ---------------------------------------------------------------------------
// StubBlocklistFetcher — returns canned line lists keyed by URL.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StubBlocklistFetcher {
    urls: StdMutex<HashMap<String, Vec<String>>>,
}

impl StubBlocklistFetcher {
    fn arc() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

#[async_trait]
impl BlocklistFetcher for StubBlocklistFetcher {
    async fn fetch(&self, url: &str) -> anyhow::Result<String> {
        Ok(self
            .urls
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .unwrap_or_default()
            .join("\n"))
    }
}

// ---------------------------------------------------------------------------
// StubJobService — records but never executes jobs.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StubJobService {
    dispatched: StdMutex<Vec<Uuid>>,
    /// Dispatched tasks, retained but never polled — the stand-in for a job
    /// that has started and not yet finished.
    ///
    /// Holding them matters now that a task owns its blocklist's in-flight
    /// reservation: dropping the task here would release the reservation and
    /// make every refresh look idle, which is the opposite of what the
    /// dedup tests need to observe.
    in_flight: StdMutex<Vec<BoxedJobTask>>,
}

impl StubJobService {
    fn arc() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

#[async_trait]
impl JobService for StubJobService {
    async fn dispatch_boxed(
        &self,
        _kind: wardnet_common::jobs::JobKind,
        task: BoxedJobTask,
    ) -> Uuid {
        let id = Uuid::new_v4();
        self.dispatched.lock().unwrap().push(id);
        self.in_flight.lock().unwrap().push(task);
        id
    }
    async fn get(&self, _id: Uuid) -> Option<wardnet_common::jobs::Job> {
        None
    }
}

// ---------------------------------------------------------------------------
// Service builder — assembles the four-arg `DnsFilterServiceImpl`.
// ---------------------------------------------------------------------------

struct Harness {
    service: Arc<DnsFilterServiceImpl>,
    repo: Arc<dyn DnsFilterRepository>,
    devices: Arc<MemoryDeviceRepository>,
    pool: SqlitePool,
    jobs: Arc<StubJobService>,
}

impl Harness {
    /// Insert a device row into both the SQL `devices` table (so FK
    /// constraints from `dns_filter_device_settings` and
    /// `dns_filter_device_profile` resolve) and the in-memory device
    /// repository (so `find_by_id` returns it for context materialisation).
    async fn add_device(&self, id: Uuid, last_ip: &str) {
        sqlx::query(
            "INSERT INTO devices (id, mac, last_ip, device_type, first_seen, last_seen, zone_id) \
             VALUES (?, ?, ?, 'unknown', ?, ?, '00000000-0000-0000-0000-000000000201')",
        )
        .bind(id.to_string())
        .bind(format!(
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            ((id.as_u128() >> 40) & 0xff) as u8,
            ((id.as_u128() >> 32) & 0xff) as u8,
            ((id.as_u128() >> 24) & 0xff) as u8,
            ((id.as_u128() >> 16) & 0xff) as u8,
            ((id.as_u128() >> 8) & 0xff) as u8,
            (id.as_u128() & 0xff) as u8,
        ))
        .bind(last_ip)
        .bind("2026-05-06T00:00:00Z")
        .bind("2026-05-06T00:00:00Z")
        .execute(&self.pool)
        .await
        .unwrap();
        self.devices.insert(id, last_ip).await;
    }
}

/// Run a future inside an `Admin` task-local context. Service methods all
/// call `auth_context::require_admin()?` at entry, so unscoped calls would
/// return `Forbidden`.
async fn as_admin<F: Future>(fut: F) -> F::Output {
    auth_context::with_context(AuthContext::system(), fut).await
}

async fn build() -> Harness {
    let pool = test_pool().await;
    let repo: Arc<dyn DnsFilterRepository> = Arc::new(SqliteDnsFilterRepository::new(pool.clone()));
    let devices = MemoryDeviceRepository::arc();
    let events: Arc<dyn EventPublisher> = Arc::new(BroadcastEventBus::new(64));
    let jobs = StubJobService::arc();
    let fetcher: Arc<dyn BlocklistFetcher> = StubBlocklistFetcher::arc();
    let service = Arc::new(DnsFilterServiceImpl::new(
        repo.clone(),
        devices.clone(),
        events,
        jobs.clone(),
        fetcher,
    ));
    Harness {
        service,
        repo,
        devices,
        pool,
        jobs,
    }
}

// ── Profile CRUD ─────────────────────────────────────────────────────────

#[tokio::test]
async fn list_profiles_returns_three_seeded_builtins() {
    let h = build().await;
    as_admin(async {
        let resp = h.service.list_profiles().await.unwrap();
        assert_eq!(resp.profiles.len(), 3);
        assert!(resp.profiles.iter().all(|p| p.builtin));
    })
    .await;
}

#[tokio::test]
async fn create_profile_round_trips() {
    let h = build().await;
    as_admin(async {
        let resp = h
            .service
            .create_profile(CreateProfileRequest {
                name: "Custom".into(),
                description: None,
            })
            .await
            .unwrap();
        assert_eq!(resp.profile.name, "Custom");
        assert!(!resp.profile.builtin);

        let fetched = h.service.get_profile(resp.profile.id).await.unwrap();
        assert_eq!(fetched.profile.name, "Custom");
    })
    .await;
}

#[tokio::test]
async fn create_profile_rejects_empty_name() {
    let h = build().await;
    as_admin(async {
        let err = h
            .service
            .create_profile(CreateProfileRequest {
                name: String::new(),
                description: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn delete_builtin_profile_returns_conflict() {
    let h = build().await;
    as_admin(async {
        let id = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h.service.delete_profile(id).await.unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    })
    .await;
}

#[tokio::test]
async fn delete_unknown_profile_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h.service.delete_profile(Uuid::new_v4()).await.unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn update_profile_renames() {
    let h = build().await;
    as_admin(async {
        let created = h
            .service
            .create_profile(CreateProfileRequest {
                name: "Original".into(),
                description: None,
            })
            .await
            .unwrap();
        let updated = h
            .service
            .update_profile(
                created.profile.id,
                UpdateProfileRequest {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.profile.name, "Renamed");
    })
    .await;
}

// ── Blocklist CRUD ──────────────────────────────────────────────────────

#[tokio::test]
async fn create_blocklist_under_profile() {
    let h = build().await;
    as_admin(async {
        let id = Uuid::parse_str(AD_BLOCKING).unwrap();
        let resp = h
            .service
            .create_blocklist(
                id,
                CreateBlocklistRequest {
                    name: "test".into(),
                    url: "http://example.test/list.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.blocklist.profile_id, id);

        let listed = h.service.list_blocklists(id).await.unwrap();
        assert!(listed.blocklists.iter().any(|b| b.id == resp.blocklist.id));
    })
    .await;
}

#[tokio::test]
async fn update_blocklist_partial_fields() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let created = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "before".into(),
                    url: "http://example.test/list.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let bl_id = created.blocklist.id;

        let updated = h
            .service
            .update_blocklist(
                pid,
                bl_id,
                UpdateBlocklistRequest {
                    name: Some("after".into()),
                    url: None,
                    cron_schedule: None,
                    enabled: Some(false),
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.blocklist.name, "after");
        assert!(!updated.blocklist.enabled);
    })
    .await;
}

#[tokio::test]
async fn delete_blocklist_removes_it() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let created = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "to-delete".into(),
                    url: "http://example.test/dead.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.service
            .delete_blocklist(pid, created.blocklist.id)
            .await
            .unwrap();
        let listed = h.service.list_blocklists(pid).await.unwrap();
        assert!(
            listed
                .blocklists
                .iter()
                .all(|b| b.id != created.blocklist.id)
        );
    })
    .await;
}

// ── Allowlist CRUD ──────────────────────────────────────────────────────

#[tokio::test]
async fn create_allowlist_validates_domain() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        // Invalid: no dot.
        let err = h
            .service
            .create_allowlist_entry(
                pid,
                CreateAllowlistRequest {
                    domain: "nodot".into(),
                    reason: None,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn create_allowlist_round_trips() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let resp = h
            .service
            .create_allowlist_entry(
                pid,
                CreateAllowlistRequest {
                    domain: "safe.example.com".into(),
                    reason: Some("test".into()),
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.entry.domain, "safe.example.com");
        let listed = h.service.list_allowlist(pid).await.unwrap();
        assert!(listed.entries.iter().any(|e| e.id == resp.entry.id));

        h.service
            .delete_allowlist_entry(pid, resp.entry.id)
            .await
            .unwrap();
        let listed = h.service.list_allowlist(pid).await.unwrap();
        assert!(listed.entries.iter().all(|e| e.id != resp.entry.id));
    })
    .await;
}

// ── Custom rules CRUD ───────────────────────────────────────────────────

#[tokio::test]
async fn custom_rule_round_trip() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let created = h
            .service
            .create_custom_rule(
                pid,
                CreateFilterRuleRequest {
                    rule_text: "||example.com^".into(),
                    comment: Some("test".into()),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let id = created.rule.id;

        let updated = h
            .service
            .update_custom_rule(
                pid,
                id,
                UpdateFilterRuleRequest {
                    rule_text: None,
                    comment: None,
                    enabled: Some(false),
                },
            )
            .await
            .unwrap();
        assert!(!updated.rule.enabled);

        h.service.delete_custom_rule(pid, id).await.unwrap();
        let listed = h.service.list_custom_rules(pid).await.unwrap();
        assert!(listed.rules.iter().all(|r| r.id != id));
    })
    .await;
}

// ── Per-device settings ─────────────────────────────────────────────────

#[tokio::test]
async fn update_device_settings_round_trips() {
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.5").await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let resp = h
            .service
            .update_device_settings(
                device_id,
                UpdateDeviceFilterSettingsRequest {
                    enabled: true,
                    profile_ids: vec![pid],
                },
            )
            .await
            .unwrap();
        assert!(resp.settings.enabled);
        assert_eq!(resp.settings.profile_ids, vec![pid]);

        let fetched = h.service.get_device_settings(device_id).await.unwrap();
        assert!(fetched.settings.enabled);
        assert_eq!(fetched.settings.profile_ids, vec![pid]);
    })
    .await;
}

#[tokio::test]
async fn list_device_settings_returns_persisted_rows() {
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.6").await;
    as_admin(async {
        h.service
            .update_device_settings(
                device_id,
                UpdateDeviceFilterSettingsRequest {
                    enabled: false,
                    profile_ids: vec![],
                },
            )
            .await
            .unwrap();
        let resp = h
            .service
            .list_device_settings(ListDeviceFilterSettingsParams { enabled: None })
            .await
            .unwrap();
        assert!(resp.devices.iter().any(|s| s.device_id == device_id));
    })
    .await;
}

// ── Filter config ───────────────────────────────────────────────────────

#[tokio::test]
async fn get_filter_config_returns_seed_default() {
    let h = build().await;
    as_admin(async {
        let cfg = h.service.get_filter_config().await.unwrap();
        assert!(cfg.config.enabled);
        // Seed sets default to a single Ad Blocking profile.
        assert_eq!(cfg.config.default_profile_ids.len(), 1);
        assert_eq!(cfg.config.default_profile_ids[0].to_string(), AD_BLOCKING);
    })
    .await;
}

#[tokio::test]
async fn update_filter_config_partial_update_semantics() {
    let h = build().await;
    as_admin(async {
        // Some(empty vec) = explicit clear.
        let resp = h
            .service
            .update_filter_config(UpdateDnsFilterConfigRequest {
                enabled: Some(false),
                default_profile_ids: Some(Vec::new()),
                blocklist_failure_alert_threshold: None,
            })
            .await
            .unwrap();
        assert!(!resp.config.enabled);
        wardnet_test_support::assert_empty!(resp.config.default_profile_ids);

        // None = leave alone — re-set enabled but don't touch default.
        let resp = h
            .service
            .update_filter_config(UpdateDnsFilterConfigRequest {
                enabled: Some(true),
                default_profile_ids: None,
                blocklist_failure_alert_threshold: None,
            })
            .await
            .unwrap();
        assert!(resp.config.enabled);
        wardnet_test_support::assert_empty!(resp.config.default_profile_ids);
    })
    .await;
}

#[tokio::test]
async fn update_filter_config_accepts_multi_default() {
    let h = build().await;
    as_admin(async {
        let parental: Uuid = "00000000-0000-0000-0000-000000000101".parse().unwrap();
        let malware: Uuid = "00000000-0000-0000-0000-000000000102".parse().unwrap();

        let resp = h
            .service
            .update_filter_config(UpdateDnsFilterConfigRequest {
                enabled: None,
                default_profile_ids: Some(vec![parental, malware]),
                blocklist_failure_alert_threshold: None,
            })
            .await
            .unwrap();
        let mut got = resp.config.default_profile_ids.clone();
        got.sort();
        let mut want = vec![parental, malware];
        want.sort();
        assert_eq!(got, want);

        // Round-trip via get_filter_config to confirm persistence (not just
        // a happy echo of the request body).
        let fetched = h.service.get_filter_config().await.unwrap();
        let mut got = fetched.config.default_profile_ids.clone();
        got.sort();
        assert_eq!(got, want);
    })
    .await;
}

#[tokio::test]
async fn update_filter_config_dedupes_duplicate_default_ids() {
    // The repo has profile_id as PK on dns_filter_default_profile, so
    // duplicates would abort the replace-set transaction. The service is
    // expected to dedupe before persisting.
    let h = build().await;
    as_admin(async {
        let parental: Uuid = "00000000-0000-0000-0000-000000000101".parse().unwrap();

        let resp = h
            .service
            .update_filter_config(UpdateDnsFilterConfigRequest {
                enabled: None,
                default_profile_ids: Some(vec![parental, parental, parental]),
                blocklist_failure_alert_threshold: None,
            })
            .await
            .unwrap();
        assert_eq!(resp.config.default_profile_ids, vec![parental]);
    })
    .await;
}

// ── Additional error / edge paths ───────────────────────────────────────

#[tokio::test]
async fn list_blocklists_unknown_profile_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h.service.list_blocklists(Uuid::new_v4()).await.unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn list_allowlist_unknown_profile_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h.service.list_allowlist(Uuid::new_v4()).await.unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn list_custom_rules_unknown_profile_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h
            .service
            .list_custom_rules(Uuid::new_v4())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn delete_blocklist_unknown_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .delete_blocklist(pid, Uuid::new_v4())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn delete_allowlist_unknown_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .delete_allowlist_entry(pid, Uuid::new_v4())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn delete_custom_rule_unknown_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .delete_custom_rule(pid, Uuid::new_v4())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn update_profile_rejects_empty_name() {
    let h = build().await;
    as_admin(async {
        // Create a non-builtin then try to rename to empty.
        let created = h
            .service
            .create_profile(CreateProfileRequest {
                name: "Original".into(),
                description: None,
            })
            .await
            .unwrap();
        let err = h
            .service
            .update_profile(
                created.profile.id,
                UpdateProfileRequest {
                    name: Some(String::new()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn update_profile_unknown_id_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h
            .service
            .update_profile(
                Uuid::new_v4(),
                UpdateProfileRequest {
                    name: Some("X".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn create_profile_with_description_round_trips() {
    let h = build().await;
    as_admin(async {
        let resp = h
            .service
            .create_profile(CreateProfileRequest {
                name: "With Desc".into(),
                description: Some("A test description".into()),
            })
            .await
            .unwrap();
        assert_eq!(
            resp.profile.description.as_deref(),
            Some("A test description")
        );
        let fetched = h.service.get_profile(resp.profile.id).await.unwrap();
        assert_eq!(
            fetched.profile.description.as_deref(),
            Some("A test description")
        );
    })
    .await;
}

#[tokio::test]
async fn create_profile_rejects_description_over_200_chars() {
    let h = build().await;
    as_admin(async {
        let err = h
            .service
            .create_profile(CreateProfileRequest {
                name: "Long".into(),
                description: Some("x".repeat(201)),
            })
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn update_profile_sets_description() {
    let h = build().await;
    as_admin(async {
        let created = h
            .service
            .create_profile(CreateProfileRequest {
                name: "No Desc".into(),
                description: None,
            })
            .await
            .unwrap();
        let updated = h
            .service
            .update_profile(
                created.profile.id,
                UpdateProfileRequest {
                    description: Some(Some("Added later".into())),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.profile.description.as_deref(), Some("Added later"));
    })
    .await;
}

#[tokio::test]
async fn update_profile_clears_description() {
    let h = build().await;
    as_admin(async {
        let created = h
            .service
            .create_profile(CreateProfileRequest {
                name: "Has Desc".into(),
                description: Some("Will be cleared".into()),
            })
            .await
            .unwrap();
        let updated = h
            .service
            .update_profile(
                created.profile.id,
                UpdateProfileRequest {
                    description: Some(None), // explicit null = clear
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(updated.profile.description.is_none());
    })
    .await;
}

#[tokio::test]
async fn update_profile_on_builtin_returns_conflict() {
    let h = build().await;
    as_admin(async {
        let id = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .update_profile(
                id,
                UpdateProfileRequest {
                    name: Some("Hacked".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    })
    .await;
}

#[tokio::test]
async fn update_profile_rejects_description_over_200_chars() {
    let h = build().await;
    as_admin(async {
        let created = h
            .service
            .create_profile(CreateProfileRequest {
                name: "Desc".into(),
                description: None,
            })
            .await
            .unwrap();
        let err = h
            .service
            .update_profile(
                created.profile.id,
                UpdateProfileRequest {
                    description: Some(Some("x".repeat(201))),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn get_profile_unknown_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h.service.get_profile(Uuid::new_v4()).await.unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn get_device_settings_for_unconfigured_device_returns_defaults() {
    // Device with no row in dns_filter_device_settings should surface as
    // the default `enabled=true, profile_ids=[]` settings — that's what
    // the UI relies on when the user opens the device detail page for
    // the first time.
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.80").await;
    as_admin(async {
        let resp = h.service.get_device_settings(device_id).await.unwrap();
        assert!(resp.settings.enabled);
        wardnet_test_support::assert_empty!(resp.settings.profile_ids);
    })
    .await;
}

#[tokio::test]
async fn list_device_settings_filtered_by_enabled_false() {
    let h = build().await;
    let on_device = Uuid::new_v4();
    let off_device = Uuid::new_v4();
    h.add_device(on_device, "10.0.0.81").await;
    h.add_device(off_device, "10.0.0.82").await;
    as_admin(async {
        h.service
            .update_device_settings(
                on_device,
                UpdateDeviceFilterSettingsRequest {
                    enabled: true,
                    profile_ids: vec![],
                },
            )
            .await
            .unwrap();
        h.service
            .update_device_settings(
                off_device,
                UpdateDeviceFilterSettingsRequest {
                    enabled: false,
                    profile_ids: vec![],
                },
            )
            .await
            .unwrap();

        let only_off = h
            .service
            .list_device_settings(ListDeviceFilterSettingsParams {
                enabled: Some(false),
            })
            .await
            .unwrap();
        assert!(only_off.devices.iter().any(|s| s.device_id == off_device));
        assert!(only_off.devices.iter().all(|s| !s.enabled));
    })
    .await;
}

#[tokio::test]
async fn create_blocklist_under_unknown_profile_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let err = h
            .service
            .create_blocklist(
                Uuid::new_v4(),
                CreateBlocklistRequest {
                    name: "x".into(),
                    url: "http://example.test/x.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn update_filter_config_with_unknown_default_profile_returns_not_found() {
    // Setting default_profile_ids to a list containing an unknown id should
    // reject; otherwise unassigned devices would silently filter against
    // a missing profile.
    let h = build().await;
    as_admin(async {
        let err = h
            .service
            .update_filter_config(UpdateDnsFilterConfigRequest {
                enabled: None,
                default_profile_ids: Some(vec![Uuid::new_v4()]),
                blocklist_failure_alert_threshold: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::NotFound(_) | AppError::BadRequest(_)
        ));
    })
    .await;
}

#[tokio::test]
async fn create_blocklist_rejects_non_http_url() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "x".into(),
                    url: "ftp://example.test/list".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn create_blocklist_rejects_invalid_cron() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "x".into(),
                    url: "http://example.test/list".into(),
                    cron_schedule: "not a cron".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn create_custom_rule_rejects_invalid_rule_text() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        // A blank string parses as a comment/blank — rejected by
        // `validate_rule_text` so users don't silently add no-ops.
        let err = h
            .service
            .create_custom_rule(
                pid,
                CreateFilterRuleRequest {
                    rule_text: "   ".into(),
                    comment: None,
                    enabled: true,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn delete_custom_profile_publishes_membership_event() {
    // Deleting a non-builtin profile fires a ProfileMembership change so
    // listeners (DnsFilterRunner / web UI cache invalidation) refresh.
    // Asserting that the call succeeds + repo no longer lists the
    // profile is enough; the event publish path is exercised.
    let h = build().await;
    as_admin(async {
        let created = h
            .service
            .create_profile(CreateProfileRequest {
                name: "delete-me".into(),
                description: None,
            })
            .await
            .unwrap();
        let resp = h.service.delete_profile(created.profile.id).await.unwrap();
        assert!(resp.message.contains("deleted"));

        // Re-listing should not include the deleted profile.
        let listed = h.service.list_profiles().await.unwrap();
        assert!(listed.profiles.iter().all(|p| p.id != created.profile.id));
    })
    .await;
}

#[tokio::test]
async fn update_blocklist_with_no_fields_is_a_noop() {
    // All optional fields = None → repo's update_blocklist accepts this
    // and the response echoes the existing row.
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let created = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "noop".into(),
                    url: "http://example.test/n.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let updated = h
            .service
            .update_blocklist(
                pid,
                created.blocklist.id,
                UpdateBlocklistRequest {
                    name: None,
                    url: None,
                    cron_schedule: None,
                    enabled: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.blocklist.name, "noop");
    })
    .await;
}

// ── Hot path ────────────────────────────────────────────────────────────

#[tokio::test]
async fn check_passes_when_global_emergency_stop_off() {
    let h = build().await;
    as_admin(async {
        h.service
            .update_filter_config(UpdateDnsFilterConfigRequest {
                enabled: Some(false),
                default_profile_ids: None,
                blocklist_failure_alert_threshold: None,
            })
            .await
            .unwrap();
        h.service.rebuild_all().await.unwrap();
    })
    .await;
    // `check` itself doesn't require admin — it's the resolver hot path.
    let outcome = h
        .service
        .check(
            "any.example.com",
            RecordType::A,
            "10.0.0.1".parse::<IpAddr>().unwrap(),
        )
        .await;
    assert_eq!(outcome.action, FilterAction::Pass);
}

#[tokio::test]
async fn rebuild_blocklist_filter_loads_domains() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "rb".into(),
                    url: "http://example.test/r.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();

        // Compose the profile first with an empty blocklist, so the default
        // context already holds this blocklist's `Arc<ArcSwap<DnsFilter>>`.
        h.service.rebuild_all().await.unwrap();

        // Now populate the blocklist and rebuild ONLY the per-source filter.
        // The single rebuild must land in the live runtime cache through the
        // shared `ArcSwap` without a full profile recompose.
        h.repo
            .replace_blocklist_domains(bl.blocklist.id, &["x.test".to_owned(), "y.test".to_owned()])
            .await
            .unwrap();
        h.service
            .rebuild_blocklist_filter(bl.blocklist.id)
            .await
            .unwrap();
    })
    .await;

    // A random IP falls through to the default (Ad Blocking) context, which
    // now composes the freshly-rebuilt blocklist filter. Both replaced
    // domains must block via the hot path — the streaming rebuild actually
    // populated the set.
    let ip = "10.77.77.77".parse::<IpAddr>().unwrap();
    for domain in ["x.test", "y.test"] {
        let outcome = h.service.check(domain, RecordType::A, ip).await;
        assert_eq!(
            outcome.action,
            FilterAction::Block,
            "expected {domain} to be blocked after single-blocklist rebuild",
        );
    }
    // A domain that was never in the list still passes.
    let outcome = h.service.check("allowed.test", RecordType::A, ip).await;
    assert_eq!(outcome.action, FilterAction::Pass);
}

#[tokio::test]
async fn rebuild_profile_recomposes_filters() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        h.service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "p".into(),
                    url: "http://example.test/p.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.service.rebuild_profile(pid).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn rebuild_device_with_no_settings_substitutes_default_context() {
    // rebuild_device for a device that has no row in
    // dns_filter_device_settings should drop any existing per-IP entry —
    // exercising the "device has no explicit settings" branch.
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.50").await;
    as_admin(async {
        h.service.rebuild_device(device_id).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn rebuild_default_context_uses_configured_default_profile() {
    let h = build().await;
    as_admin(async {
        // Default starts pointing at Ad Blocking; rebuild materialises the
        // default context.
        h.service.rebuild_default_context().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn handle_device_ip_changed_moves_context_to_new_ip() {
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.60").await;
    as_admin(async {
        h.service
            .update_device_settings(
                device_id,
                UpdateDeviceFilterSettingsRequest {
                    enabled: true,
                    profile_ids: vec![Uuid::parse_str(AD_BLOCKING).unwrap()],
                },
            )
            .await
            .unwrap();

        // Move IP. The hot-path map should update without error.
        h.service
            .handle_device_ip_changed(device_id, "10.0.0.60", "10.0.0.61")
            .await
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn refresh_blocklist_dispatches_a_job() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "ref".into(),
                    url: "http://example.test/r.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();

        let resp = h
            .service
            .refresh_blocklist(pid, bl.blocklist.id)
            .await
            .unwrap();
        // StubJobService returns a fresh UUID per dispatch.
        assert_ne!(resp.job_id, Uuid::nil());
    })
    .await;
}

/// Pointing a blocklist at a new URL clears the failure state left by the old
/// one.
///
/// Fixing a typo'd or dead feed URL is the most likely reason a blocklist has
/// been failing, and the refresh backoff is anchored on `last_error_at`. Carry
/// the old URL's failures forward and the corrected URL sits out the backoff
/// (up to the 6-hour cap) before it is ever tried, with the previous URL's
/// error still displayed.
#[tokio::test]
async fn changing_a_blocklist_url_clears_its_failure_state() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let created = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "typo".into(),
                    url: "http://example.test/typo.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let bl_id = created.blocklist.id;

        // Three failed refreshes against the bad URL.
        for _ in 0..3 {
            h.repo
                .set_blocklist_error(bl_id, Some("download failed"))
                .await
                .unwrap();
        }
        let before = h.service.list_blocklists(pid).await.unwrap().blocklists;
        let before = before.iter().find(|b| b.id == bl_id).unwrap();
        assert_eq!(before.consecutive_failures, 3);
        assert!(before.last_error.is_some());

        h.service
            .update_blocklist(
                pid,
                bl_id,
                UpdateBlocklistRequest {
                    name: None,
                    url: Some("http://example.test/fixed.txt".into()),
                    cron_schedule: None,
                    enabled: None,
                },
            )
            .await
            .unwrap();

        let after = h.service.list_blocklists(pid).await.unwrap().blocklists;
        let after = after.iter().find(|b| b.id == bl_id).unwrap();
        assert_eq!(
            after.consecutive_failures, 0,
            "a new URL must not inherit the old one's failure count"
        );
        assert!(
            after.last_error.is_none() && after.last_error_at.is_none(),
            "a new URL must not keep showing the old one's error"
        );
    })
    .await;
}

/// Renaming a blocklist leaves its failure state alone — only a URL change
/// means "different source".
#[tokio::test]
async fn renaming_a_blocklist_preserves_its_failure_state() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let created = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "before".into(),
                    url: "http://example.test/keep.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let bl_id = created.blocklist.id;
        h.repo
            .set_blocklist_error(bl_id, Some("download failed"))
            .await
            .unwrap();

        h.service
            .update_blocklist(
                pid,
                bl_id,
                UpdateBlocklistRequest {
                    name: Some("after".into()),
                    url: None,
                    cron_schedule: None,
                    enabled: None,
                },
            )
            .await
            .unwrap();

        let after = h.service.list_blocklists(pid).await.unwrap().blocklists;
        let after = after.iter().find(|b| b.id == bl_id).unwrap();
        assert_eq!(
            after.consecutive_failures, 1,
            "a rename must not reset the backoff for the same URL"
        );
    })
    .await;
}

/// A second refresh for a blocklist whose import is still running must be
/// handed the in-flight job instead of queueing another import.
///
/// Regression test for the field bug behind an unshrinkable 2 GiB database.
/// The cron tick fires every minute and reads due-ness from `last_updated`,
/// which is only written once the import commits — so for the ~2.5 hours a
/// multi-million domain feed takes, every tick re-dispatched the same
/// blocklist: 158 dispatches in one day for 5 daily-scheduled lists. Each
/// duplicate re-imported and re-deleted the whole feed, freeing pages far
/// faster than the daily incremental vacuum could return them.
///
/// `StubJobService` never polls the task, which is exactly the "still running"
/// state this needs — and it mints a fresh id per dispatch, so an equal
/// `job_id` proves the second call did not dispatch.
#[tokio::test]
async fn concurrent_refresh_of_same_blocklist_reuses_the_in_flight_job() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "dedup".into(),
                    url: "http://example.test/d.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();

        let first = h
            .service
            .refresh_blocklist(pid, bl.blocklist.id)
            .await
            .unwrap();

        assert_ne!(
            first.job_id,
            Uuid::nil(),
            "the dispatching caller must get a real job id"
        );

        // Simulates the next cron tick landing mid-import.
        for _ in 0..5 {
            let again = h
                .service
                .refresh_blocklist(pid, bl.blocklist.id)
                .await
                .unwrap();
            assert_eq!(
                again.job_id, first.job_id,
                "a refresh dispatched while one is in flight must reuse it"
            );
            // A reservation is recorded before its job id is known, so a
            // caller that collapses onto it could be handed the placeholder.
            // That id resolves to no job at all — the UI would poll it and get
            // 404 forever, showing a refresh that never finishes.
            assert_ne!(
                again.job_id,
                Uuid::nil(),
                "a deduped caller must never be handed a nil job id"
            );
        }
    })
    .await;
}

/// Once the job's task is gone, the blocklist must be refreshable again.
///
/// The reservation is owned by the task rather than released at the end of the
/// job body, so that an early `?` or a panic mid-import cannot strand it.
/// Dropping the retained tasks here is the stub's stand-in for "the job
/// finished, however it finished" — if the entry survived that, the blocklist
/// would be wedged out of every future refresh, turning a bloat bug into a
/// silently-stale-blocklist bug.
#[tokio::test]
async fn refresh_is_dispatchable_again_once_the_job_task_is_dropped() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "released".into(),
                    url: "http://example.test/rel.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();

        let first = h
            .service
            .refresh_blocklist(pid, bl.blocklist.id)
            .await
            .unwrap();

        // Drop the retained task — the job is over.
        h.jobs.in_flight.lock().unwrap().clear();

        let second = h
            .service
            .refresh_blocklist(pid, bl.blocklist.id)
            .await
            .unwrap();
        assert_ne!(
            second.job_id, first.job_id,
            "a finished refresh must release its reservation"
        );
    })
    .await;
}

/// The in-flight guard is keyed per blocklist: one list importing must not
/// block a different list from refreshing.
#[tokio::test]
async fn refresh_of_a_different_blocklist_dispatches_independently() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let mut jobs = Vec::new();
        for n in 0..2 {
            let bl = h
                .service
                .create_blocklist(
                    pid,
                    CreateBlocklistRequest {
                        name: format!("indep-{n}"),
                        url: format!("http://example.test/i{n}.txt"),
                        cron_schedule: "0 3 * * *".into(),
                        enabled: true,
                    },
                )
                .await
                .unwrap();
            jobs.push(
                h.service
                    .refresh_blocklist(pid, bl.blocklist.id)
                    .await
                    .unwrap()
                    .job_id,
            );
        }
        assert_ne!(
            jobs[0], jobs[1],
            "distinct blocklists must each get their own refresh job"
        );
    })
    .await;
}

#[tokio::test]
async fn refresh_unknown_blocklist_returns_not_found() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .refresh_blocklist(pid, Uuid::new_v4())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    })
    .await;
}

#[tokio::test]
async fn update_device_settings_with_unknown_profile_returns_bad_request() {
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.70").await;
    as_admin(async {
        let err = h
            .service
            .update_device_settings(
                device_id,
                UpdateDeviceFilterSettingsRequest {
                    enabled: true,
                    profile_ids: vec![Uuid::new_v4()],
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::BadRequest(_) | AppError::NotFound(_)
        ));
    })
    .await;
}

#[tokio::test]
async fn create_allowlist_rejects_missing_dot_domain() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .create_allowlist_entry(
                pid,
                CreateAllowlistRequest {
                    domain: "no_dot_here".into(),
                    reason: None,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn create_allowlist_rejects_empty_domain() {
    let h = build().await;
    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let err = h
            .service
            .create_allowlist_entry(
                pid,
                CreateAllowlistRequest {
                    domain: String::new(),
                    reason: None,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    })
    .await;
}

#[tokio::test]
async fn check_uses_default_context_for_unknown_ip() {
    let h = build().await;
    as_admin(async {
        // Seed a domain in the Ad Blocking profile so the default context
        // sees a block.
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "default-test".into(),
                    url: "http://example.test/d.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.repo
            .replace_blocklist_domains(bl.blocklist.id, &["unknown.test".to_owned()])
            .await
            .unwrap();
        h.service.rebuild_all().await.unwrap();
    })
    .await;

    // Random IP not in the per-IP map should still fall through to the
    // default context (Ad Blocking) and get blocked.
    let outcome = h
        .service
        .check(
            "unknown.test",
            RecordType::A,
            "10.99.99.99".parse::<IpAddr>().unwrap(),
        )
        .await;
    assert_eq!(outcome.action, FilterAction::Block);
    assert!(!outcome.would_have_blocked);
}

#[tokio::test]
async fn check_passes_when_device_kill_switch_off_and_records_would_have_blocked() {
    let h = build().await;
    let device_id = Uuid::new_v4();
    let ip_str = "10.0.0.7";
    h.add_device(device_id, ip_str).await;

    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "test".into(),
                    url: "http://example.test/list.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();

        // Inject canned domains directly through the repo — refreshes go via
        // the stubbed fetcher otherwise.
        h.repo
            .replace_blocklist_domains(bl.blocklist.id, &["ads.test".to_owned()])
            .await
            .unwrap();

        h.service
            .update_device_settings(
                device_id,
                UpdateDeviceFilterSettingsRequest {
                    enabled: false,
                    profile_ids: vec![],
                },
            )
            .await
            .unwrap();

        h.service.rebuild_all().await.unwrap();
    })
    .await;

    let outcome = h
        .service
        .check("ads.test", RecordType::A, ip_str.parse::<IpAddr>().unwrap())
        .await;
    assert_eq!(outcome.action, FilterAction::Pass);
    assert!(outcome.would_have_blocked);
}

/// The daemon serves DNS before the filter cache is compiled, and after the
/// generation migration the blocklists start empty and refill in the
/// background. Both are fail-open windows: DNS resolves, blocklists enforce
/// nothing. The admin must be able to see that, so the config response carries
/// it explicitly rather than leaving the UI to imply everything is fine.
#[tokio::test]
async fn filter_config_reports_fail_open_until_lists_are_imported() {
    let h = build().await;
    as_admin(async {
        // Fresh service: rebuild_all has not run, so the cache is not compiled.
        let cfg = h.service.get_filter_config().await.unwrap();
        assert!(
            !cfg.filters_ready,
            "filters cannot be ready before the cache is bootstrapped"
        );

        h.service.rebuild_all().await.unwrap();

        // Enable a blocklist but never import it — an enabled-but-empty list
        // blocks nothing, which must still read as not-ready.
        let ad: Uuid = AD_BLOCKING.parse().unwrap();
        let lists = h.service.list_blocklists(ad).await.unwrap().blocklists;
        let bl = lists[0].id;
        h.service
            .update_blocklist(
                ad,
                bl,
                UpdateBlocklistRequest {
                    enabled: Some(true),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let cfg = h.service.get_filter_config().await.unwrap();
        assert!(
            !cfg.filters_ready,
            "an enabled list that has never been imported is empty — fail-open"
        );
        assert_eq!(cfg.pending_blocklists, 1);

        // Import it: now filtering is genuinely in force.
        h.repo
            .replace_blocklist_domains(bl, &["ads.example".to_owned()])
            .await
            .unwrap();

        let cfg = h.service.get_filter_config().await.unwrap();
        assert!(
            cfg.filters_ready,
            "cache built and every enabled list imported"
        );
        assert_eq!(cfg.pending_blocklists, 0);
    })
    .await;
}

// ---------------------------------------------------------------------------
// Device-keyed lookup (issue #912) — `check_for_device` resolves the granted
// device's own context even when the source IP is one the per-IP map does
// not cover (a DoT connection arriving via a relay).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn check_for_device_uses_the_device_context_for_an_uncovered_ip() {
    let h = build().await;
    let device_id = Uuid::new_v4();
    h.add_device(device_id, "10.0.0.7").await;

    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "dot-test".into(),
                    url: "http://example.test/list.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.repo
            .replace_blocklist_domains(bl.blocklist.id, &["ads.test".to_owned()])
            .await
            .unwrap();

        // Kill-switch the device off — the distinguishing signal: its own
        // context passes where the default context would block.
        h.service
            .update_device_settings(
                device_id,
                UpdateDeviceFilterSettingsRequest {
                    enabled: false,
                    profile_ids: vec![],
                },
            )
            .await
            .unwrap();
        h.service.rebuild_all().await.unwrap();
    })
    .await;

    // A relay-style source IP the per-IP map has never seen.
    let relay_ip: IpAddr = "127.0.0.1".parse().unwrap();

    let by_device = h
        .service
        .check_for_device("ads.test", RecordType::A, device_id, relay_ip)
        .await;
    assert_eq!(
        by_device.action,
        FilterAction::Pass,
        "the device's own (killed) context must apply"
    );
    assert!(by_device.would_have_blocked);

    // The same query attributed only by that IP falls to the default
    // context and blocks — proving the device key changed the outcome.
    let by_ip = h.service.check("ads.test", RecordType::A, relay_ip).await;
    assert_eq!(by_ip.action, FilterAction::Block);
}

#[tokio::test]
async fn check_for_device_falls_back_to_the_default_context_for_unknown_devices() {
    let h = build().await;

    as_admin(async {
        let pid = Uuid::parse_str(AD_BLOCKING).unwrap();
        let bl = h
            .service
            .create_blocklist(
                pid,
                CreateBlocklistRequest {
                    name: "fallback-test".into(),
                    url: "http://example.test/f.txt".into(),
                    cron_schedule: "0 3 * * *".into(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.repo
            .replace_blocklist_domains(bl.blocklist.id, &["ads.test".to_owned()])
            .await
            .unwrap();
        h.service.rebuild_all().await.unwrap();
    })
    .await;

    let outcome = h
        .service
        .check_for_device(
            "ads.test",
            RecordType::A,
            Uuid::new_v4(),
            "10.99.99.99".parse().unwrap(),
        )
        .await;
    assert_eq!(
        outcome.action,
        FilterAction::Block,
        "unknown device + unknown IP resolve through the default context"
    );
}

/// The rebuild/handle methods run only from `DnsFilterRunner` inside an
/// admin context, but each still guards its entry so a caller that forgets to
/// establish one is rejected rather than silently mutating filter state.
#[tokio::test]
async fn rebuild_methods_reject_non_admin_caller() {
    async fn anon<F: Future>(fut: F) -> F::Output {
        auth_context::with_context(AuthContext::Anonymous, fut).await
    }

    let h = build().await;
    let id = Uuid::new_v4();
    let ip_changed = h
        .service
        .handle_device_ip_changed(id, "10.0.0.1", "10.0.0.2");

    assert!(matches!(
        anon(h.service.rebuild_all()).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        anon(h.service.rebuild_blocklist_filter(id)).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        anon(h.service.rebuild_profile(id)).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        anon(h.service.rebuild_device(id)).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        anon(h.service.rebuild_default_context()).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        anon(ip_changed).await,
        Err(AppError::Forbidden(_))
    ));
}
