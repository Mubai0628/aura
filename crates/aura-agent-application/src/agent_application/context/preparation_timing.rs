use super::*;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

static PROBE: Mutex<Option<(SessionId, oneshot::Sender<Duration>)>> = Mutex::new(None);

impl AgentApplication {
    /// Captures one draft preparation before model dispatch.
    pub fn measure_next_preparation(&self, session: SessionId) -> oneshot::Receiver<Duration> {
        let (send, receive) = oneshot::channel();
        *PROBE.lock().expect("preparation probe") = Some((session, send));
        receive
    }
}

pub(super) fn start(session: SessionId) -> Option<(Instant, oneshot::Sender<Duration>)> {
    PROBE
        .lock()
        .ok()?
        .take_if(|(observed, _)| *observed == session)
        .map(|(_, send)| (Instant::now(), send))
}
