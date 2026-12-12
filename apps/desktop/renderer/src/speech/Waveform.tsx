import { useLayoutEffect, useRef, type RefObject } from 'react';
import { AppIcon } from '../app-icons';
import { still } from '../motion/still';

export type Meter = { push: (level: number) => void };

// No React update per audio packet. One small canvas holds the last few
// seconds of microphone levels, sampled independently of transcription.
export function Waveform({
  meter: meterRef,
  cancel,
  settling,
}: {
  meter: RefObject<Meter | null>;
  cancel: () => void;
  settling: boolean;
}) {
  const surface = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const canvas = surface.current;
    const ctx = canvas?.getContext('2d');
    if (!canvas || !ctx) return;
    const levels = new Float32Array(112);
    let head = 0,
      width = 0,
      height = 0;
    const reduce = still();
    let ink = '',
      last = 0,
      pending = 0,
      frame = 0;
    const fit = () => {
      width = canvas.clientWidth;
      height = canvas.clientHeight;
      const scale = window.devicePixelRatio || 1;
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
      ctx.setTransform(scale, 0, 0, scale, 0, 0);
      ink = getComputedStyle(canvas).color;
    };
    fit();
    const size = new ResizeObserver(fit);
    size.observe(canvas);
    const draw = (time: number) => {
      frame = 0;
      ctx.clearRect(0, 0, width, height);
      ctx.fillStyle = ink;
      const fraction = reduce ? 0 : Math.min(1, (time - last) / 80);
      const count = Math.min(levels.length, Math.ceil(width / 4) + 1);
      for (let n = 0; n < count; n++) {
        const level = reduce ? levels[head]! : levels[(head - n + levels.length) % levels.length]!;
        const h = Math.max(2, Math.round(level * (height - 2)));
        const x = width - 2 - (n - 1 + fraction) * 4;
        ctx.globalAlpha = (0.3 + level * 0.7) * Math.min(1, Math.max(0, x / 22));
        ctx.fillRect(Math.round(x), Math.round((height - h) / 2), 2, h);
      }
      if (fraction < 1 && !reduce) frame = requestAnimationFrame(draw);
    };
    meterRef.current = {
      push(level) {
        pending = Math.max(level, pending);
        const now = performance.now();
        if (now - last < 75) return;
        last = now;
        head = (head + 1) % levels.length;
        levels[head] = pending;
        pending = 0;
        if (!frame) frame = requestAnimationFrame(draw);
      },
    };
    return () => {
      meterRef.current = null;
      size.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [meterRef]);
  return (
    <div className="dictation-wave" data-settling={settling || undefined}>
      <button
        type="button"
        className="icon-button composer-square-button"
        aria-label="取消录音"
        title="取消录音"
        onClick={cancel}
      >
        <AppIcon name="close" />
      </button>
      <canvas ref={surface} aria-hidden="true" />
      <span className="sr-only" role="status">
        {settling ? '正在完成转写' : '正在录音'}
      </span>
    </div>
  );
}
