import { MAX_SECONDS, SAMPLE_RATE } from '../../../shared/speech';
import worklet from './recorder-worklet.js?url&no-inline';

export async function record(
  signal: AbortSignal,
  finished: () => void,
  onAudio: (chunk: Int16Array) => void,
) {
  const input = await navigator.mediaDevices.getUserMedia({
    audio: { channelCount: 1, noiseSuppression: true },
    video: false,
  });
  let context: AudioContext | undefined;
  let node: AudioWorkletNode | undefined;
  let timer: number | undefined;
  let draining = false;
  let failed = false;
  let settle!: (samples: Int16Array) => void;
  const tail = new Promise<Int16Array>((resolve) => {
    settle = resolve;
  });
  const tracksOff = () => input.getTracks().forEach((t) => t.stop());
  const release = () => {
    window.clearTimeout(timer);
    signal.removeEventListener('abort', release);
    tracksOff();
    node?.port.close();
    node?.disconnect();
    if (context && context.state !== 'closed') void context.close().catch(() => undefined);
    settle(new Int16Array());
  };
  try {
    signal.throwIfAborted();
    signal.addEventListener('abort', release, { once: true });
    context = new AudioContext({ sampleRate: SAMPLE_RATE, latencyHint: 'interactive' });
    await context.audioWorklet.addModule(worklet);
    signal.throwIfAborted();
    node = new AudioWorkletNode(context, 'aura-dictation');
    node.port.onmessage = ({ data }: { data: Int16Array | { tail: Int16Array } }) => {
      if (signal.aborted) return;
      if (data instanceof Int16Array) onAudio(data);
      else settle(data.tail);
    };
    node.onprocessorerror = () => {
      failed = true;
      settle(new Int16Array());
      finished();
    };
    for (const track of input.getTracks())
      track.onended = () => {
        if (!draining) finished();
      };
    const source = context.createMediaStreamSource(input);
    // The processor never writes to the output. Keep the graph pulled without monitoring audio.
    source.connect(node).connect(context.destination);
    await context.resume();
    signal.throwIfAborted();
    timer = window.setTimeout(finished, MAX_SECONDS * 1000);
    return async () => {
      draining = true;
      window.clearTimeout(timer);
      source.disconnect();
      tracksOff();
      node!.port.postMessage('stop');
      timer = window.setTimeout(() => {
        failed = true;
        settle(new Int16Array());
      }, 1800);
      try {
        const final = await tail;
        signal.throwIfAborted();
        if (failed) throw new Error('Audio processor stopped');
        return final;
      } finally {
        release();
      }
    };
  } catch (e) {
    release();
    throw e;
  }
}
