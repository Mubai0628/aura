import type {
  AgentAttachmentDraft,
  AgentTurnView,
  ContextUsageSummaryView,
  MessageReferenceView,
  PermissionMode,
  PermissionModeTransition,
  PromptInspectorProjection,
  SessionModelSelectorProjection,
} from '@aura/contracts/generated';
import type { CommandEntry } from '@aura/contracts/generated';
import { useContext, useRef, useState } from 'react';

import { AppIcon } from './app-icons';
import { useDictation } from './speech/useDictation';
import { SubmissionRecovery } from './agent-session/SubmissionRecovery';
import { claimDraftCommand, invalidateDraftCommand } from './agent-session/composer-drafts';
import { ContinueButton } from './agent-session/TurnContinuation';
import { continuable } from './agent-session/turn-continuation';
import { ComposerModeChip } from './ComposerModeChip';
import {
  AllowSubagentsToggle,
  SessionAgentPolicyControl,
} from './agent-team/SessionAgentPolicyControl';
import { useCompactRow } from './ui/useCompactRow';
import { ModelQuickSelector, PermissionQuickSelector } from './ComposerQuickMenus';
import { ContextUsageRing } from './ContextUsageRing';
import { ModelPicker, type ModelPickerState } from './ModelPicker';
import { SessionReasoningPicker } from './ReasoningPicker';
import { SessionSpeedPicker } from './SpeedPicker';
import type { InspectionSource } from './agent-session/useLatestInspection';
import type { SubmissionPreparation } from './agent-session/useComposerSubmission';
import { useDismissablePopover } from './useDismissablePopover';
import { useComposerSubmission } from './agent-session/useComposerSubmission';
import { CommandMenu } from './composer-commands/CommandMenu';
import { SkillChips, SkillPicker } from './composer-skills/SkillChoice';
import { useSkillChoice } from './composer-skills/useSkillChoice';
import { useCommandCatalog } from './composer-commands/useCommandCatalog';
import { useSlashCommands } from './composer-commands/useSlashCommands';
import { ReferenceMenu } from './composer-references/ReferenceMenu';
import { ReferenceChips } from './composer-references/ReferenceChips';
import { ProgramBlocks } from './composer-references/ProgramBlocks';
import { useProgramBlocks } from './composer-references/program-tokens';
import { useReferenceMenu, type ConversationOption } from './composer-references/useReferenceMenu';
import { connectionCause, failedAction } from './agent-session/failure-text';
import { ComposerAttachments } from './composer-attachments/ComposerAttachments';
import type { FileActionScope } from './files/file-menu';
import {
  attachmentDrafts,
  sendingAttachmentPreviews,
} from './composer-attachments/attachment-files';
import { ConversationAttachmentState } from './composer-attachments/ConversationAttachments';
import { ConversationAttachmentContext } from './composer-attachments/conversation-attachment-context';
import { QuoteBlocks } from './agent-session/quote-reply/QuoteBlocks';
import { useQuotes } from './agent-session/quote-reply/quote-store';

import { useComposerHeight } from './useComposerHeight';
import { measureComposerBox, measureComposerOrigin } from './agent-session/message-flight';
import { matchesShortcut } from './shortcuts/shortcut-keys';
import { useShortcuts } from './shortcuts/shortcut-store';
import { useWindowShortcuts } from './shortcuts/useShortcut';

interface ResizableComposerProps {
  sessionId: string;
  draftModelPicker?: ModelPickerState;
  draftAgentPolicy?: { allowed: boolean; onChange: (allowed: boolean) => void };
  preparation?: SubmissionPreparation;
  activeTurn?: string | undefined;
  latestTurnId?: string | undefined;
  lastTurn?: AgentTurnView | undefined;
  queuePending: boolean;
  onChanged: () => void;
  onStop: () => Promise<void>;
  /** A 停止 was asked for and Core has not answered yet. */
  stopping?: boolean;
  demoMode: boolean;
  modelSelector: SessionModelSelectorProjection | undefined;
  modelSelectorError?: string | undefined;
  onOpenModelSettings: () => void;
  onOpenPromptInspector: () => void;
  onOpenSecuritySettings: () => void;
  onSelectModel: (modelProfileId: string) => Promise<void>;
  onSetPermissionMode: (mode: PermissionMode) => Promise<void>;
  permissionMode: PermissionMode | undefined;
  permissionTransition?: PermissionModeTransition | undefined;
  contextUsageSource?: InspectionSource | undefined;
  promptInspector: PromptInspectorProjection | undefined;
  contextUsage?: ContextUsageSummaryView | undefined;
  compactionRunning?: boolean;
  /** Commands: the workspace for its prompt commands, the run `/compact` applies to. */
  workspaceId?: string | undefined;
  activeRunId?: string | undefined;
  onOpenSettings?: ((section: 'tools' | 'memory' | 'general') => void) | undefined;
  onOpenPanel?: ((panel: 'files' | 'review' | 'terminal' | 'process') => void) | undefined;
  /** The conversation's workspace files, for the menu of a file added to the message. */
  fileScope?: FileActionScope | undefined;
  /** The workspace's other conversations, which a message may refer to with "@". */
  conversations?: readonly ConversationOption[] | undefined;
}

const PANELS = {
  files: 'files',
  diff: 'review',
  terminal: 'terminal',
  process: 'process',
} as const;

export function ResizableComposer(props: ResizableComposerProps) {
  const shared = useContext(ConversationAttachmentContext);
  return shared ? (
    <Composer {...props} />
  ) : (
    <ConversationAttachmentState draftKey={props.sessionId}>
      <Composer {...props} />
    </ConversationAttachmentState>
  );
}

function Composer({
  sessionId,
  lastTurn,
  draftModelPicker,
  draftAgentPolicy,
  preparation,
  activeTurn,
  latestTurnId,
  queuePending,
  onChanged,
  onStop,
  stopping = false,
  demoMode,
  modelSelector,
  modelSelectorError,
  onOpenModelSettings,
  onOpenPromptInspector,
  onOpenSecuritySettings,
  onSelectModel,
  onSetPermissionMode,
  permissionMode,
  permissionTransition,
  contextUsageSource,
  promptInspector,
  contextUsage: contextUsageProp,
  compactionRunning = false,
  workspaceId,
  activeRunId,
  onOpenSettings,
  onOpenPanel,
  fileScope,
  conversations,
}: ResizableComposerProps) {
  // Too narrow for the permission and model words, those buttons show their icons.
  const controls = useCompactRow<HTMLDivElement>();
  const attachmentMenuRef = useRef<HTMLDivElement>(null);
  const [attachmentMenuOpen, setAttachmentMenuOpen] = useDismissablePopover(attachmentMenuRef);
  const submission = useComposerSubmission(
    sessionId,
    activeTurn,
    draftModelPicker?.selectedId ?? modelSelector?.selected_model_profile_id ?? undefined,
    queuePending,
    onChanged,
    preparation,
    // A new conversation's default model is still on its way while its list is read.
    draftModelPicker !== undefined && draftModelPicker.loading && !draftModelPicker.selectedId,
    latestTurnId,
  );
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const voice = useDictation(
    textareaRef,
    submission.draft,
    submission.setDraft,
    submission.busy,
    onOpenSettings ? () => onOpenSettings('general') : undefined,
  );
  const { draft, setDraft } = voice;
  const editor = useComposerHeight({ textareaRef, draft, sessionId });
  const shortcuts = useShortcuts();
  useWindowShortcuts({
    openModelPicker: () => setModelOpenSignal((n) => n + 1),
    toggleVoice: () => voice.toggle(),
  });
  // The thinking level of the model a new conversation is about to use.
  const draftChoice = draftModelPicker?.choices.find(
    (choice) => choice.id === draftModelPicker.selectedId,
  );
  const [modelOpenSignal, setModelOpenSignal] = useState(0);
  const [permissionOpenSignal, setPermissionOpenSignal] = useState(0);
  const [commandNotice, setCommandNotice] = useState<{ alert: boolean; text: string }>();
  const [registering, setRegistering] = useState(false);
  const [optimisticallyCleared, setOptimisticallyCleared] = useState(false);
  const composerRef = useRef<HTMLElement>(null);
  const catalog = useCommandCatalog(workspaceId);
  const skills = useSkillChoice(workspaceId, sessionId);
  // Pictures and files from the + menu, a paste or a drop.
  const attached = useContext(ConversationAttachmentContext)!;
  const filePicker = useRef<HTMLInputElement>(null);
  const runImmediate = (command: CommandEntry) => {
    setCommandNotice(undefined);
    switch (command.name) {
      case 'model':
        setModelOpenSignal((n) => n + 1);
        return;
      case 'permission':
        setPermissionOpenSignal((n) => n + 1);
        return;
      case 'stop':
        void onStop();
        return;
      case 'context':
        onOpenPromptInspector();
        return;
      case 'tools':
      case 'memory':
        onOpenSettings?.(command.name);
        return;
      case 'files':
      case 'diff':
      case 'terminal':
      case 'process':
        onOpenPanel?.(PANELS[command.name]);
        return;
      case 'help':
        slash.browse();
        return;
      // The task modes come from their commands, not the + menu.
      case 'plan':
      case 'goal':
        submission.setMode(command.name === 'plan' ? 'plan' : 'goal');
        return;
    }
  };
  const slash = useSlashCommands({
    textarea: textareaRef,
    draft,
    setDraft,
    commands: catalog.commands,
    context: {
      session: draftModelPicker === undefined,
      activeTurn: Boolean(activeTurn),
      queuePending,
      modelSelected: Boolean(
        draftModelPicker?.selectedId ?? modelSelector?.selected_model_profile_id,
      ),
    },
    onImmediate: runImmediate,
    onOpen: catalog.reload,
  });
  // A typed "@" lists the workspace's files and folders, the usable Skills, its other
  // conversations, this conversation's terminals and pages and the user's Chrome tabs; a path
  // picked is written as "@path" in the words, a Skill is chosen as with "+ → Skill", the rest
  // become chips.
  const references = useReferenceMenu({
    textarea: textareaRef,
    draft,
    setDraft,
    conversations,
    draftKey: sessionId,
    skills: { load: skills.usable, chosen: skills.chosen, add: skills.add },
    // A new conversation has its workspace before it has a session.
    scope: fileScope
      ? { workspace: fileScope.workspace, session: fileScope.session }
      : workspaceId
        ? { workspace: workspaceId }
        : undefined,
  });
  // A program picked from "@" shows as a block with its icon, and goes as one piece.
  const programBlocks = useProgramBlocks({ textarea: textareaRef, draft, setDraft });
  /** A command block runs its own action; it is never queued or appended as a message. */
  const finishBlock = () => {
    slash.setBlock(undefined);
    editor.sent();
  };
  const runBlock = async (block: CommandEntry, text: string) => {
    setCommandNotice(undefined);
    if (block.name === 'init') {
      if (await submission.sendInit(text)) finishBlock();
      return;
    }
    if (block.name === 'compact') {
      // With nothing running, /compact is a task of its own that compacts first.
      if (!activeRunId) {
        if (await submission.sendCompaction(text)) finishBlock();
        return;
      }
      const command = claimDraftCommand(sessionId);
      if (!command) return;
      setRegistering(true);
      let result;
      try {
        result = await window.aura.v1.requestAgentCompaction({
          session_id: sessionId,
          agent_run_id: activeRunId,
          focus: text.trim() || null,
        });
        if (!command.ownsDraft()) return;
      } catch (reason) {
        if (!command.ownsDraft()) return;
        const cause = connectionCause(reason) ?? '与 Aura Core 的连接出了问题';
        setCommandNotice({
          alert: true,
          text: `压缩是否登记没有确认（${cause}），任务照常继续；请稍后看任务有没有压缩，没有再输入 /compact。`,
        });
        return;
      } finally {
        command.release();
        setRegistering(false);
      }
      if (!result.ok) {
        setCommandNotice({
          alert: true,
          text: failedAction(
            result.error,
            '压缩没有登记',
            '任务照常继续，不会压缩；请稍后再输入 /compact。',
          ),
        });
        return;
      }
      setDraft('');
      finishBlock();
      setCommandNotice({ alert: false, text: '已登记压缩，任务到安全点时执行。' });
      return;
    }
  };
  // While a task runs, a message waits in the queue; the queue appends it at once. Terminals and
  // pages chosen with "@" are read now, as they are when it is sent.
  const restoringDraft = attached.importing || references.restoring || skills.restoring;
  const send = (appendImmediately = false) => {
    if (
      restoringDraft ||
      !voice.canSend ||
      submission.busy ||
      submission.needsReview ||
      registering
    )
      return;
    void (async () => {
      const text = voice.active ? await voice.beforeSend() : draft;
      if (text === undefined) return;
      if (slash.block) {
        await runBlock(slash.block, text);
        return;
      }
      const needsCapture = references.chosen.some((one) => Boolean(one.capture || one.resource));
      const captured: AgentAttachmentDraft[] | undefined = needsCapture
        ? await references.captured()
        : [];
      if (!captured) return;
      const previews = sendingAttachmentPreviews(attached.attachments, captured);
      const referencePreviews: MessageReferenceView[] = references.chosen.flatMap((one) =>
        one.session ? [{ kind: 'session' as const, label: one.title }] : [],
      );
      const skillPreviews = skills.chosen.map((skill) => ({ name: skill.name }));
      const hasAttachments = attached.attachments.length > 0;
      const hasCapturedAttachments = captured.length > 0;
      const hasQuotes = quotes.length > 0;
      const hasReferences = references.chosen.length > 0;
      const hasSkills = skills.chosen.length > 0;
      const hasModeChip = !activeTurn && !queuePending && submission.mode !== 'normal';
      const hasOptimisticChrome =
        hasAttachments || hasQuotes || hasReferences || hasSkills || hasModeChip;
      const origin = measureComposerOrigin(composerRef.current, textareaRef.current, {
        hasAttachments,
        hasCapturedAttachments,
        hasQuotes,
        hasText: Boolean(text.trim()),
        hasReferences,
      });
      const composerBox = measureComposerBox(textareaRef.current);
      try {
        const sent = await submission.send(
          skills.chosen.map((skill) => skill.id),
          [...attachmentDrafts(attached.attachments), ...captured],
          references.chosenReferences(),
          text,
          origin,
          composerBox,
          () => {
            editor.sent();
            if (hasOptimisticChrome) setOptimisticallyCleared(true);
          },
          appendImmediately,
          previews,
          referencePreviews,
          skillPreviews,
        );
        if (!sent) return;
        editor.sent();
        skills.clear();
        attached.clear();
        references.clearChosen();
      } finally {
        setOptimisticallyCleared(false);
      }
    })();
  };
  // Passages replied to with 回复; the send puts them before the words.
  const quotes = useQuotes(sessionId);
  const empty =
    !draft.trim() &&
    quotes.length === 0 &&
    !slash.block &&
    attached.attachments.length === 0 &&
    references.chosen.length === 0;
  const contextUsage = promptInspector?.context_usage ?? contextUsageProp;
  const interrupted =
    empty &&
    !voice.active &&
    !activeTurn &&
    !queuePending &&
    !restoringDraft &&
    !submission.needsReview &&
    !submission.busy &&
    !skills.chosen.length &&
    submission.mode === 'normal' &&
    lastTurn?.turn.session_id === sessionId &&
    !lastTurn.imported
      ? lastTurn
      : undefined;

  return (
    <section aria-label="消息编辑器" className="composer" ref={composerRef} style={editor.style}>
      <div
        aria-label="调整消息编辑器高度"
        aria-orientation="horizontal"
        {...editor.handle}
        className="composer-resize-handle"
        role="separator"
        tabIndex={0}
      />
      <label className="sr-only" htmlFor="aura-composer">
        输入消息
      </label>
      {slash.block ? (
        <div className="composer-command-block" role="group" aria-label="命令块">
          <span className="command-name">/{slash.block.name}</span>
          <span>{slash.block.title}</span>
          <button
            type="button"
            aria-label={`移除命令 /${slash.block.name}`}
            onClick={() => {
              invalidateDraftCommand(sessionId);
              slash.setBlock(undefined);
            }}
          >
            <AppIcon name="close" size={13} />
          </button>
        </div>
      ) : null}
      <SkillChips chosen={optimisticallyCleared ? [] : skills.chosen} onRemove={skills.remove} />
      <ReferenceChips
        chosen={optimisticallyCleared ? [] : references.chosen}
        error={references.captureError}
        onRemove={references.unchoose}
      />
      <ComposerAttachments
        attachments={optimisticallyCleared ? [] : attached.attachments}
        error={attached.error ?? references.draftError ?? skills.draftError}
        onRemove={attached.remove}
        scope={fileScope}
      />
      <QuoteBlocks quotes={optimisticallyCleared ? [] : quotes} sessionId={sessionId} />
      <div className="composer-editor">
        <ProgramBlocks
          textarea={textareaRef}
          value={draft}
          tokens={programBlocks.tokens}
          ranges={voice.ranges}
        />
        <textarea
          id="aura-composer"
          ref={textareaRef}
          readOnly={voice.settling}
          onCompositionStart={() => voice.composition(true)}
          onCompositionEnd={() => voice.composition(false)}
          onChange={(event) => {
            editor.onInput(event, draft);
            setDraft(event.target.value);
            slash.sync(event.target.value, event.target.selectionStart);
            references.sync(event.target.value, event.target.selectionStart);
          }}
          onSelect={(event) => {
            slash.sync(event.currentTarget.value, event.currentTarget.selectionStart);
            references.sync(event.currentTarget.value, event.currentTarget.selectionStart);
          }}
          disabled={submission.busy}
          onPaste={(event) => {
            if (!event.clipboardData.files.length) return;
            event.preventDefault();
            void attached.add([...event.clipboardData.files]);
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            const isAppendKey = matchesShortcut(event, shortcuts.appendSend);
            const isPlainEnter =
              event.key === 'Enter' &&
              !event.shiftKey &&
              !event.ctrlKey &&
              !event.altKey &&
              !event.metaKey;
            if ((isAppendKey || isPlainEnter) && event.repeat) {
              event.preventDefault();
              return;
            }
            if (isAppendKey) {
              event.preventDefault();
              slash.close();
              references.close();
              send(true);
              return;
            }
            if (references.keyDown(event) || slash.keyDown(event)) return;
            if (programBlocks.keyDown(event)) return;
            if (isPlainEnter) {
              event.preventDefault();
              send(false);
            }
          }}
          placeholder={slash.block?.argument_hint ?? '向 Aura 提问，输入 / 使用命令…'}
          value={draft}
        />
      </div>
      {skills.picker ? (
        <SkillPicker
          picker={skills.picker}
          chosen={skills.chosen}
          onChoose={skills.add}
          onClose={skills.close}
        />
      ) : null}
      {references.menu ? (
        <ReferenceMenu
          options={references.options}
          highlight={references.menu.highlight}
          searching={references.searching}
          available={references.available}
          error={references.error}
          resourceProblems={references.resourceProblems}
          chromeProblem={references.chromeProblem}
          onPick={references.pick}
          onHover={references.hover}
          onDismiss={references.close}
        />
      ) : null}
      {slash.menu ? (
        <CommandMenu
          options={slash.options}
          highlight={slash.menu.highlight}
          error={catalog.error}
          onPick={slash.pick}
          onHover={slash.hover}
          onDismiss={slash.close}
        />
      ) : null}
      {commandNotice ? (
        <p role={commandNotice.alert ? 'alert' : 'status'}>{commandNotice.text}</p>
      ) : null}
      {voice.bar}
      {submission.error ? <p role="alert">{submission.error}</p> : null}
      <SubmissionRecovery
        key={submission.recoverySession}
        sessionId={submission.recoverySession}
        needsReview={submission.needsReview}
        onChanged={onChanged}
        acknowledge={submission.acknowledge}
        restore={submission.restorePending}
        onAccepted={(text) => {
          if (submission.reconciled(text)) {
            editor.sent();
            skills.clear();
            attached.clear();
            references.clearChosen();
          }
        }}
      />
      <div className="composer-controls" ref={controls}>
        <div className="composer-controls-leading">
          <div className="attachment-menu-anchor" ref={attachmentMenuRef}>
            <button
              aria-expanded={attachmentMenuOpen}
              aria-label="添加"
              aria-haspopup="menu"
              className="icon-button composer-square-button"
              onClick={() => setAttachmentMenuOpen((open) => !open)}
              type="button"
            >
              <AppIcon name="plus" size={16} />
            </button>
            {attachmentMenuOpen ? (
              <div
                className="attachment-menu composer-popover mode-popover"
                role="menu"
                aria-label="添加"
              >
                <p>添加</p>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setAttachmentMenuOpen(false);
                    filePicker.current?.click();
                  }}
                >
                  <span>图片或文件</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setAttachmentMenuOpen(false);
                    slash.browse();
                    textareaRef.current?.focus();
                  }}
                >
                  <span>命令</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setAttachmentMenuOpen(false);
                    void skills.open();
                  }}
                >
                  <span>Skill</span>
                </button>
              </div>
            ) : null}
            <input
              aria-label="选择图片或文件"
              className="sr-only"
              multiple
              onChange={(event) => {
                const files = [...(event.target.files ?? [])];
                event.target.value = '';
                void attached.add(files);
              }}
              ref={filePicker}
              tabIndex={-1}
              type="file"
            />
          </div>

          {!optimisticallyCleared &&
          !activeTurn &&
          !queuePending &&
          submission.mode !== 'normal' ? (
            <ComposerModeChip
              budgetTokens={submission.budgetTokens}
              budgetTurns={submission.budgetTurns}
              mode={submission.mode}
              onBudgetTokens={submission.setBudgetTokens}
              onBudgetTurns={submission.setBudgetTurns}
              onLeave={() => submission.setMode('normal')}
            />
          ) : null}
          {draftAgentPolicy ? (
            <div className="session-agent-policy">
              <AllowSubagentsToggle
                checked={draftAgentPolicy.allowed}
                disabled={submission.busy}
                onChange={draftAgentPolicy.onChange}
              />
            </div>
          ) : (
            <SessionAgentPolicyControl sessionId={sessionId} demoMode={demoMode} />
          )}
          <PermissionQuickSelector
            openSignal={permissionOpenSignal}
            demoMode={demoMode}
            mode={permissionMode}
            transition={permissionTransition}
            onManageSettings={onOpenSecuritySettings}
            onSelect={onSetPermissionMode}
          />
        </div>

        <div className="composer-controls-trailing" data-recording={voice.active || undefined}>
          <div className="composer-context">
            <ContextUsageRing
              onOpenInspector={onOpenPromptInspector}
              running={promptInspector?.compaction.state === 'running' || compactionRunning}
              source={contextUsageSource}
              usage={contextUsage}
            />
          </div>

          {voice.controls ??
            (draftModelPicker ? (
              <>
                <ModelPicker
                  openSignal={modelOpenSignal}
                  state={draftModelPicker}
                  onSelect={onSelectModel}
                  onManageSettings={onOpenModelSettings}
                />
                {draftChoice ? (
                  <>
                    <SessionReasoningPicker
                      levels={draftChoice.reasoning?.levels ?? []}
                      modelProfileId={draftChoice.id}
                      sessionId={sessionId}
                    />
                    <SessionSpeedPicker
                      modelProfileId={draftChoice.id}
                      modes={draftChoice.speedModes ?? []}
                      sessionId={sessionId}
                    />
                  </>
                ) : null}
              </>
            ) : (
              <ModelQuickSelector
                openSignal={modelOpenSignal}
                onManageSettings={onOpenModelSettings}
                onSelect={onSelectModel}
                projection={modelSelector}
                error={modelSelectorError}
              />
            ))}

          {voice.button}
          {activeTurn && empty && !voice.active ? (
            <button
              aria-label={stopping ? '正在停止' : '停止当前任务'}
              className={stopping ? 'send-button is-stop is-stopping' : 'send-button is-stop'}
              disabled={stopping}
              title={stopping ? '正在停止' : '停止当前任务'}
              onClick={(event) => {
                // A second click in a send gesture may now hit Stop in the same spot.
                if (event.detail <= 1) void onStop();
              }}
              type="button"
            >
              <span
                aria-hidden="true"
                className={stopping ? 'send-stop-spinner' : 'send-stop-square'}
              />
            </button>
          ) : interrupted && continuable(interrupted, true, true) ? (
            <ContinueButton item={interrupted} onChanged={onChanged} composer />
          ) : (
            <button
              aria-label={
                registering
                  ? '正在登记压缩'
                  : activeTurn || queuePending
                    ? '加入下一轮队列'
                    : '发送消息'
              }
              aria-busy={registering || submission.busy}
              className="send-button"
              disabled={
                empty ||
                registering ||
                !voice.canSend ||
                restoringDraft ||
                submission.busy ||
                submission.needsReview
              }
              title={
                activeTurn
                  ? shortcuts.appendSend
                    ? `加入下一轮队列（${shortcuts.appendSend} 直接追加）`
                    : '加入下一轮队列'
                  : queuePending
                    ? '加入下一轮队列'
                    : '发送消息'
              }
              onClick={() => send()}
              type="button"
            >
              <AppIcon name="send" size={14} />
            </button>
          )}
        </div>
      </div>
    </section>
  );
}
