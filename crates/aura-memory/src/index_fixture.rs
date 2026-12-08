use crate::Vault;
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};

pub(crate) type ReconcilePauseSlot = Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>;

pub struct ReconcilePause {
    started: mpsc::Receiver<()>,
    _resume_on_drop: mpsc::Sender<()>,
}

impl ReconcilePause {
    pub fn wait_until_started(&self) {
        self.started.recv_timeout(Duration::from_secs(5)).expect("watcher began reconciliation");
    }
}

impl Vault {
    pub fn pause_next_reconcile_for_fixture(&self) -> ReconcilePause {
        let (started, wait) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let mut slot = self.reconcile_pause.lock().expect("fixture pause slot");
        assert!(slot.replace((started, paused)).is_none());
        ReconcilePause { started: wait, _resume_on_drop: resume }
    }

    pub(crate) fn pause_reconcile_for_fixture(&self) {
        let pause = self.reconcile_pause.lock().expect("fixture pause slot").take();
        if let Some((started, paused)) = pause {
            let _ = started.send(());
            let _ = paused.recv_timeout(Duration::from_secs(8));
        }
    }
}
