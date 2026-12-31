use super::*;

impl Row {
    pub(super) fn compare(&mut self, resolver: &SecurePathResolver, git: Option<&GitReader>) {
        let row = &self.change;
        let view = &mut self.entry;
        if let Some(reason) = &row.reason {
            view.reason = Some(reason.clone());
            return;
        }
        let Some((before, after)) = row.before.as_ref().zip(row.after.as_ref()) else {
            view.reason = Some("缺少可信的写前或写后记录。".into());
            return;
        };
        if !git
            .and_then(|g| g.checkpoint(&row.path).ok())
            .zip(row.git.as_ref())
            .is_some_and(|(a, b)| a.same_base(b))
        {
            view.reason = Some("仓库、分支或暂存内容有变化。".into());
            return;
        }
        let Ok(current) = snapshots::read(resolver, &row.path) else {
            view.reason = Some("无法确认当前文件身份或内容。".into());
            return;
        };
        self.current = Some(current.clone());
        let marker = row.rollback.as_ref();
        let interrupted = marker.is_some_and(|m| !m.verified);
        if let Some(mark) = marker.filter(|m| !m.verified && m.desired == current.hash()) {
            // The requested content is present, but a lost receipt cannot grant a
            // new write to a potentially replaced object.
            if mark.reapplying() {
                view.kind = Kind::Interrupted;
                view.reason = Some("已发现重新应用后的内容，写入回执不完整。请核对文件。".into());
            } else {
                view.kind = Kind::Restored;
                view.reason = Some("已发现回退后的内容，写入回执不完整。请核对文件。".into());
            }
            return;
        }
        let forward = marker.is_some_and(|m| m.verified != m.reapplying());
        let Some(target) = direction(before, after, &current, marker, forward) else {
            view.reason = Some("文件有重叠修改、已替换或与写入记录不符。".into());
            return;
        };
        view.keeps_edits =
            if forward { current.text != before.text } else { current.text != after.text };
        view.kind = if interrupted {
            Kind::Interrupted
        } else if forward {
            Kind::Restored
        } else if before.text.is_none() {
            Kind::Created
        } else if after.text.is_none() {
            Kind::Deleted
        } else {
            Kind::Changed
        };
        if current.text == target.text {
            view.reason = Some(
                if forward {
                    "当前文件已包含这项改动。"
                } else {
                    "当前内容已经与原始内容相同。"
                }
                .into(),
            );
            return;
        }
        view.can_restore = !forward;
        view.can_reapply = forward;
        if target.text.is_none() && (interrupted || forward) {
            view.reason = Some(
                if forward {
                    "重新应用会删除当前文件。"
                } else {
                    "继续回退会移除这个新建文件。"
                }
                .into(),
            );
        }
        if current.text.as_ref().map_or(0, String::len)
            + target.text.as_ref().map_or(0, String::len)
            <= 128 * 1024
        {
            view.diff = diffy::create_patch(
                current.text.as_deref().unwrap_or(""),
                target.text.as_deref().unwrap_or(""),
            )
            .to_string();
        } else {
            view.diff = "内容较长，请在文件页核对。".into();
        }
        self.target = Some(target);
    }
}

/// Reverse just the recorded delta, in either direction. A replacement has a
/// new identity even when it happens to contain the same bytes.
fn direction(
    before: &Snapshot,
    after: &Snapshot,
    current: &Snapshot,
    mark: Option<&Rollback>,
    forward: bool,
) -> Option<Snapshot> {
    let Some(mark) = mark else { return reverse(before, after, current) };
    let (from, to) = if forward { (before, after) } else { (after, before) };
    let Some(step) = &mark.transition else {
        // Legacy markers have no post-publish identity. Permit only what the
        // old snapshot itself can still prove (including a verified absence).
        if forward && (current.hash() != mark.desired || current.id != before.id) {
            return None;
        }
        return reverse(to, from, current);
    };
    let id = if mark.verified { &step.result_id } else { &step.source_id };
    if current.id != *id || (!mark.verified && current.hash() != step.source) {
        return None;
    }
    if forward {
        let (rolled_back, applied) = if mark.verified {
            (&mark.desired, &step.source)
        } else {
            (&step.source, &mark.desired)
        };
        // A single rollback can have spanned successive turns on this path.
        if current.hash() == *rolled_back && after.hash() == *applied {
            return Some(after.clone());
        }
        if before.hash() != *rolled_back && after.hash() == *applied {
            return None;
        }
    }
    let baseline = Snapshot { id: id.clone(), text: from.text.clone() };
    reverse(to, &baseline, current)
}
