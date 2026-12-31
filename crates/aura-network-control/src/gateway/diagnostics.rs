//! Sanitized failure telemetry emitted by the model transport gateway.
//!
//! Observations contain only static classifications, host/port, timings, byte counts and numeric OS
//! error codes — never request URLs, paths, headers, credentials, or raw system error strings.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderTransportRouteKind {
    Direct,
    TunFakeIp,
    UserProxy,
}

impl ProviderTransportRouteKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::TunFakeIp => "tun_fake_ip",
            Self::UserProxy => "user_proxy",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderTransportFailureObservation {
    pub host: String,
    pub port: u16,
    pub route: ProviderTransportRouteKind,
    pub elapsed_ms: u64,
    pub body_bytes: u64,
    pub reason: String,
    pub is_connect: bool,
    pub is_timeout: bool,
    pub is_body: bool,
    pub io_kind: Option<&'static str>,
    pub raw_os_error: Option<i32>,
    pub is_rustls: bool,
    pub reused_client: bool,
    pub fresh_connection: bool,
}

/// Receives sanitized transport failures observed on the provider gateway path.
pub trait ProviderTransportObserver: Send + Sync {
    fn on_failure(&self, observation: &ProviderTransportFailureObservation);
}

impl<F> ProviderTransportObserver for F
where
    F: Fn(&ProviderTransportFailureObservation) + Send + Sync,
{
    fn on_failure(&self, observation: &ProviderTransportFailureObservation) {
        self(observation);
    }
}

pub(super) fn route_kind(
    destination: &aura_security_contract::ResolvedNetworkDestination,
) -> ProviderTransportRouteKind {
    if destination
        .addresses
        .iter()
        .any(|address| address.starts_with("198.18.") || address.starts_with("198.19."))
    {
        ProviderTransportRouteKind::TunFakeIp
    } else {
        ProviderTransportRouteKind::Direct
    }
}

impl super::CoreHttpClientGateway {
    #[must_use]
    pub fn with_transport_observer(
        mut self,
        observer: std::sync::Arc<dyn ProviderTransportObserver>,
    ) -> Self {
        self.transport_observer = Some(observer);
        self
    }

    pub(super) fn observe_reqwest_failure(
        &self,
        destination: &aura_security_contract::ResolvedNetworkDestination,
        elapsed_ms: u64,
        body_bytes: u64,
        error: &reqwest::Error,
        reused_client: bool,
        fresh_connection: bool,
    ) {
        let Some(observer) = self.transport_observer.as_ref() else {
            return;
        };
        let detail = crate::connect_failure::inspect_request(error);
        observer.on_failure(&ProviderTransportFailureObservation {
            host: destination.host.clone(),
            port: destination.port,
            route: route_kind(destination),
            elapsed_ms,
            body_bytes,
            reason: detail.reason.to_owned(),
            is_connect: detail.is_connect,
            is_timeout: detail.is_timeout,
            is_body: detail.is_body,
            io_kind: detail.io_kind,
            raw_os_error: detail.raw_os_error,
            is_rustls: detail.is_rustls,
            reused_client,
            fresh_connection,
        });
    }

    pub(super) fn observe_proxy_failure(
        &self,
        destination: &aura_security_contract::ResolvedNetworkDestination,
        elapsed_ms: u64,
        body_bytes: u64,
        error: &super::NetworkControlError,
        fresh_connection: bool,
    ) {
        let Some(observer) = self.transport_observer.as_ref() else {
            return;
        };
        let (reason, is_timeout) = match error {
            super::NetworkControlError::Timeout => ("timeout".to_owned(), true),
            super::NetworkControlError::UserProxyFailure(failure) => {
                (failure.kind.code().to_owned(), false)
            }
            super::NetworkControlError::Transport(reason) => (reason.clone(), false),
            other => (other.to_string(), false),
        };
        observer.on_failure(&ProviderTransportFailureObservation {
            host: destination.host.clone(),
            port: destination.port,
            route: ProviderTransportRouteKind::UserProxy,
            elapsed_ms,
            body_bytes,
            reason,
            is_connect: true,
            is_timeout,
            is_body: false,
            io_kind: None,
            raw_os_error: None,
            is_rustls: false,
            reused_client: false,
            fresh_connection,
        });
    }
}
