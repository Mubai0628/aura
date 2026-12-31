use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aura_domain_common::{NetworkGrantId, UtcTimestamp};
use aura_permission_domain::{NetworkGrant, NetworkGrantIdentityScope, NormalizedOrigin};
use aura_persistence::PersistenceCoordinator;
use aura_security_contract::{
    InvocationIdentity, NetworkCallerKind, NetworkDataClass, NetworkDestinationClass,
    PermissionGrantLifetime, ResolvedNetworkDestination,
};

use crate::NetworkControlError;

pub trait NetworkGrantStore: Send + Sync {
    fn get(&self, id: NetworkGrantId) -> Option<NetworkGrant>;
}

#[derive(Clone, Default)]
pub struct InMemoryNetworkGrantStore {
    grants: Arc<Mutex<BTreeMap<NetworkGrantId, NetworkGrant>>>,
}

impl InMemoryNetworkGrantStore {
    pub fn insert(&self, grant: NetworkGrant) -> Result<(), NetworkControlError> {
        self.grants
            .lock()
            .map_err(|_| NetworkControlError::Transport("network grant store poisoned".to_owned()))?
            .insert(grant.id, grant);
        Ok(())
    }

    pub fn revoke(&self, id: NetworkGrantId) -> Result<bool, NetworkControlError> {
        let mut grants = self.grants.lock().map_err(|_| {
            NetworkControlError::Transport("network grant store poisoned".to_owned())
        })?;
        let Some(grant) = grants.get_mut(&id) else {
            return Ok(false);
        };
        grant.revoked_at = Some(UtcTimestamp::now());
        Ok(true)
    }
}

impl NetworkGrantStore for InMemoryNetworkGrantStore {
    fn get(&self, id: NetworkGrantId) -> Option<NetworkGrant> {
        self.grants.lock().ok()?.get(&id).cloned()
    }
}

#[derive(Clone)]
pub struct PersistenceNetworkGrantStore {
    persistence: PersistenceCoordinator,
}

impl PersistenceNetworkGrantStore {
    #[must_use]
    pub const fn new(persistence: PersistenceCoordinator) -> Self {
        Self { persistence }
    }
}

impl NetworkGrantStore for PersistenceNetworkGrantStore {
    fn get(&self, id: NetworkGrantId) -> Option<NetworkGrant> {
        self.persistence.network_grant(id).ok().flatten()
    }
}

pub(crate) struct GrantMatchQuery<'a> {
    pub identity: &'a InvocationIdentity,
    pub caller: NetworkCallerKind,
    pub origin: &'a NormalizedOrigin,
    pub destination: &'a ResolvedNetworkDestination,
    pub method: &'a str,
    pub data_classes: &'a [NetworkDataClass],
    pub upload_bytes: u64,
    pub download_limit: u64,
}

pub(crate) fn matching_grants(
    grants: &[NetworkGrant],
    query: GrantMatchQuery<'_>,
) -> Result<Vec<NetworkGrant>, NetworkControlError> {
    let now = UtcTimestamp::now();
    let mut matched = Vec::new();
    let mut saw_expired = false;
    for grant in grants {
        if grant.revoked_at.is_some() {
            continue;
        }
        if grant.expires_at.is_some_and(|expires| expires.value() <= now.value()) {
            saw_expired = true;
            continue;
        }
        if !identity_matches(grant, query.identity, query.caller)
            || !grant.origins.contains(query.origin)
            || !query
                .destination
                .classes
                .iter()
                .all(|class| grant.destination_classes.contains(class))
            || !grant.methods.iter().any(|allowed| allowed.eq_ignore_ascii_case(query.method))
            || !query.data_classes.iter().all(|class| grant.allowed_data_classes.contains(class))
            || grant.max_upload_bytes.is_some_and(|max| query.upload_bytes > max)
            || grant.max_download_bytes.is_some_and(|max| query.download_limit > max)
        {
            continue;
        }
        if query.destination.classes.contains(&NetworkDestinationClass::Metadata)
            && grant.lifetime != PermissionGrantLifetime::Once
        {
            continue;
        }
        matched.push(grant.clone());
    }
    if matched.is_empty() && saw_expired {
        Err(NetworkControlError::GrantExpired)
    } else {
        Ok(matched)
    }
}

fn identity_matches(
    grant: &NetworkGrant,
    identity: &InvocationIdentity,
    caller: NetworkCallerKind,
) -> bool {
    match grant.identity_scope {
        NetworkGrantIdentityScope::Session => {
            identity.session_id.is_some_and(|id| id.to_string() == grant.identity_scope_id)
        }
        NetworkGrantIdentityScope::TurnTask => {
            identity.turn_task_id.is_some_and(|id| id.to_string() == grant.identity_scope_id)
        }
        NetworkGrantIdentityScope::SandboxExecution => caller == NetworkCallerKind::SandboxProcess,
        NetworkGrantIdentityScope::SystemComponent => {
            identity.principal_id.to_string() == grant.identity_scope_id
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RateLimitKind {
    GlobalConcurrency,
    PerOriginConcurrency,
    PerOriginRequests,
    PerOriginUploadBytes,
    PerOriginDownloadBytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RateLimitExceeded {
    pub kind: RateLimitKind,
    pub retry_after_ms: Option<u64>,
}

/// Per-provider upload ceiling overriding the default origin bucket so each configured model
/// provider gets an independent 60-second upload counter and configured byte limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProviderRateLimitOverride {
    pub provider_id: aura_domain_common::ProviderId,
    pub upload_bytes_per_window: u64,
}

#[derive(Clone, Debug)]
pub struct RateLimitConfig {
    pub global_concurrent_connections: u32,
    pub per_origin_concurrent_connections: u32,
    pub per_origin_requests_per_window: u32,
    pub window: Duration,
    pub per_origin_upload_bytes_per_window: u64,
    pub per_origin_download_bytes_per_window: u64,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            global_concurrent_connections: 64,
            per_origin_concurrent_connections: 8,
            per_origin_requests_per_window: 120,
            window: Duration::from_secs(60),
            per_origin_upload_bytes_per_window: 64 * 1024 * 1024,
            per_origin_download_bytes_per_window: 256 * 1024 * 1024,
        }
    }
}

#[derive(Clone)]
pub struct RateLimiter {
    config: RateLimitConfig,
    state: Arc<Mutex<RateLimitState>>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum RateLimitKey {
    Origin(NormalizedOrigin),
    Provider(aura_domain_common::ProviderId),
}

#[derive(Default)]
struct RateLimitState {
    global_active: u32,
    buckets: BTreeMap<RateLimitKey, OriginRateState>,
}

struct OriginRateState {
    active: u32,
    window_started: Instant,
    requests: u32,
    upload_bytes: u64,
    download_bytes: u64,
}

const CONCURRENCY_RETRY_AFTER_MS: u64 = 1_000;
const WINDOW_RESET_GRACE_MS: u64 = 200;

impl RateLimiter {
    #[must_use]
    pub fn new(config: RateLimitConfig) -> Self {
        Self { config, state: Arc::new(Mutex::new(RateLimitState::default())) }
    }

    pub fn acquire(
        &self,
        origin: &NormalizedOrigin,
        upload_bytes: u64,
    ) -> Result<RateLimitPermit, NetworkControlError> {
        self.acquire_key(
            RateLimitKey::Origin(origin.clone()),
            upload_bytes,
            self.config.per_origin_upload_bytes_per_window,
        )
    }

    pub fn acquire_for_provider(
        &self,
        provider: ProviderRateLimitOverride,
        upload_bytes: u64,
    ) -> Result<RateLimitPermit, NetworkControlError> {
        self.acquire_key(
            RateLimitKey::Provider(provider.provider_id),
            upload_bytes,
            provider.upload_bytes_per_window,
        )
    }

    fn acquire_key(
        &self,
        key: RateLimitKey,
        upload_bytes: u64,
        upload_limit: u64,
    ) -> Result<RateLimitPermit, NetworkControlError> {
        if upload_bytes > upload_limit {
            return Err(NetworkControlError::UploadLimitExceeded);
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| NetworkControlError::Transport("rate limiter poisoned".to_owned()))?;
        if state.global_active >= self.config.global_concurrent_connections {
            return Err(NetworkControlError::RateLimited(RateLimitExceeded {
                kind: RateLimitKind::GlobalConcurrency,
                retry_after_ms: Some(CONCURRENCY_RETRY_AFTER_MS),
            }));
        }
        let now = Instant::now();
        let origin_state = state.buckets.entry(key.clone()).or_insert(OriginRateState {
            active: 0,
            window_started: now,
            requests: 0,
            upload_bytes: 0,
            download_bytes: 0,
        });
        if now.duration_since(origin_state.window_started) >= self.config.window {
            origin_state.window_started = now;
            origin_state.requests = 0;
            origin_state.upload_bytes = 0;
            origin_state.download_bytes = 0;
        }
        let remaining_ms = || {
            let left =
                self.config.window.saturating_sub(now.duration_since(origin_state.window_started));
            u64::try_from(left.as_millis())
                .unwrap_or(u64::MAX)
                .saturating_add(WINDOW_RESET_GRACE_MS)
        };
        if origin_state.active >= self.config.per_origin_concurrent_connections {
            return Err(NetworkControlError::RateLimited(RateLimitExceeded {
                kind: RateLimitKind::PerOriginConcurrency,
                retry_after_ms: Some(CONCURRENCY_RETRY_AFTER_MS),
            }));
        }
        if origin_state.requests >= self.config.per_origin_requests_per_window {
            return Err(NetworkControlError::RateLimited(RateLimitExceeded {
                kind: RateLimitKind::PerOriginRequests,
                retry_after_ms: Some(remaining_ms()),
            }));
        }
        if origin_state.upload_bytes.saturating_add(upload_bytes) > upload_limit {
            return Err(NetworkControlError::RateLimited(RateLimitExceeded {
                kind: RateLimitKind::PerOriginUploadBytes,
                retry_after_ms: Some(remaining_ms()),
            }));
        }
        origin_state.active += 1;
        origin_state.requests += 1;
        origin_state.upload_bytes = origin_state.upload_bytes.saturating_add(upload_bytes);
        state.global_active += 1;
        drop(state);
        Ok(RateLimitPermit { limiter: self.clone(), key, released: false })
    }

    fn charge_download(&self, key: &RateLimitKey, bytes: u64) -> Result<(), NetworkControlError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| NetworkControlError::Transport("rate limiter poisoned".to_owned()))?;
        let now = Instant::now();
        let origin_state = state.buckets.get_mut(key).ok_or(NetworkControlError::RateLimited(
            RateLimitExceeded { kind: RateLimitKind::PerOriginDownloadBytes, retry_after_ms: None },
        ))?;
        if origin_state.download_bytes.saturating_add(bytes)
            > self.config.per_origin_download_bytes_per_window
        {
            let left =
                self.config.window.saturating_sub(now.duration_since(origin_state.window_started));
            let retry_after_ms = u64::try_from(left.as_millis())
                .unwrap_or(u64::MAX)
                .saturating_add(WINDOW_RESET_GRACE_MS);
            return Err(NetworkControlError::RateLimited(RateLimitExceeded {
                kind: RateLimitKind::PerOriginDownloadBytes,
                retry_after_ms: Some(retry_after_ms),
            }));
        }
        origin_state.download_bytes = origin_state.download_bytes.saturating_add(bytes);
        Ok(())
    }

    fn release(&self, key: &RateLimitKey) {
        if let Ok(mut state) = self.state.lock() {
            state.global_active = state.global_active.saturating_sub(1);
            if let Some(origin_state) = state.buckets.get_mut(key) {
                origin_state.active = origin_state.active.saturating_sub(1);
            }
        }
    }
}

pub struct RateLimitPermit {
    limiter: RateLimiter,
    key: RateLimitKey,
    released: bool,
}

impl RateLimitPermit {
    pub fn charge_download(&self, bytes: u64) -> Result<(), NetworkControlError> {
        self.limiter.charge_download(&self.key, bytes)
    }
}

impl Drop for RateLimitPermit {
    fn drop(&mut self) {
        if !self.released {
            self.limiter.release(&self.key);
            self.released = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::ProviderId;

    #[test]
    fn provider_buckets_and_upload_limits_are_independent() {
        let limiter = RateLimiter::new(RateLimitConfig {
            window: Duration::from_secs(60),
            ..RateLimitConfig::default()
        });
        let provider_a = ProviderRateLimitOverride {
            provider_id: ProviderId::new(),
            upload_bytes_per_window: 16 * 1024 * 1024,
        };
        let provider_b = ProviderRateLimitOverride {
            provider_id: ProviderId::new(),
            upload_bytes_per_window: 128 * 1024 * 1024,
        };

        let _p1 = limiter.acquire_for_provider(provider_a, 10 * 1024 * 1024).expect("first a");
        let err = limiter
            .acquire_for_provider(provider_a, 8 * 1024 * 1024)
            .err()
            .expect("second a exceeds 16 MiB");
        match err {
            NetworkControlError::RateLimited(exceeded) => {
                assert_eq!(exceeded.kind, RateLimitKind::PerOriginUploadBytes);
                let wait = exceeded.retry_after_ms.expect("window remaining ms");
                assert!((50_000..=61_000).contains(&wait), "unexpected wait {wait}");
            }
            other => panic!("expected upload rate limit, got {other:?}"),
        }

        // Provider B has its own bucket and 128 MiB limit and is completely unaffected.
        let _pb = limiter.acquire_for_provider(provider_b, 32 * 1024 * 1024).expect("provider b");
    }

    #[test]
    fn single_request_exceeding_window_limit_fails_as_upload_limit_exceeded() {
        let limiter = RateLimiter::new(RateLimitConfig::default());
        let provider = ProviderRateLimitOverride {
            provider_id: ProviderId::new(),
            upload_bytes_per_window: 16 * 1024 * 1024,
        };
        let err = limiter
            .acquire_for_provider(provider, 17 * 1024 * 1024)
            .err()
            .expect("oversized single request");
        assert!(matches!(err, NetworkControlError::UploadLimitExceeded));
    }
}
