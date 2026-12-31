//! Fold writes inside each turn before composing turns. A verified reversal
//! of the last turn need not hide earlier changes to the same file.
use super::*;

pub(super) struct FileHistory {
    prior: Option<Row>,
    turn: TurnTaskId,
    current: Row,
}

impl FileHistory {
    pub(super) fn new(turn: TurnTaskId, row: Row) -> Self {
        Self { prior: None, turn, current: row }
    }

    pub(super) fn push(&mut self, turn: TurnTaskId, next: Row) {
        if self.turn == turn {
            self.current.append(next);
            return;
        }
        let completed = std::mem::replace(&mut self.current, next);
        self.prior = Some(Self::compose(self.prior.take(), completed));
        self.turn = turn;
    }

    pub(super) fn finish(self) -> Row {
        Self::compose(self.prior, self.current)
    }

    fn compose(prior: Option<Row>, latest: Row) -> Row {
        let Some(mut earlier) = prior else { return latest };
        if !earlier.skip_undone_turn(&latest.change) {
            earlier.append(latest);
        }
        earlier
    }
}

impl Row {
    fn connected(&self, next: &Change) -> bool {
        self.change.after == next.before
            && self.change.git.as_ref().zip(next.git.as_ref()).is_some_and(|(a, b)| a.same_base(b))
    }

    fn append(&mut self, next: Row) {
        if self.change.rollback.as_ref().is_some_and(|r| r.verified && !r.reapplying()) {
            *self = next;
            return;
        }
        if self.change.rollback.as_ref().is_some_and(|r| !r.verified) {
            self.change.reason = Some("之前的文件操作回执不完整，请核对文件。".into());
        } else if !self.connected(&next.change) {
            self.change.reason = Some("两次写入之间存在其他修改，已保留现场。".into());
        }
        if let Some(reason) = next.change.reason {
            self.change.reason = Some(reason);
        }
        self.change.after = next.change.after;
        self.change.expected = next.change.expected;
        self.change.rollback = next.change.rollback;
        self.origin = next.origin;
    }

    /// Only a receipt for the exact inverse of this whole turn can cancel it
    /// out. Keep the prior receipt as the owner of a subsequent rollback.
    fn skip_undone_turn(&mut self, next: &Change) -> bool {
        let Some(marker) = next.rollback.as_ref().filter(|m| m.verified && !m.reapplying()) else {
            return false;
        };
        let (Some(step), Some(before), Some(after)) =
            (marker.transition.as_ref(), next.before.as_ref(), next.after.as_ref())
        else {
            return false;
        };
        if next.reason.is_some()
            || !self.connected(next)
            || marker.desired != before.hash()
            || step.source != after.hash()
            || step.source_id != after.id
            || step.result_id.is_some() != before.text.is_some()
        {
            return false;
        }
        // Publication may have created a new file object. This identity is
        // valid only for the exact preimage verified above. Comparison still
        // checks it against the live object, including on a later reopen.
        if self.change.rollback.is_none()
            && let Some(active) = self.change.after.as_mut()
        {
            active.id.clone_from(&step.result_id);
        }
        true
    }
}
