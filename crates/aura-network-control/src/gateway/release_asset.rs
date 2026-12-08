//! A verified release can fetch a fixed binary asset without forwarding data or credentials.
use super::*;
use aura_domain_common::{CorrelationId, NetworkRequestId, PrincipalId, UtcTimestamp};
use aura_permission_domain::{CoreRequestGrant, NetworkByteLimits, NetworkDestinationPolicy};
use aura_security_contract::{InvocationActor, InvocationIdentity};
use aura_tool_contract::ToolNetworkProxyV1;

const MAX_RELEASE_REDIRECTS: u8 = 5;

struct ReleaseAssetGrant {
    url: String,
    proxy: Option<ToolNetworkProxyV1>,
    loopback_fixture: bool,
    redirect_hosts: Vec<String>,
    headers: Vec<(String, String)>,
}

impl super::sealed::Sealed for ReleaseAssetGrant {}

impl GatewayGrantPurpose for ReleaseAssetGrant {
    fn validate_request(&self, request: &GatewayRequest) -> Result<(), NetworkControlError> {
        if request.plan.requested_url != self.url
            || request.plan.method != "GET"
            || !request.plan.credential_refs.is_empty()
            || !request.plan.request_data.is_empty()
            || !request.body.is_empty()
            || request.headers != self.headers
        {
            return Err(NetworkControlError::CoreGrantBindingMismatch);
        }
        Ok(())
    }

    fn authorization_url(&self, redirected: bool, url: &str) -> Option<String> {
        if !redirected {
            return None;
        }
        let mut location = Url::parse(url).ok()?;
        self.verify_redirect(&location).ok()?;
        // The grant is limited by HTTPS, CDN host, method and bytes. No client credential,
        // cookie, body or original request data is forwarded to the CDN.
        location.set_query(None);
        Some(location.into())
    }

    fn verify_redirect(&self, next: &Url) -> Result<(), NetworkControlError> {
        if next.scheme() == "https"
            && next.fragment().is_none()
            && next
                .host_str()
                .is_some_and(|host| self.redirect_hosts.iter().any(|entry| entry == host))
        {
            Ok(())
        } else {
            Err(NetworkControlError::RedirectBlocked)
        }
    }

    fn allows_ui_configuration_private_destination(&self) -> bool {
        self.loopback_fixture
    }

    fn frozen_user_proxy(&self) -> Option<&ToolNetworkProxyV1> {
        self.proxy.as_ref()
    }
    fn uses_user_proxy(&self) -> bool {
        true
    }
}

impl CoreHttpClientGateway {
    pub async fn stream_release_asset(
        &self,
        url: String,
        bytes: u64,
        proxy: Option<ToolNetworkProxyV1>,
        loopback_fixture: bool,
        redirect_hosts: &[String],
    ) -> Result<GatewayStreamResponse, NetworkControlError> {
        self.stream_release_asset_from(url, bytes, proxy, loopback_fixture, redirect_hosts, 0).await
    }

    pub async fn stream_release_asset_from(
        &self,
        url: String,
        bytes: u64,
        proxy: Option<ToolNetworkProxyV1>,
        loopback_fixture: bool,
        redirect_hosts: &[String],
        offset: u64,
    ) -> Result<GatewayStreamResponse, NetworkControlError> {
        if offset >= bytes {
            return Err(NetworkControlError::CoreGrantBindingMismatch);
        }
        // Hashes and range offsets describe the downloaded representation of the asset.
        let mut headers = vec![("Accept-Encoding".into(), "identity".into())];
        if offset != 0 {
            headers.push(("Range".into(), format!("bytes={offset}-")));
        }
        let target = Url::parse(&url).map_err(|_| NetworkControlError::CoreGrantBindingMismatch)?;
        let host = target.host_str().ok_or(NetworkControlError::CoreGrantBindingMismatch)?;
        let port =
            target.port_or_known_default().ok_or(NetworkControlError::CoreGrantBindingMismatch)?;
        if !target.username().is_empty()
            || target.password().is_some()
            || target.fragment().is_some()
            || (target.scheme() != "https"
                && !(loopback_fixture
                    && target.scheme() == "http"
                    && matches!(host, "127.0.0.1" | "[::1]")))
        {
            return Err(NetworkControlError::CoreGrantBindingMismatch);
        }
        let redirect_policy = if redirect_hosts.is_empty() {
            RedirectPolicy::Deny
        } else {
            RedirectPolicy::ReauthorizeEachHop { max_hops: MAX_RELEASE_REDIRECTS }
        };
        let request_id = NetworkRequestId::new();
        let byte_limits = NetworkByteLimits {
            max_upload_bytes: 1,
            max_download_bytes: bytes,
            max_decompressed_bytes: bytes,
        };
        let caller = NetworkCallerKind::UpdateService;
        let grant = CoreRequestGrant {
            logical_request_id: request_id,
            purpose: ReleaseAssetGrant {
                url: url.clone(),
                proxy,
                loopback_fixture,
                redirect_hosts: redirect_hosts.to_vec(),
                headers: headers.clone(),
            },
            caller,
            destination_policy: NetworkDestinationPolicy {
                protocol: NetworkProtocolClass::Http,
                host: host.to_owned(),
                port,
                allowed_destination_classes: vec![if loopback_fixture {
                    NetworkDestinationClass::Loopback
                } else {
                    NetworkDestinationClass::Public
                }],
            },
            methods: vec!["GET".into()],
            redirect_policy,
            data_classes: Vec::new(),
            byte_limits: byte_limits.clone(),
            expires_at: UtcTimestamp::from_value(
                UtcTimestamp::now().value() + time::Duration::seconds(600),
            ),
        };
        self.stream(
            grant,
            GatewayRequest {
                plan: NetworkRequestPlan {
                    request_id,
                    identity: InvocationIdentity {
                        principal_id: PrincipalId::new(),
                        actor: InvocationActor::SystemRuntime,
                        workspace_id: None,
                        session_id: None,
                        turn_task_id: None,
                        agent_run_id: None,
                        parent_agent_run_id: None,
                        correlation_id: CorrelationId::new(),
                        permission_snapshot_id: None,
                    },
                    caller,
                    method: "GET".into(),
                    requested_url: url,
                    destination: None,
                    request_data: Vec::new(),
                    data_classes: Vec::new(),
                    redirect_policy,
                    byte_limits,
                    timeout_ms: 600_000,
                    credential_refs: Vec::new(),
                    network_grant_ids: Vec::new(),
                },
                headers,
                body: Vec::new(),
            },
        )
        .await
    }
}
