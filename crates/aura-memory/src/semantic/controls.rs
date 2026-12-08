use crate::{
    MemoryEmbeddingChoices, MemoryLocalEmbeddingStatus, MemoryOnlineEmbeddingChoice, MemoryService,
};
use aura_memory_embedding::{EmbeddingError, local::LocalModels};
use std::sync::Arc;

#[cfg(feature = "memory-test-profile")]
pub type OnlineRecording = dyn Fn(crate::MemoryTestEmbedRequest) -> Result<crate::MemoryTestEmbedResponse, EmbeddingError>
    + Send
    + Sync;

#[cfg(feature = "memory-test-profile")]
pub type AssociationRecording = dyn Fn(
        crate::MemoryTestAssociationRequest,
    ) -> Result<crate::MemoryTestAssociationRecording, EmbeddingError>
    + Send
    + Sync;

pub trait OnlineVectorControls: Send + Sync {
    fn endpoints(&self) -> crate::VectorEndpoints;
    fn models(
        &self,
        input: crate::VectorModelsRequest,
    ) -> Result<crate::VectorModels, EmbeddingError>;
    fn selection(&self) -> aura_config::VectorModelSettings;
    fn binding(
        &self,
        input: &aura_config::MemorySemanticModel,
    ) -> Result<Option<aura_domain_common::ContentHash>, EmbeddingError>;
    fn probe(
        &self,
        input: crate::VectorProbeRequest,
        command: aura_domain_common::CommandInvocationId,
        channel: aura_network_control::AuthenticatedConfigurationChannelIdentity,
    ) -> Result<crate::VectorProbeResult, EmbeddingError>;
}

pub struct EmbeddingControls {
    pub vector_model: Box<dyn OnlineVectorControls>,
    pub local: Arc<LocalModels>,
    pub online_choices: Box<dyn Fn() -> Vec<MemoryOnlineEmbeddingChoice> + Send + Sync>,
    #[cfg(feature = "memory-test-profile")]
    pub online_recording: Box<OnlineRecording>,
    #[cfg(feature = "memory-test-profile")]
    pub association_recording: Box<AssociationRecording>,
}

impl EmbeddingControls {
    pub fn choices(&self) -> MemoryEmbeddingChoices {
        MemoryEmbeddingChoices { online: (self.online_choices)(), local: self.local.choices() }
    }

    #[cfg(feature = "memory-test-profile")]
    pub fn record_online(
        &self,
        request: crate::MemoryTestEmbedRequest,
    ) -> Result<crate::MemoryTestEmbedResponse, EmbeddingError> {
        (self.online_recording)(request)
    }

    pub fn status(&self) -> MemoryLocalEmbeddingStatus {
        self.local.status()
    }
}

impl MemoryService {
    pub fn embedding_controls(&self) -> Result<Arc<EmbeddingControls>, EmbeddingError> {
        self.embedding_controls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(EmbeddingError::NotInstalled)
    }

    pub fn install_embedding_controls(&self, controls: EmbeddingControls) {
        *self.embedding_controls.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Arc::new(controls));
    }
}
