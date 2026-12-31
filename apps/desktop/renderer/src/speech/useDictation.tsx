import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import type { CaptureGrant } from '../../../shared/speech';
import { record } from './capture';
import { DictatedText, type SpeechRange } from './dictated-text';
import { transcriptionStream } from './slices';
import { Waveform, type Meter } from './Waveform';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { useExitBlocker } from '../installer/participants';
import './speech.css';

interface Take {
  controller: AbortController;
  grant?: CaptureGrant;
  stream?: ReturnType<typeof transcriptionStream>;
  stop?: () => Promise<Int16Array>;
  text: DictatedText;
  pending?: Promise<string | undefined>;
  sending?: boolean;
  composing?: boolean;
  queued: string[];
}
function release(take: Take | undefined) {
  if (!take) return;
  take.controller.abort();
  take.stream?.clear();
  if (take.grant)
    void Promise.resolve(window.aura.v1.speech.cancel(take.grant.id)).catch(() => undefined);
}
export function useDictation(
  ref: RefObject<HTMLTextAreaElement | null>,
  saved: string,
  change: (text: string) => void,
  disabled: boolean,
  settings: (() => void) | undefined,
) {
  const current = useRef<Take | undefined>(undefined);
  const cursor = useRef<[number, number] | undefined>(undefined);
  const meter = useRef<Meter | null>(null);
  const [stage, setStage] = useState<'idle' | 'opening' | 'recording' | 'settling'>('idle');
  const [live, setLive] = useState<{ value: string; ranges: SpeechRange[] }>();
  const draft = live?.value ?? saved;
  const [error, setError] = useState<string>();
  const [undo, setUndo] = useState<{ edited: string; original: string }>();
  const active = stage !== 'idle';
  useExitBlocker(active && 'recording');
  const recording = stage === 'recording';
  const settling = stage === 'settling';
  useEffect(
    () => () => {
      release(current.current);
      current.current = undefined;
    },
    [],
  );
  useLayoutEffect(() => {
    const position = cursor.current;
    const area = ref.current;
    if (!position || !area) return;
    cursor.current = undefined;
    area.setSelectionRange(...position);
    if (position[1] === area.value.length) area.scrollTop = area.scrollHeight;
  }, [draft, ref]);
  if (undo && undo.edited !== draft) setUndo(undefined);
  const end = (take: Take) => {
    if (current.current !== take) return;
    current.current = undefined;
    release(take);
    setLive(undefined);
    setStage('idle');
  };
  const cancel = () => {
    const take = current.current;
    if (!take) return;
    change(take.text.render('cancel'));
    end(take);
  };
  const fail = (take: Take, message: string) => {
    if (current.current !== take) return;
    change(take.text.value);
    setError(message);
    end(take);
  };
  const setDraft = (value: string) => {
    const take = current.current;
    if (!take) {
      change(value);
      return;
    }
    cursor.current = undefined;
    if (value !== take.text.value) take.stream?.commitPreview();
    take.text.edit(value);
    setLive({ value, ranges: take.text.spans });
    // Keep unconfirmed recognition out of durable drafts.
    change(take.text.render('cancel'));
  };
  const append = (take: Take, raw: string, provisional = false): boolean | void => {
    if (current.current !== take) return;
    if (take.composing) {
      if (provisional) return false;
      take.queued.push(raw);
      return;
    }
    if (!raw) {
      take.text.confirm();
      return;
    }
    const area = ref.current;
    const pos = cursor.current ?? [area?.selectionStart ?? 0, area?.selectionEnd ?? 0];
    const { from, to, end } = take.text.append(raw, take.grant?.clean ?? false, provisional);
    const shifted = (index: number) =>
      index < from ? index : index <= to ? end : index + (end - to);
    cursor.current = [shifted(pos[0]!), shifted(pos[1]!)];
    setLive({ value: take.text.value, ranges: take.text.spans });
  };
  const composition = (composing: boolean) => {
    const take = current.current;
    if (!take) return;
    take.composing = composing;
    if (!composing) {
      if (ref.current) setDraft(ref.current.value);
      for (const part of take.queued.splice(0)) append(take, part);
    }
  };
  const finish = (take: Take): Promise<string | undefined> => {
    if (take.pending) return take.pending;
    if (!take.stop || !take.stream || current.current !== take) return Promise.resolve(undefined);
    const { stop, stream } = take;
    if (take.composing) composition(false);
    setStage('settling');
    take.pending = (async () => {
      try {
        const tail = await stop();
        if (current.current !== take || !(await stream.finish(tail)) || current.current !== take)
          return;
        const edited = take.text.value;
        const original = take.text.render('original');
        change(edited);
        if (edited !== original) setUndo({ edited, original });
        end(take);
        if (!take.sending) ref.current?.focus({ preventScroll: true });
        return edited;
      } catch (e) {
        fail(
          take,
          e instanceof Error && /^(?:录音|未识别)/u.test(e.message)
            ? e.message
            : '录音处理失败，已保留现有文字。',
        );
        return undefined;
      }
    })();
    return take.pending;
  };
  const beforeSend = async () => {
    const take = current.current;
    if (!take || take.sending || !take.stop) return;
    take.sending = true;
    return finish(take);
  };
  const start = async () => {
    if (disabled || current.current) return;
    const take: Take = {
      controller: new AbortController(),
      text: new DictatedText(
        saved,
        ref.current?.selectionStart ?? saved.length,
        ref.current?.selectionEnd ?? saved.length,
      ),
      queued: [],
    };
    current.current = take;
    setError(undefined);
    setUndo(undefined);
    setStage('opening');
    try {
      const reply = await window.aura.v1.speech.prepare();
      if (!reply.ok) {
        fail(take, reply.message);
        return;
      }
      const grant = (take.grant = reply.value);
      if (current.current !== take) {
        release(take);
        return;
      }
      const transcribe = async (pcm: Int16Array, final: boolean | 'preview') => {
        const result = await window.aura.v1.speech.transcribe(grant.id, pcm, final);
        if (!result.ok) throw new Error(result.message);
        return result.value;
      };
      const stream = (take.stream = transcriptionStream(
        take.controller.signal,
        transcribe,
        (text, provisional) => append(take, text, provisional),
        (message) => fail(take, message),
        grant.provider === 'local' ? (pcm) => transcribe(pcm, 'preview') : undefined,
      ));
      take.stop = await record(
        take.controller.signal,
        () => void finish(take),
        (chunk) => {
          if (current.current === take) {
            const level = stream.push(chunk);
            meter.current?.push(level);
          }
        },
      );
      if (current.current === take) setStage('recording');
    } catch {
      fail(
        take,
        take.grant ? '未能使用麦克风，请检查系统权限和输入设备。' : '语音服务不可用，请检查设置。',
      );
    }
  };
  const label = recording
    ? '结束录音并转写'
    : settling
      ? '正在完成转写'
      : stage === 'opening'
        ? '正在准备麦克风'
        : '语音输入';
  const toggle = () => {
    if (disabled || (active && !recording)) return;
    if (recording && current.current) void finish(current.current);
    else void start();
  };
  const button = (
    <button
      className="icon-button composer-square-button speech-mic"
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={recording}
      disabled={disabled || (active && !recording)}
      onClick={toggle}
    >
      {active && !recording ? (
        <span className="speech-spinner" aria-hidden="true" />
      ) : (
        <svg
          width="16"
          height="16"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.4"
          aria-hidden="true"
        >
          {recording ? (
            <rect x="3" y="3" width="10" height="10" fill="currentColor" />
          ) : (
            <>
              <rect x="5.5" y="1" width="5" height="9" rx="2.5" />
              <path d="M3 7v.5a5 5 0 0 0 10 0V7M8 12.5V15M5 15h6" />
            </>
          )}
        </svg>
      )}
    </button>
  );
  const controls = active ? <Waveform meter={meter} cancel={cancel} settling={settling} /> : null;
  const bar =
    error || undo ? (
      <div className="speech-popover" role={error ? 'alert' : 'status'}>
        {error ? (
          <>
            <span>{error}</span>
            {settings ? (
              <button
                className="icon-button"
                aria-label="语音设置"
                title="语音设置"
                type="button"
                onClick={settings}
              >
                <AppIcon name="settings" />
              </button>
            ) : null}
          </>
        ) : undo ? (
          <>
            <span>已整理口语</span>
            <button
              type="button"
              className="icon-button"
              aria-label="恢复原文"
              title="恢复原文"
              onClick={() => {
                change(undo.original);
                setUndo(undefined);
              }}
            >
              <ToolIcon name="undo-2" size={16} />
            </button>
          </>
        ) : null}
        <button
          type="button"
          aria-label="关闭"
          title="关闭"
          className="icon-button"
          onClick={() => {
            setError(undefined);
            setUndo(undefined);
          }}
        >
          <AppIcon name="close" />
        </button>
      </div>
    ) : null;
  return {
    button,
    controls,
    bar,
    active,
    settling,
    canSend: stage !== 'opening',
    beforeSend,
    toggle,
    draft,
    setDraft,
    composition,
    ranges: live?.ranges,
  };
}
