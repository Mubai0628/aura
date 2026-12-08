import type { MemorySettingsSnapshot } from '@aura/contracts/generated';
import { useMemory } from './useMemory';
import { MEMORY_FAILURE } from './memory-words';
import { MemoryPage } from '../memory-canvas/MemoryPage';
import { usePageState } from '../memory-canvas/page-state';
import './memory-settings.css';

/** The memory section: one canvas that fills the page, with everything else floating over it. */
export function MemorySettings({ coreReady }: { coreReady: boolean }) {
  const [project, setProject] = usePageState('project');
  const state = useMemory(coreReady, project?.id);
  const save = async (settings: MemorySettingsSnapshot['settings']) => {
    const expected_revision = state.settings?.revision;
    if (expected_revision == null) return false;
    const result = await state.act(
      () => state.call('memory.settings.update', { expected_revision, settings }),
      undefined,
      MEMORY_FAILURE.saveSettings,
    );
    // One that was refused may have met a newer version; the next has to start from it.
    await state.reloadSettings();
    return result !== undefined;
  };
  return (
    <section className="memory-settings settings-page" aria-label="记忆设置">
      {coreReady ? (
        <MemoryPage
          memory={state}
          coreReady={coreReady}
          project={project}
          onProject={setProject}
          save={save}
        />
      ) : (
        <p className="settings-status-line" role="status">
          Core 尚未就绪，记忆管理暂不可用。
        </p>
      )}
    </section>
  );
}
