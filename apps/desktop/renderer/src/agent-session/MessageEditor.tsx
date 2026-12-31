import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { useExitBlocker } from '../installer/participants';
import type { BranchMade } from './branch';
import { availableText, originalText, messageParts } from './rewind-content';
import { editSubmission, type EditTarget } from './rewind-send';
import { ToolIcon } from '../tool-icon';
import { ContextMenu } from '../ui/ContextMenu';
import { TurnChanges } from './TurnChanges';
import './message-editor.css';

type Props = {
  target: EditTarget;
  cancel: () => void;
  open: (branch: BranchMade) => void;
};

export function MessageEditor({ target, cancel, open }: Props) {
  // The immutable message can be projected repeatedly as activity is read.
  // A new projection must never overwrite the text being edited.
  const [source] = useState(target);
  const [submit] = useState(editSubmission);
  const [initial] = useState(() => availableText(source.session, source.message));
  const [text, setText] = useState(initial);
  const [parts, setParts] = useState(() => messageParts(source.message));
  const [loadingFailed, failRead] = useState(false);
  const [read, retry] = useState(0);
  const [busy, setBusy] = useState(false);
  const [trigger, setTrigger] = useState<HTMLButtonElement>();
  const dismiss = useCallback(() => setTrigger(undefined), []);
  const [reviewing, setReviewing] = useState(false);
  const [rolledBack, setRolledBack] = useState(false);
  const sendButton = useRef<HTMLButtonElement>(null);
  const [problem, setProblem] = useState<{
    error: string;
    review?: boolean;
    branch?: BranchMade;
  }>();
  const input = useRef<HTMLTextAreaElement>(null);
  const live = useRef(false);
  const sending = useRef(false);
  const unavailable = parts.some((part) => part.kind === 'unavailable');
  const loaded = text !== undefined;
  const disabled =
    busy ||
    !loaded ||
    !!problem?.review ||
    unavailable ||
    (!text?.trim() && !parts.some((p) => p.kind !== 'skill'));
  useExitBlocker((busy || loaded) && 'editor');

  useEffect(() => {
    let current = true;
    live.current = true;
    if (initial === undefined)
      void originalText(source.session, source.message).then(
        (value) => {
          if (current) setText(value);
        },
        () => {
          if (current) failRead(true);
        },
      );
    return () => {
      current = false;
      live.current = false;
    };
  }, [source, initial, read]);

  useLayoutEffect(() => {
    if (!loaded || !input.current) return undefined;
    const node = input.current;
    node.focus({ preventScroll: true });
    node.setSelectionRange(node.value.length, node.value.length);
    node.scrollTop = node.scrollHeight;
    const form = node.form;
    const viewport = node.closest('.conversation-scroll');
    if (!form || !viewport) return undefined;
    // The composer floats over the scroll area. Keep the editor actions
    // above its actual top, even after a paste or a resize of the dock.
    const dock = viewport.parentElement?.querySelector('.conversation-dock');
    const fit = () => {
      const bounds = viewport.getBoundingClientRect();
      const top = bounds.top + 10;
      const bottom =
        Math.min(bounds.bottom, dock?.getBoundingClientRect().top ?? bounds.bottom) - 12;
      const aside = form.offsetHeight - node.offsetHeight;
      const room = Math.floor(bottom - top - aside) + 'px';
      if (node.style.getPropertyValue('--edit-room') !== room)
        node.style.setProperty('--edit-room', room);
      if (document.activeElement !== node) return;
      const box = form.getBoundingClientRect();
      if (box.bottom > bottom + 1) viewport.scrollTop += box.bottom - bottom;
      else if (box.top < top - 1 && box.height <= bottom - top) viewport.scrollTop += box.top - top;
    };
    fit();
    if (typeof ResizeObserver === 'undefined') return undefined;
    let frame = 0;
    const observer = new ResizeObserver(() => {
      if (!frame)
        frame = requestAnimationFrame(() => {
          frame = 0;
          fit();
        });
    });
    observer.observe(form);
    observer.observe(viewport);
    if (dock) observer.observe(dock);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [loaded]);

  function choose() {
    if (disabled || sending.current || reviewing) return;
    if (problem?.branch || rolledBack) {
      void send();
      return;
    }
    const button = sendButton.current;
    if (button) setTrigger((current) => (current ? undefined : button));
  }

  async function send(restore?: () => Promise<boolean>) {
    if (disabled || sending.current || text === undefined) return;
    sending.current = true;
    setBusy(true);
    setProblem(undefined);
    const result = await submit(
      source,
      text,
      parts,
      restore &&
        (async () => {
          if (!live.current || !(await restore()) || !live.current) return false;
          setRolledBack(true);
          return true;
        }),
    );
    if (!live.current) return;
    if ('sent' in result) {
      open(result.sent);
      return;
    }
    sending.current = false;
    if (!('restoreStopped' in result)) {
      setReviewing(false);
      setProblem(result);
    }
    setBusy(false);
  }

  return (
    <>
      <form
        className="message-editor"
        aria-label="编辑已发送的消息"
        onSubmit={(e) => {
          e.preventDefault();
          choose();
        }}
        onKeyDown={(e) => {
          if (e.key === 'Escape' && !e.nativeEvent.isComposing && !busy) {
            e.preventDefault();
            e.stopPropagation();
            cancel();
          }
        }}
      >
        {loadingFailed ? (
          <p role="alert">
            无法读取完整消息。
            <button
              type="button"
              className="text-button"
              onClick={() => {
                failRead(false);
                retry((n) => n + 1);
              }}
            >
              重试
            </button>
          </p>
        ) : (
          <textarea
            ref={input}
            aria-label="编辑消息"
            rows={2}
            placeholder={loaded ? '输入消息…' : '正在读取原消息…'}
            readOnly={!loaded || busy}
            value={text ?? ''}
            onChange={(e) => setText(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key !== 'Enter' || e.shiftKey || e.nativeEvent.isComposing || e.keyCode === 229)
                return;
              e.preventDefault();
              if (!e.repeat) choose();
            }}
          />
        )}
        {parts.length > 0 ? (
          <div className="message-editor-parts">
            {parts.map((part, i) => (
              <button
                key={i}
                disabled={busy}
                data-unavailable={part.kind === 'unavailable' || undefined}
                type="button"
                aria-label={'移除 ' + part.label}
                title={'移除 ' + part.label}
                onClick={() => {
                  if (!problem?.review && !problem?.branch) setProblem(undefined);
                  setParts((old) => old.filter((p) => p !== part));
                }}
              >
                <span>{part.label}</span>
                <AppIcon name="close" size={12} />
              </button>
            ))}
          </div>
        ) : null}
        {unavailable ? (
          <p role="alert">外部文件和其他会话的引用不能直接带入新分支。请移除标记项后再发送。</p>
        ) : null}
        {problem ? (
          <p role="alert">
            {rolledBack ? '所选文件已回退。' : null}
            {problem.error}
            {problem.branch ? (
              <button type="button" className="text-button" onClick={() => open(problem.branch!)}>
                打开分支
              </button>
            ) : null}
          </p>
        ) : null}
        <div className="message-editor-foot">
          {busy ? <span role="status">正在发送…</span> : null}
          <button className="message-editor-cancel" disabled={busy} type="button" onClick={cancel}>
            取消
          </button>
          <button
            className="message-editor-send"
            ref={sendButton}
            type="submit"
            disabled={disabled}
            aria-haspopup={problem?.branch || rolledBack ? undefined : 'menu'}
            aria-expanded={!!trigger}
            title={problem?.branch || rolledBack ? '重试发送，不重复回退' : '选择发送方式'}
          >
            发送
          </button>
        </div>
      </form>
      {trigger ? (
        <ContextMenu
          label="选择发送方式"
          anchor={trigger}
          onClose={dismiss}
          entries={[
            {
              label: '回退并发送',
              icon: <ToolIcon name="file-diff" />,
              run: () => setReviewing(true),
            },
            { label: '在新分支发送', icon: <ToolIcon name="git-branch" />, run: () => void send() },
          ]}
        />
      ) : null}
      {reviewing ? (
        <TurnChanges
          item={{ turn: { session_id: source.session, turn_task_id: source.turn } }}
          busy={busy}
          error={undefined}
          edit={{ eventId: source.message.event_id, send }}
          onClose={() => setReviewing(false)}
        />
      ) : null}
    </>
  );
}
