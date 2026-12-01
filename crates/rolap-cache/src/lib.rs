//! L0-L3 caching layers (`moka`): schema metadata, dimension members,
//! compiled query plans, and bounded query result cache.
//!
//! See `docs/ARCHITECTURE.md` §3.8 and `plans/MULTI-CATALOG-CACHE-POOLING-SPEC.md`.
//! Every query-scoped tier (L1, L2, L3) includes the caller's resolved security
//! `role` in its cache key so row-level security predicates (ADR-0001) never
//! cross-contaminate across roles.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use moka::sync::Cache as MokaCache;
use serde::{Deserialize, Serialize};

/// Errors produced by `rolap-cache`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid cache configuration: {0}")]
    InvalidConfig(String),
    #[error("not yet implemented: {0}")]
    NotImplemented(&'static str),
}

/// Deterministic 64-bit FNV-1a hash for MDX text cache keys.
pub fn hash_mdx(mdx: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash = FNV_OFFSET;
    for byte in mdx.trim().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Configuration for the four-tier L0-L3 cache manager.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheConfig {
    pub enabled: bool,
    pub l0_max_entries: u64,
    pub l1_max_entries: u64,
    pub l2_max_entries: u64,
    /// Byte budget enforced on L3 via weigher.
    pub l3_max_bytes: u64,
    pub l0_ttl_secs: u64,
    pub l1_ttl_secs: u64,
    pub l2_ttl_secs: u64,
    pub l3_ttl_secs: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            l0_max_entries: 128,
            l1_max_entries: 4_096,
            l2_max_entries: 2_048,
            l3_max_bytes: 128 * 1024 * 1024, // 128 MiB
            l0_ttl_secs: 300,
            l1_ttl_secs: 300,
            l2_ttl_secs: 600,
            l3_ttl_secs: 120,
        }
    }
}

/// L0 cache key: catalog-scoped schema metadata.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SchemaCacheKey {
    pub catalog: String,
}

/// L0 cached schema entry.
#[derive(Debug, Clone)]
pub struct CachedSchemaMetadata {
    pub fingerprint: String,
    pub payload: Vec<u8>,
}

/// L1 cache key: role-scoped dimension member list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MemberCacheKey {
    pub catalog: String,
    pub cube: String,
    pub hierarchy: String,
    pub level: String,
    pub role: String,
}

/// L1 cached member list.
#[derive(Debug, Clone)]
pub struct CachedMemberList {
    pub members: Vec<String>,
}

/// L2 cache key: compiled plan & dialect SQL.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlanCacheKey {
    pub catalog: String,
    pub cube: String,
    pub mdx_hash: u64,
    pub role: String,
    pub backend: String,
}

/// L2 cached compiled query plan & SQL.
#[derive(Debug, Clone)]
pub struct CachedCompiledPlan {
    pub sql: String,
    pub plan_summary: String,
}

/// L3 cache key: full MDDataSet / query result.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResultCacheKey {
    pub catalog: String,
    pub cube: String,
    pub mdx_hash: u64,
    pub role: String,
    pub backend: String,
}

/// L3 cached result payload weighed against [`CacheConfig::l3_max_bytes`].
#[derive(Debug, Clone)]
pub struct CachedQueryResult {
    pub cellset_xml: String,
    pub sql: Option<String>,
    pub row_count: usize,
    pub approx_bytes: usize,
}

impl CachedQueryResult {
    pub fn from_xml(cellset_xml: String, sql: Option<String>, row_count: usize) -> Self {
        let approx_bytes = cellset_xml.len() + sql.as_ref().map_or(0, String::len) + 64;
        Self {
            cellset_xml,
            sql,
            row_count,
            approx_bytes,
        }
    }
}

/// Per-tier atomic counters.
#[derive(Debug, Default)]
struct TierCounters {
    hits: AtomicU64,
    misses: AtomicU64,
}

impl TierCounters {
    fn record_hit(&self) {
        self.hits.fetch_add(1, Ordering::Relaxed);
    }

    fn record_miss(&self) {
        self.misses.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> (u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.misses.load(Ordering::Relaxed),
        )
    }
}

/// Serializable counter pair for `/cache/stats`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: u64,
}

/// Point-in-time snapshot of all cache tiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStatsSnapshot {
    pub enabled: bool,
    pub l0_schema: TierStats,
    pub l1_members: TierStats,
    pub l2_plans: TierStats,
    pub l3_results: TierStats,
    pub l3_weighted_bytes: u64,
    pub l3_max_bytes: u64,
    pub invalidations: u64,
}

/// Four-tier in-process cache backed by `moka`.
pub struct CacheManager {
    config: CacheConfig,
    l0_schema: MokaCache<SchemaCacheKey, CachedSchemaMetadata>,
    l1_members: MokaCache<MemberCacheKey, CachedMemberList>,
    l2_plans: MokaCache<PlanCacheKey, CachedCompiledPlan>,
    l3_results: MokaCache<ResultCacheKey, CachedQueryResult>,
    l0_counters: TierCounters,
    l1_counters: TierCounters,
    l2_counters: TierCounters,
    l3_counters: TierCounters,
    invalidations: AtomicU64,
}

impl CacheManager {
    /// Construct a new L0-L3 cache manager from `config`.
    pub fn new(config: CacheConfig) -> Self {
        let l0_schema = MokaCache::builder()
            .max_capacity(config.l0_max_entries.max(1))
            .time_to_live(Duration::from_secs(config.l0_ttl_secs.max(1)))
            .build();

        let l1_members = MokaCache::builder()
            .max_capacity(config.l1_max_entries.max(1))
            .time_to_live(Duration::from_secs(config.l1_ttl_secs.max(1)))
            .build();

        let l2_plans = MokaCache::builder()
            .max_capacity(config.l2_max_entries.max(1))
            .time_to_live(Duration::from_secs(config.l2_ttl_secs.max(1)))
            .build();

        let l3_results = MokaCache::builder()
            .max_capacity(config.l3_max_bytes.max(1))
            .weigher(|_k: &ResultCacheKey, v: &CachedQueryResult| -> u32 {
                v.approx_bytes.clamp(64, u32::MAX as usize) as u32
            })
            .time_to_live(Duration::from_secs(config.l3_ttl_secs.max(1)))
            .build();

        Self {
            config,
            l0_schema,
            l1_members,
            l2_plans,
            l3_results,
            l0_counters: TierCounters::default(),
            l1_counters: TierCounters::default(),
            l2_counters: TierCounters::default(),
            l3_counters: TierCounters::default(),
            invalidations: AtomicU64::new(0),
        }
    }

    /// Construct a cache manager whose reads/writes pass through as misses.
    pub fn disabled() -> Self {
        Self::new(CacheConfig {
            enabled: false,
            ..CacheConfig::default()
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn config(&self) -> &CacheConfig {
        &self.config
    }

    // ── L0 Schema ───────────────────────────────────────────────────────

    pub fn get_schema(&self, key: &SchemaCacheKey) -> Option<CachedSchemaMetadata> {
        if !self.config.enabled {
            self.l0_counters.record_miss();
            return None;
        }
        match self.l0_schema.get(key) {
            Some(v) => {
                self.l0_counters.record_hit();
                Some(v)
            }
            None => {
                self.l0_counters.record_miss();
                None
            }
        }
    }

    pub fn put_schema(&self, key: SchemaCacheKey, value: CachedSchemaMetadata) {
        if self.config.enabled && self.config.l0_max_entries > 0 {
            self.l0_schema.insert(key, value);
        }
    }

    // ── L1 Dimension Members ────────────────────────────────────────────

    pub fn get_members(&self, key: &MemberCacheKey) -> Option<CachedMemberList> {
        if !self.config.enabled {
            self.l1_counters.record_miss();
            return None;
        }
        match self.l1_members.get(key) {
            Some(v) => {
                self.l1_counters.record_hit();
                Some(v)
            }
            None => {
                self.l1_counters.record_miss();
                None
            }
        }
    }

    pub fn put_members(&self, key: MemberCacheKey, value: CachedMemberList) {
        if self.config.enabled && self.config.l1_max_entries > 0 {
            self.l1_members.insert(key, value);
        }
    }

    // ── L2 Compiled Plans ───────────────────────────────────────────────

    pub fn get_plan(&self, key: &PlanCacheKey) -> Option<CachedCompiledPlan> {
        if !self.config.enabled {
            self.l2_counters.record_miss();
            return None;
        }
        match self.l2_plans.get(key) {
            Some(v) => {
                self.l2_counters.record_hit();
                Some(v)
            }
            None => {
                self.l2_counters.record_miss();
                None
            }
        }
    }

    pub fn put_plan(&self, key: PlanCacheKey, value: CachedCompiledPlan) {
        if self.config.enabled && self.config.l2_max_entries > 0 {
            self.l2_plans.insert(key, value);
        }
    }

    // ── L3 Result Cache ─────────────────────────────────────────────────

    pub fn get_result(&self, key: &ResultCacheKey) -> Option<CachedQueryResult> {
        if !self.config.enabled || self.config.l3_max_bytes == 0 {
            self.l3_counters.record_miss();
            return None;
        }
        match self.l3_results.get(key) {
            Some(v) => {
                self.l3_counters.record_hit();
                Some(v)
            }
            None => {
                self.l3_counters.record_miss();
                None
            }
        }
    }

    pub fn put_result(&self, key: ResultCacheKey, value: CachedQueryResult) {
        if self.config.enabled && self.config.l3_max_bytes > 0 {
            self.l3_results.insert(key, value);
        }
    }

    // ── Invalidation & Stats ────────────────────────────────────────────

    /// Synchronize moka pending internal maintenance tasks before reading stats.
    pub fn sync_pending(&self) {
        self.l0_schema.run_pending_tasks();
        self.l1_members.run_pending_tasks();
        self.l2_plans.run_pending_tasks();
        self.l3_results.run_pending_tasks();
    }

    /// Invalidate all L0-L3 entries belonging to `catalog`.
    pub fn invalidate_catalog(&self, catalog: &str) -> u64 {
        let mut removed = 0u64;

        let l0_keys: Vec<_> = self
            .l0_schema
            .iter()
            .filter(|(k, _)| k.catalog == catalog)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l0_keys {
            self.l0_schema.invalidate(&k);
            removed += 1;
        }

        let l1_keys: Vec<_> = self
            .l1_members
            .iter()
            .filter(|(k, _)| k.catalog == catalog)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l1_keys {
            self.l1_members.invalidate(&k);
            removed += 1;
        }

        let l2_keys: Vec<_> = self
            .l2_plans
            .iter()
            .filter(|(k, _)| k.catalog == catalog)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l2_keys {
            self.l2_plans.invalidate(&k);
            removed += 1;
        }

        let l3_keys: Vec<_> = self
            .l3_results
            .iter()
            .filter(|(k, _)| k.catalog == catalog)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l3_keys {
            self.l3_results.invalidate(&k);
            removed += 1;
        }

        self.sync_pending();
        if removed > 0 {
            self.invalidations.fetch_add(removed, Ordering::Relaxed);
        }
        tracing::info!(target: "cache", catalog, removed, "invalidated catalog caches");
        removed
    }

    /// Invalidate L1-L3 entries for a single cube within `catalog`.
    pub fn invalidate_cube(&self, catalog: &str, cube: &str) -> u64 {
        let mut removed = 0u64;

        let l1_keys: Vec<_> = self
            .l1_members
            .iter()
            .filter(|(k, _)| k.catalog == catalog && k.cube == cube)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l1_keys {
            self.l1_members.invalidate(&k);
            removed += 1;
        }

        let l2_keys: Vec<_> = self
            .l2_plans
            .iter()
            .filter(|(k, _)| k.catalog == catalog && k.cube == cube)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l2_keys {
            self.l2_plans.invalidate(&k);
            removed += 1;
        }

        let l3_keys: Vec<_> = self
            .l3_results
            .iter()
            .filter(|(k, _)| k.catalog == catalog && k.cube == cube)
            .map(|(k, _)| (*k).clone())
            .collect();
        for k in l3_keys {
            self.l3_results.invalidate(&k);
            removed += 1;
        }

        self.sync_pending();
        if removed > 0 {
            self.invalidations.fetch_add(removed, Ordering::Relaxed);
        }
        tracing::info!(target: "cache", catalog, cube, removed, "invalidated cube caches");
        removed
    }

    /// Flush all four tiers.
    pub fn clear_all(&self) {
        self.sync_pending();
        let approx = self.l0_schema.entry_count()
            + self.l1_members.entry_count()
            + self.l2_plans.entry_count()
            + self.l3_results.entry_count();
        self.l0_schema.invalidate_all();
        self.l1_members.invalidate_all();
        self.l2_plans.invalidate_all();
        self.l3_results.invalidate_all();
        self.sync_pending();
        self.invalidations
            .fetch_add(approx.max(1), Ordering::Relaxed);
        tracing::info!(target: "cache", approx, "cleared all cache tiers");
    }

    /// Snapshot metrics across all tiers.
    pub fn stats(&self) -> CacheStatsSnapshot {
        self.sync_pending();
        let (l0_h, l0_m) = self.l0_counters.snapshot();
        let (l1_h, l1_m) = self.l1_counters.snapshot();
        let (l2_h, l2_m) = self.l2_counters.snapshot();
        let (l3_h, l3_m) = self.l3_counters.snapshot();

        CacheStatsSnapshot {
            enabled: self.config.enabled,
            l0_schema: TierStats {
                hits: l0_h,
                misses: l0_m,
                entries: self.l0_schema.entry_count(),
            },
            l1_members: TierStats {
                hits: l1_h,
                misses: l1_m,
                entries: self.l1_members.entry_count(),
            },
            l2_plans: TierStats {
                hits: l2_h,
                misses: l2_m,
                entries: self.l2_plans.entry_count(),
            },
            l3_results: TierStats {
                hits: l3_h,
                misses: l3_m,
                entries: self.l3_results.entry_count(),
            },
            l3_weighted_bytes: self.l3_results.weighted_size(),
            l3_max_bytes: if self.config.enabled {
                self.config.l3_max_bytes
            } else {
                0
            },
            invalidations: self.invalidations.load(Ordering::Relaxed),
        }
    }
}

impl Default for CacheManager {
    fn default() -> Self {
        Self::new(CacheConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_cache_always_misses_and_stores_nothing() {
        let mgr = CacheManager::disabled();
        let key = MemberCacheKey {
            catalog: "FoodMart".into(),
            cube: "Sales".into(),
            hierarchy: "Product".into(),
            level: "Brand".into(),
            role: "admin".into(),
        };
        mgr.put_members(
            key.clone(),
            CachedMemberList {
                members: vec!["A".into()],
            },
        );
        assert!(mgr.get_members(&key).is_none());
        let stats = mgr.stats();
        assert!(!stats.enabled);
        assert_eq!(stats.l1_members.entries, 0);
        assert_eq!(stats.l1_members.misses, 1);
    }

    #[test]
    fn role_isolation_prevents_rls_cache_leakage() {
        let mgr = CacheManager::default();
        let mdx = "SELECT [Measures].[Unit Sales] ON COLUMNS FROM [Sales]";
        let hash = hash_mdx(mdx);

        let key_admin = ResultCacheKey {
            catalog: "FoodMart".into(),
            cube: "Sales".into(),
            mdx_hash: hash,
            role: "admin".into(),
            backend: "clickhouse".into(),
        };
        let key_west = ResultCacheKey {
            catalog: "FoodMart".into(),
            cube: "Sales".into(),
            mdx_hash: hash,
            role: "west_only".into(),
            backend: "clickhouse".into(),
        };

        mgr.put_result(
            key_admin.clone(),
            CachedQueryResult::from_xml("<root>admin</root>".into(), None, 10),
        );

        assert!(mgr.get_result(&key_admin).is_some());
        assert!(
            mgr.get_result(&key_west).is_none(),
            "a distinct RLS role must not read another role's cached result"
        );
    }

    #[test]
    fn invalidate_catalog_and_cube_are_scoped() {
        let mgr = CacheManager::default();
        let mdx_hash = hash_mdx("SELECT {} ON COLUMNS FROM [Sales]");

        mgr.put_schema(
            SchemaCacheKey {
                catalog: "FoodMart".into(),
            },
            CachedSchemaMetadata {
                fingerprint: "v1".into(),
                payload: vec![1, 2, 3],
            },
        );
        mgr.put_schema(
            SchemaCacheKey {
                catalog: "Finance".into(),
            },
            CachedSchemaMetadata {
                fingerprint: "v1".into(),
                payload: vec![4],
            },
        );
        mgr.put_plan(
            PlanCacheKey {
                catalog: "FoodMart".into(),
                cube: "Sales".into(),
                mdx_hash,
                role: "".into(),
                backend: "clickhouse".into(),
            },
            CachedCompiledPlan {
                sql: "SELECT 1".into(),
                plan_summary: "Aggregate".into(),
            },
        );
        mgr.put_plan(
            PlanCacheKey {
                catalog: "FoodMart".into(),
                cube: "Inventory".into(),
                mdx_hash,
                role: "".into(),
                backend: "clickhouse".into(),
            },
            CachedCompiledPlan {
                sql: "SELECT 2".into(),
                plan_summary: "Aggregate".into(),
            },
        );

        let removed_cube = mgr.invalidate_cube("FoodMart", "Sales");
        assert_eq!(removed_cube, 1);
        assert!(mgr
            .get_plan(&PlanCacheKey {
                catalog: "FoodMart".into(),
                cube: "Inventory".into(),
                mdx_hash,
                role: "".into(),
                backend: "clickhouse".into(),
            })
            .is_some());

        let removed_cat = mgr.invalidate_catalog("FoodMart");
        assert_eq!(removed_cat, 2);
        assert!(mgr
            .get_schema(&SchemaCacheKey {
                catalog: "Finance".into(),
            })
            .is_some());

        mgr.clear_all();
        let stats = mgr.stats();
        assert_eq!(stats.l0_schema.entries, 0);
        assert!(stats.invalidations >= 3);
    }

    #[test]
    fn l3_weigher_bounds_byte_capacity() {
        let mgr = CacheManager::new(CacheConfig {
            l3_max_bytes: 512,
            ..CacheConfig::default()
        });
        for i in 0..8u64 {
            mgr.put_result(
                ResultCacheKey {
                    catalog: "FoodMart".into(),
                    cube: "Sales".into(),
                    mdx_hash: i,
                    role: "".into(),
                    backend: "clickhouse".into(),
                },
                CachedQueryResult {
                    cellset_xml: "x".repeat(200),
                    sql: None,
                    row_count: 1,
                    approx_bytes: 256,
                },
            );
        }
        let stats = mgr.stats();
        assert!(
            stats.l3_weighted_bytes <= 512,
            "weighted size {} exceeded 512",
            stats.l3_weighted_bytes
        );
    }
}
