import { AppIcon } from '../app-icons';
import { useExitBlocker } from '../installer/participants';
import { ToolIcon } from '../tool-icon';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { useAgentProfile } from './useAgentProfile';
import './agent-profile.css';

export function AgentProfileDialog({
  sessionId,
  onClose,
}: {
  sessionId: string;
  onClose: () => void;
}) {
  return (
    <SmallDialog className="agent-profile-dialog" title="编辑会话简介" onClose={onClose}>
      <AgentProfileEditor sessionId={sessionId} visible />
    </SmallDialog>
  );
}

export function AgentProfileEditor({
  sessionId,
  visible,
}: {
  sessionId: string;
  visible: boolean;
}) {
  const state = useAgentProfile(sessionId, visible);
  const { profile, draft, problem, busy, dirty } = state;
  useExitBlocker((dirty || busy) && 'editor');
  const candidate = profile?.generation?.preview;
  const generating = profile?.generation?.state === 'running';
  const outdated = candidate !== undefined && candidate?.base_revision !== profile?.revision;
  if (!state.available) return <p role="status">会话简介暂不可用</p>;
  return (
    <section aria-label="会话 Agent 简介" className="agent-profile">
      <textarea
        aria-label="会话职责简介"
        rows={6}
        maxLength={1200}
        value={draft}
        disabled={!profile || busy}
        onChange={(event) => state.edit(event.target.value)}
      />
      <div className="agent-profile-actions">
        <button
          aria-busy={busy || undefined}
          className="button is-small is-primary"
          type="button"
          disabled={!profile || busy || !dirty}
          onClick={() => void state.save()}
        >
          保存简介
        </button>
        <Stone
          busy={generating}
          disabled={!profile || busy || dirty || !state.canPreview || generating}
          label="重新生成建议"
          side="below"
          onClick={() => void state.preview()}
        >
          <ToolIcon name="pencil" size={16} />
        </Stone>
        <Stone
          disabled={busy}
          label={dirty ? '放弃编辑并重新读取' : '重新读取'}
          side="below"
          onClick={state.refresh}
        >
          <AppIcon name="refresh" />
        </Stone>
        {!profile && !problem ? <span role="status">正在读取会话简介…</span> : null}
        {profile?.generation?.message ? (
          <span role="status">{profile.generation.message}</span>
        ) : generating ? (
          <span role="status">正在生成简介…</span>
        ) : null}
        {profile && (profile.input_tokens || profile.output_tokens || !profile.usage_complete) ? (
          <span className="agent-profile-usage" title="生成简介用掉的 Token">
            输入 {profile.input_tokens.toLocaleString()} · 输出{' '}
            {profile.output_tokens.toLocaleString()}
            {profile.usage_complete ? '' : ' · 待核对'}
          </span>
        ) : null}
      </div>
      {problem ? <p role="alert">{problem}</p> : null}
      {candidate ? (
        <div aria-label="生成的简介建议" className="agent-profile-suggestion" role="group">
          <p>{candidate.description}</p>
          {outdated ? (
            <span role="status">简介已经更新，这份建议基于旧版，请重新生成。</span>
          ) : (
            <button
              className="button is-small"
              type="button"
              disabled={busy}
              onClick={() => state.adopt(candidate)}
            >
              采用为编辑内容
            </button>
          )}
        </div>
      ) : null}
    </section>
  );
}
