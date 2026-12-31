//! Bounded destination-pinned `reqwest::Client` pool for model transport requests.
//!
//! Reusing a pinned client lets consecutive model steps keep warm HTTP/2 connections and TLS
//! sessions instead of repeating a full handshake every step. Retries bypass reuse and evict the
//! cached client so a half-dead connection or stale TLS session is never reused.
use super::NetworkControlError;
use aura_security_contract::ResolvedNetworkDestination;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const MAX_POOLED_CLIENTS: usize = 16;
const MAX_CLIENT_AGE: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct ModelClientPoolKey {
    scheme: String,
    host: String,
    port: u16,
    addresses: Vec<String>,
    connect_timeout_ms: u64,
    timeout_ms: Option<u64>,
}

impl ModelClientPoolKey {
    pub(super) fn from_request(
        destination: &ResolvedNetworkDestination,
        connect_timeout_ms: u64,
        timeout_ms: Option<u64>,
    ) -> Self {
        let mut addresses = destination.addresses.clone();
        addresses.sort();
        addresses.dedup();
        Self {
            scheme: destination.scheme.clone(),
            host: destination.host.clone(),
            port: destination.port,
            addresses,
            connect_timeout_ms,
            timeout_ms,
        }
    }
}

struct PoolEntry {
    client: reqwest::Client,
    created_at: Instant,
    last_used: Instant,
}

#[derive(Default)]
pub(super) struct ModelClientPool {
    entries: BTreeMap<ModelClientPoolKey, PoolEntry>,
}

impl ModelClientPool {
    pub(super) fn get_or_insert<F>(
        &mut self,
        key: ModelClientPoolKey,
        fresh: bool,
        build: F,
    ) -> Result<(reqwest::Client, bool), NetworkControlError>
    where
        F: FnOnce() -> Result<reqwest::Client, NetworkControlError>,
    {
        let now = Instant::now();
        if fresh {
            self.entries.remove(&key);
        } else if let Some(entry) = self.entries.get_mut(&key) {
            if now.duration_since(entry.created_at) < MAX_CLIENT_AGE {
                entry.last_used = now;
                return Ok((entry.client.clone(), true));
            }
            self.entries.remove(&key);
        }

        let client = build()?;
        if self.entries.len() >= MAX_POOLED_CLIENTS
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(entry_key, _)| entry_key.clone())
        {
            self.entries.remove(&oldest_key);
        }
        self.entries
            .insert(key, PoolEntry { client: client.clone(), created_at: now, last_used: now });
        Ok((client, false))
    }

    pub(super) fn evict(&mut self, key: &ModelClientPoolKey) {
        self.entries.remove(key);
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_security_contract::NetworkDestinationClass;

    fn key(host: &str, addr: &str) -> ModelClientPoolKey {
        let destination = ResolvedNetworkDestination {
            scheme: "https".into(),
            host: host.into(),
            port: 443,
            addresses: vec![addr.into()],
            classes: vec![NetworkDestinationClass::Public],
        };
        ModelClientPoolKey::from_request(&destination, 15_000, None)
    }

    fn client() -> Result<reqwest::Client, NetworkControlError> {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .map_err(|_| NetworkControlError::Transport("build failed".into()))
    }

    #[test]
    fn reuses_matching_key_and_rebuilds_when_fresh_or_address_changes() {
        let mut pool = ModelClientPool::default();
        let (_, reused) =
            pool.get_or_insert(key("api.test", "1.1.1.1"), false, client).expect("first");
        assert!(!reused);
        let (_, reused) =
            pool.get_or_insert(key("api.test", "1.1.1.1"), false, client).expect("second");
        assert!(reused);
        let (_, reused) =
            pool.get_or_insert(key("api.test", "1.0.0.1"), false, client).expect("addr");
        assert!(!reused);
        let (_, reused) =
            pool.get_or_insert(key("api.test", "1.1.1.1"), true, client).expect("fresh");
        assert!(!reused);
        assert_eq!(pool.len(), 2);
        pool.evict(&key("api.test", "1.1.1.1"));
        assert_eq!(pool.len(), 1);
    }

    #[test]
    fn evicts_least_recently_used_when_capacity_is_reached() {
        let mut pool = ModelClientPool::default();
        for index in 0..MAX_POOLED_CLIENTS {
            let k = key(&format!("h{index}.test"), "1.1.1.1");
            pool.get_or_insert(k, false, client).expect("insert");
        }
        assert_eq!(pool.len(), MAX_POOLED_CLIENTS);
        let overflow = key("overflow.test", "1.1.1.1");
        pool.get_or_insert(overflow, false, client).expect("overflow");
        assert_eq!(pool.len(), MAX_POOLED_CLIENTS);
        assert!(!pool.entries.contains_key(&key("h0.test", "1.1.1.1")));
    }
}
