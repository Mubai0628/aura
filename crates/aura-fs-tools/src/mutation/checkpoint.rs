//! A synchronous scope installed by the admitted agent call, never by a renderer or script.
use super::*;
use std::{cell::RefCell, sync::Arc};

pub type CommitCheckpoint = Box<dyn FnOnce(&SecurePathResolver) -> Result<(), String>>;
pub type PrepareCheckpoint = Arc<
    dyn Fn(&SecurePathResolver, &[CheckpointTarget<'_>]) -> Result<CommitCheckpoint, String>
        + Send
        + Sync,
>;

/// Borrowed only during synchronous admission. The observer can estimate the
/// receipt size without storing an unpublished file or opening an extra path
/// for ordinary writes.
#[derive(Clone, Copy)]
pub enum CheckpointInput<'a> {
    Bytes(&'a [u8]),
    Source(&'a WorkspacePath),
    Recycle(&'a aura_domain_common::FileIdentity),
    Absent,
}

pub struct CheckpointTarget<'a> {
    pub input: CheckpointInput<'a>,
    pub path: WorkspacePath,
    pub before: Option<ContentHash>,
    pub after: Option<ContentHash>,
    pub directory: bool,
}

thread_local! { static SCOPE:RefCell<Option<PrepareCheckpoint>>=const{RefCell::new(None)}; }

pub fn with_checkpoint<T>(observer: PrepareCheckpoint, action: impl FnOnce() -> T) -> T {
    struct Restore(Option<PrepareCheckpoint>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPE.with(|scope| scope.replace(self.0.take()));
        }
    }
    let _restore = Restore(SCOPE.with(|scope| scope.replace(Some(observer))));
    action()
}

/// Recycle goes through the shell rather than a prepared changeset. Only
/// admitted workspace files get a copy, never a permanent or external delete.
pub fn begin_recycle_checkpoint(
    resolver: &SecurePathResolver,
    path: &WorkspacePath,
    identity: &aura_domain_common::FileIdentity,
) -> Result<Option<CommitCheckpoint>, FsToolError> {
    let Some(observer) = SCOPE.with(|scope| scope.borrow().clone()) else { return Ok(None) };
    let target = CheckpointTarget {
        path: path.clone(),
        before: None,
        after: None,
        input: CheckpointInput::Recycle(identity),
        directory: false,
    };
    observer(resolver, &[target]).map(Some).map_err(FsToolError::InvalidRequest)
}

pub(super) fn begin(
    resolver: &SecurePathResolver,
    operations: &[PreparedOperation],
) -> Result<Option<CommitCheckpoint>, FsToolError> {
    let Some(observer) = SCOPE.with(|scope| scope.borrow().clone()) else { return Ok(None) };
    let targets = operations
        .iter()
        .filter(|op| !matches!(op, PreparedOperation::CreateDirectory { .. }))
        .flat_map(|op| {
            op.audit_seeds().iter().map(move |seed| CheckpointTarget {
                input: match op {
                    PreparedOperation::Write { bytes, .. } => CheckpointInput::Bytes(bytes),
                    PreparedOperation::Copy { source, .. }
                    | PreparedOperation::Move { source, .. }
                        if seed.after_hash.is_some() =>
                    {
                        CheckpointInput::Source(source)
                    }
                    _ => CheckpointInput::Absent,
                },
                path: seed.path.clone(),
                before: seed.before_hash.clone(),
                after: seed.after_hash.clone(),
                directory: seed.before_hash.is_none() && seed.after_hash.is_none(),
            })
        })
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return Ok(None);
    }
    observer(resolver, &targets).map(Some).map_err(FsToolError::InvalidRequest)
}

pub(super) fn mutation_paths(operations: &[FsChangesetOperation]) -> Vec<WorkspacePath> {
    let mut paths = operations
        .iter()
        .flat_map(|operation| match operation {
            FsChangesetOperation::WriteFile { target, .. }
            | FsChangesetOperation::ApplyPatch { target, .. }
            | FsChangesetOperation::CreateDirectory { target }
            | FsChangesetOperation::Delete { target, .. } => vec![target.path.clone()],
            FsChangesetOperation::Copy { source, destination, .. }
            | FsChangesetOperation::Move { source, destination, .. } => {
                vec![source.path.clone(), destination.path.clone()]
            }
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    paths
}
