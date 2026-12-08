use super::*;
use std::path::PathBuf;

pub struct CanvasWorkspace {
    pub id: WorkspaceId,
    pub name: String,
    pub online_root: Option<PathBuf>,
    pub epoch: u64,
}

impl WorkspaceRuntime {
    pub fn canvas_workspaces(&self) -> Result<Vec<CanvasWorkspace>, WorkspaceError> {
        Ok(self
            .persistence
            .workspace_session_projection()?
            .workspaces
            .into_iter()
            .filter(|summary| summary.state != WorkspaceState::Archived)
            .map(|summary| {
                let id = summary.workspace_id;
                let online_root = (summary.state == WorkspaceState::Online)
                    .then(|| {
                        let resolver = self.resolver(id).ok()?;
                        resolver.verify_root_identity().ok()?;
                        Some(resolver.canonical_root().to_path_buf())
                    })
                    .flatten();
                CanvasWorkspace {
                    id,
                    name: summary.display_name,
                    online_root,
                    epoch: summary.authorization_epoch.value(),
                }
            })
            .collect())
    }
}
