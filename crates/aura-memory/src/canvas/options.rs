use super::*;
use aura_config::{NativeAssociationSettings, SettingsFacade};
pub use aura_memory_association_core::weights::SourceState;
use std::sync::atomic::Ordering;

impl MemoryService {
    pub fn configure_native_association(
        &self,
        settings: &Arc<SettingsFacade>,
        source_state: impl Fn() -> Option<BTreeMap<String, SourceState>> + Send + Sync + 'static,
    ) {
        let _ = self.canvas.settings.set(Arc::downgrade(settings));
        let _ = self.canvas.archive_lookup.set(Box::new(source_state));
        self.native_archive_changed();
    }

    pub fn native_association_settings(&self) -> NativeAssociationSettings {
        self.canvas
            .settings
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map_or_else(NativeAssociationSettings::default, |settings| {
                settings.memory_settings().settings.native_association
            })
    }

    pub fn native_archive_changed(&self) {
        self.canvas.archive_dirty.store(true, Ordering::Release);
        if let Some(engine) = self.semantic.get() {
            engine.wake();
        }
    }

    pub(super) fn refresh_source_archive(&self) {
        if !self.canvas.archive_dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(archives) = self.canvas.archive_lookup.get().and_then(|f| f()) else {
            return;
        };
        let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        if state.archives != archives {
            state.archives = archives;
            state.revision += 1;
        }
    }
}
