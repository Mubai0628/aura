#[cfg(feature = "memory-test-profile")]
#[path = "memory_embedding_test_catalog.rs"]
mod test_catalog;

use aura_config::{MemorySemanticMode, MemorySemanticModel, SettingsFacade};
use aura_domain_common::RuntimeInstanceId;
use aura_memory::{
    MemoryService,
    semantic::{EmbeddingControls, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingError,
    local::{LocalModels, ReleaseWorker},
};
use aura_model_service::p05::{P05Services, memory_embedding::ConfiguredOnlineEmbedding};
use aura_network_control::{
    CoreHttpClientGateway, InMemoryNetworkGrantStore, NetworkControlOptions,
};
use std::sync::Arc;

pub(super) fn observe_workspaces(
    memory: &Arc<MemoryService>,
    workspace: &Arc<aura_workspace::WorkspaceRuntime>,
) {
    let runtime = Arc::downgrade(workspace);
    memory.install_project_lifecycle(move |id| {
        let resolver = runtime.upgrade()?.resolver(id).ok()?;
        resolver.verify_root_identity().ok()?;
        Some(resolver.canonical_root().to_path_buf())
    });
    let memory = Arc::downgrade(memory);
    workspace.set_online_observer(move |id, online| {
        if let Some(memory) = memory.upgrade() {
            memory.project_online_changed(id, online);
        }
    });
}

pub(super) fn observe_archive(
    memory: &MemoryService,
    settings: &Arc<SettingsFacade>,
    snapshot: impl Fn() -> Option<aura_workspace_domain::WorkspaceSessionProjection>
    + Send
    + Sync
    + 'static,
) {
    use aura_memory::canvas::SourceState;
    memory.configure_native_association(settings, move || {
        let state = snapshot()?;
        let archived = state
            .workspaces
            .into_iter()
            .filter(|workspace| workspace.state == aura_workspace_domain::WorkspaceState::Archived)
            .map(|workspace| workspace.workspace_id)
            .collect::<std::collections::BTreeSet<_>>();
        Some(
            state
                .sessions
                .into_iter()
                .map(|session| {
                    let state = if session.state == "archived"
                        || archived.contains(&session.workspace_id)
                    {
                        SourceState::Archived
                    } else {
                        SourceState::Active
                    };
                    (session.session_id.to_string(), state)
                })
                .collect(),
        )
    });
}

pub(super) fn configure(
    memory: &MemoryService,
    p05: &P05Services,
    settings: &Arc<SettingsFacade>,
    runtime: RuntimeInstanceId,
    release: Option<&aura_core_base::release::CoreReleaseContext>,
) -> Arc<ConfiguredOnlineEmbedding> {
    let online = ConfiguredOnlineEmbedding::new(p05.clone(), Arc::clone(settings), runtime);
    let local = memory.embedding_controls().map(|controls| controls.local.clone()).or_else(|_| {
        #[cfg(feature = "memory-test-profile")]
        let catalog = test_catalog::load()?;
        #[cfg(not(feature = "memory-test-profile"))]
        let catalog = aura_memory_embedding::local::LocalCatalog::release()?;
        let proxy = Arc::clone(settings);
        let releases = Arc::new(CoreHttpClientGateway::new(
            Arc::new(InMemoryNetworkGrantStore::default()),
            None,
            NetworkControlOptions::default(),
        ));
        let worker = release
            .and_then(|release| release.egress_proxy.executable.parent().map(|root| (release, root)))
            .ok_or(EmbeddingError::WorkerUnverified)
            .and_then(|(release, root)| ReleaseWorker::bind(
                &release.manifest_path,
                &release.release_descriptor.identity.component_manifest_hash,
                root,
            ));
        Ok(LocalModels::new(
            settings.paths().locations.data_root.join("memory-embedding"),
            catalog,
            releases,
            worker,
            move || proxy.model_proxy(),
            |host, hops, status| aura_core_base::append_core_log(
                "memory.embedding_release_download",
                serde_json::json!({ "final_host": host, "redirect_hops": hops, "status": status }),
            ),
        ))
    });
    // Persistence owns the credential scope resolver, which holds the journal and its Vaults.
    // The Vaults look up the online owner while the Agent application is alive.
    let selected_online = Arc::downgrade(&online);
    if let Ok(local) = &local {
        let choices = selected_online.clone();
        #[cfg(feature = "memory-test-profile")]
        let recording = selected_online.clone();
        #[cfg(feature = "memory-test-profile")]
        let association_recording = association_recording(settings, local, &selected_online);
        memory.install_embedding_controls(EmbeddingControls {
            vector_model: Box::new(VectorControls(selected_online.clone())),
            local: Arc::clone(local),
            #[cfg(feature = "memory-test-profile")]
            association_recording,
            online_choices: Box::new(move || {
                choices.upgrade().map_or_else(Vec::new, |owner| owner.choices())
            }),
            #[cfg(feature = "memory-test-profile")]
            online_recording: Box::new(move |input| {
                recording.upgrade().ok_or(EmbeddingError::Online)?.record_batch(input)
            }),
        });
    }
    let settings = Arc::clone(settings);
    memory.install_semantic_engine(SemanticEngine::configured(move || {
        let current = settings.memory_settings().settings;
        if let Some(selection @ MemorySemanticModel::Online { .. }) = &current.semantic_model {
            return selected_online
                .upgrade()
                .ok_or(EmbeddingError::Online)?
                .direct_selection(selection)
                .map(Some);
        }
        match current.semantic_mode {
            MemorySemanticMode::Off => Ok(None),
            MemorySemanticMode::Local => local.as_ref().map_err(|error| *error)?.source().map(Some),
            MemorySemanticMode::Online => {
                let choice =
                    current.semantic_online_model.ok_or(EmbeddingError::SelectionChanged)?;
                selected_online.upgrade().ok_or(EmbeddingError::Online)?.selection(choice).map(Some)
            }
        }
    }));
    online
}

impl super::AgentApplication {
    pub fn memory_source_archive_changed(&self) {
        self.execution.journal.memory().native_archive_changed();
    }
}

#[cfg(feature = "memory-test-profile")]
fn association_recording(
    settings: &Arc<SettingsFacade>,
    local: &Arc<LocalModels>,
    online: &std::sync::Weak<ConfiguredOnlineEmbedding>,
) -> Box<aura_memory::semantic::AssociationRecording> {
    let settings = Arc::clone(settings);
    let local = Arc::clone(local);
    let online = online.clone();
    Box::new(move |request| {
        let expected = request.expected_revision;
        let snapshot = settings.memory_settings();
        if snapshot.revision != Some(expected) {
            return Err(EmbeddingError::SelectionChanged);
        }
        let source = match snapshot.settings.semantic_mode {
            MemorySemanticMode::Local => local.source()?.0,
            MemorySemanticMode::Online => online
                .upgrade()
                .ok_or(EmbeddingError::Online)?
                .association_recording_source(expected)?,
            MemorySemanticMode::Off => return Err(EmbeddingError::SelectionChanged),
        };
        aura_memory::semantic::record_association(source.as_ref(), request, || {
            settings.memory_settings().revision == Some(expected)
        })
    })
}

struct VectorControls(std::sync::Weak<ConfiguredOnlineEmbedding>);

impl aura_memory::semantic::OnlineVectorControls for VectorControls {
    fn endpoints(&self) -> aura_memory::VectorEndpoints {
        self.0.upgrade().map_or_else(
            || aura_memory::VectorEndpoints {
                endpoints: vec![],
                issue: Some("向量模型配置暂时不可用。".into()),
            },
            |owner| owner.endpoints(),
        )
    }

    fn models(
        &self,
        input: aura_memory::VectorModelsRequest,
    ) -> Result<aura_memory::VectorModels, EmbeddingError> {
        self.0.upgrade().ok_or(EmbeddingError::Online)?.target_choices(input)
    }

    fn selection(&self) -> aura_config::VectorModelSettings {
        self.0.upgrade().map_or_else(
            || aura_config::VectorModelSettings {
                revision: None,
                semantic_model: MemorySemanticModel::Off,
                issue: Some("向量模型配置暂时不可用。".into()),
            },
            |owner| owner.vector_model_settings(),
        )
    }

    fn binding(
        &self,
        input: &MemorySemanticModel,
    ) -> Result<Option<aura_domain_common::ContentHash>, EmbeddingError> {
        self.0.upgrade().ok_or(EmbeddingError::Online)?.binding(input)
    }

    fn probe(
        &self,
        input: aura_memory::VectorProbeRequest,
        command: aura_domain_common::CommandInvocationId,
        channel: aura_network_control::AuthenticatedConfigurationChannelIdentity,
    ) -> Result<aura_memory::VectorProbeResult, EmbeddingError> {
        self.0.upgrade().ok_or(EmbeddingError::Online)?.probe(input, command, channel)
    }
}
