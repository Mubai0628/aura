//! Model requests leave through this gateway like every other Core request, and follow the way
//! out the user's system takes: the proxy switched on in Aura's settings, else the one the system
//! names, read again for every hop. Only an https request to a public address goes through it,
//! with the host name, so the proxy's own rules choose between its direct and proxied routes; a
//! proxy that cannot start the request leaves it to a direct attempt, as for tools.
use super::*;
use aura_tool_contract::ToolNetworkProxyV1;
use std::pin::Pin;

/// Where a model request's proxy comes from.
pub trait ModelProxySource: Send + Sync {
    fn model_proxy(&self) -> Option<ToolNetworkProxyV1>;
}

impl<F> ModelProxySource for F
where
    F: Fn() -> Option<ToolNetworkProxyV1> + Send + Sync,
{
    fn model_proxy(&self) -> Option<ToolNetworkProxyV1> {
        self()
    }
}

/// A model request without a total limit (a streamed answer) keeps a proxied connection at most
/// this long; its own idle limits end it sooner.
const UNLIMITED_MODEL_REQUEST: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_MODEL_PROXY_CONNECT_MS: u64 = 30_000;

type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(super) fn model_connect_budget(connect_timeout_ms: u64, timeout_ms: Option<u64>) -> Duration {
    let connect_ms = connect_timeout_ms.clamp(1, MAX_MODEL_PROXY_CONNECT_MS);
    let connect_ms = timeout_ms.map_or(connect_ms, |total| connect_ms.min(total.max(1)));
    Duration::from_millis(connect_ms)
}

impl CoreHttpClientGateway {
    #[must_use]
    pub fn with_model_proxy(mut self, source: Arc<dyn ModelProxySource>) -> Self {
        self.model_proxy = Some(source);
        self
    }

    /// One hop of a model request through the proxy the source names now, when it applies to
    /// `destination`; over the pinned `direct` client when the local proxy port itself is
    /// unreachable. None leaves the hop to the caller's own direct send.
    ///
    /// Model requests run deep inside a turn's futures, close to a thread's stack limit in debug
    /// builds, and each of those futures embeds the request's. So the caller holds nothing new
    /// across an await, and a plain function boxes the proxied hop: its future is built in this
    /// short frame, never in the caller's.
    pub(super) fn proxied_model_hop<'a>(
        &'a self,
        destination: &'a ResolvedNetworkDestination,
        request: &'a ProviderTransportImmutableRequest,
        method: &Method,
        headers: &HeaderMap,
        direct: &'a reqwest::Client,
        reused_client: bool,
    ) -> Option<Boxed<'a, Result<reqwest::Response, NetworkControlError>>> {
        let proxy = self.model_proxy.as_ref()?.model_proxy()?;
        super::user_proxy::select_proxy(true, Some(&proxy), destination)?;
        Some(Box::pin(self.model_hop(
            proxy,
            destination,
            request,
            method.clone(),
            headers.clone(),
            direct,
            reused_client,
        )))
    }

    #[allow(clippy::too_many_arguments)]
    async fn model_hop(
        &self,
        proxy: ToolNetworkProxyV1,
        destination: &ResolvedNetworkDestination,
        request: &ProviderTransportImmutableRequest,
        method: Method,
        headers: HeaderMap,
        direct: &reqwest::Client,
        reused_client: bool,
    ) -> Result<reqwest::Response, NetworkControlError> {
        let begun = tokio::time::Instant::now();
        let body_bytes = u64::try_from(request.body.len()).unwrap_or(u64::MAX);
        super::user_proxy::check_proxy(&proxy)?;
        let total = request.timeout_ms.map_or(UNLIMITED_MODEL_REQUEST, Duration::from_millis);
        let client = super::user_proxy::ProxyClient::new(proxy, &self.options)?;
        let hop = super::user_proxy::ProxiedHop {
            url: &request.requested_url,
            method: method.clone(),
            headers: headers.clone(),
            body: request.body.clone(),
            connect: model_connect_budget(request.connect_timeout_ms, request.timeout_ms),
            deadline: begun + total,
        };
        match proxied(&client, hop).await {
            Ok(response) => return Ok(response),
            // Only an unreachable local proxy port leaves the request to a direct attempt; once
            // the local proxy accepted TCP, tunnel/TLS failures surface cleanly for retry.
            Err(super::user_proxy::HopSendError {
                error: NetworkControlError::UserProxyFailure(_),
                request_not_started: true,
                fallback_to_direct: true,
            }) => {}
            Err(failure) => {
                let elapsed_ms = u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX);
                self.observe_proxy_failure(
                    destination,
                    elapsed_ms,
                    body_bytes,
                    &failure.error,
                    request.fresh_connection,
                );
                return Err(failure.error);
            }
        }
        let direct_started = tokio::time::Instant::now();
        let send = direct
            .request(method, &request.requested_url)
            .headers(headers)
            .body(request.body.clone())
            .send();
        let sent = match request.timeout_ms {
            // The direct attempt keeps within what is left of the request's limit.
            Some(ms) => {
                let left = Duration::from_millis(ms).saturating_sub(begun.elapsed());
                if left.is_zero() {
                    return Err(NetworkControlError::Timeout);
                }
                tokio::time::timeout(left, send).await.map_err(|_| NetworkControlError::Timeout)?
            }
            None => send.await,
        };
        sent.map_err(|error| {
            let elapsed_ms =
                u64::try_from(direct_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.observe_reqwest_failure(
                destination,
                elapsed_ms,
                body_bytes,
                &error,
                reused_client,
                request.fresh_connection,
            );
            map_reqwest_error(error)
        })
    }
}

/// The proxy handshake and exchange, boxed by a plain function for the same reason.
fn proxied<'a>(
    client: &'a super::user_proxy::ProxyClient,
    hop: super::user_proxy::ProxiedHop<'a>,
) -> Boxed<'a, Result<reqwest::Response, super::user_proxy::HopSendError>> {
    Box::pin(client.send_hop(hop))
}

#[cfg(test)]
mod tests {
    use super::model_connect_budget;
    use std::time::Duration;

    #[test]
    fn model_connect_budget_honors_endpoint_timeout_up_to_thirty_seconds() {
        assert_eq!(model_connect_budget(0, None), Duration::from_millis(1));
        assert_eq!(model_connect_budget(15_000, None), Duration::from_secs(15));
        assert_eq!(model_connect_budget(45_000, None), Duration::from_secs(30));
        assert_eq!(model_connect_budget(30_000, Some(8_000)), Duration::from_secs(8));
    }
}
