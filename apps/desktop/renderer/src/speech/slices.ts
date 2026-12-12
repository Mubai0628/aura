import { MAX_SAMPLES, SAMPLE_RATE } from '../../../shared/speech';

// A single consumer drains the microphone in order. The provider gets each
// sample at most once. When a request is slow, later audio waits in one bounded
// buffer and is grouped into a longer phrase instead of queuing many uploads.
export function transcriptionStream(
  signal: AbortSignal,
  recognize: (pcm: Int16Array, final: boolean) => Promise<string>,
  accept: (text: string, provisional: boolean) => boolean | void,
  fail: (message: string) => void,
  preview?: (pcm: Int16Array) => Promise<string>,
) {
  const samples = new Int16Array(MAX_SAMPLES);
  let end = 0,
    start = 0,
    lastVoice = 0;
  let quietest = Infinity,
    seam = 0;
  let active: Promise<void> | undefined;
  let closed = false;
  let recognized = false;
  let failure: string | undefined;
  let previewEnd = 0;
  let previewTried = false;
  let voiced = 0;
  function advance(until: number) {
    samples.fill(0, start, until);
    start = until;
    previewEnd = 0;
    previewTried = false;
    voiced = 0;
    quietest = Infinity;
    seam = 0;
  }
  // Only a local worker may see a provisional prefix twice. The online path
  // never resubmits a range, even when another result arrives while typing.
  const segment = async (until: number, final: boolean, early = false): Promise<void> => {
    if (signal.aborted || failure || start >= until) return;
    const from = start;
    const block = samples.slice(from, until);
    try {
      const text = (await (early && preview ? preview(block) : recognize(block, final))).trim();
      if (signal.aborted) return;
      if (early) {
        if (text && !closed) {
          previewEnd = until;
          if (accept(text, true) === false) previewEnd = 0;
        }
        return;
      }
      if (from !== start) {
        // An edit fixed the prefix while the full sentence was running.
        // Decode just the words the user has not seen yet.
        if (lastVoice > start) await segment(until, final);
        else advance(until);
        return;
      }
      if (text) {
        recognized = true;
        accept(text, false);
      } else if (previewEnd) {
        // Keep the last visible hypothesis if the decoder returns no text.
        recognized = true;
        accept('', false);
      }
      advance(until);
    } catch (error) {
      if (signal.aborted) return;
      failure = error instanceof Error ? error.message : '语音识别失败，请重试。';
      fail(failure);
    } finally {
      block.fill(0);
    }
  };
  const pump = () => {
    if (
      closed ||
      active ||
      signal.aborted ||
      failure ||
      end - start < SAMPLE_RATE * 0.8 ||
      lastVoice <= start
    )
      return;
    const pause = end - lastVoice >= SAMPLE_RATE * (preview ? 0.56 : 0.4);
    const limit = preview ? 7.2 : 5.6;
    const early = !pause && end - start < SAMPLE_RATE * limit;
    if (early) {
      if (
        !preview ||
        previewTried ||
        end - start < SAMPLE_RATE * 1.8 ||
        end - start > SAMPLE_RATE * 3.2 ||
        voiced < SAMPLE_RATE * 0.48
      )
        return;
      previewTried = true;
    }
    const cut =
      !early && !pause && seam > start + SAMPLE_RATE * (limit - 1) && end - seam < SAMPLE_RATE * 0.8
        ? seam
        : end;
    active = segment(cut, false, early).finally(() => {
      active = undefined;
      pump();
    });
  };
  function push(chunk: Int16Array) {
    if (signal.aborted || closed || failure) return 0;
    const level = add(chunk);
    pump();
    return level;
  }
  function add(chunk: Int16Array) {
    const length = Math.min(chunk.length, MAX_SAMPLES - end);
    if (!length) return 0;
    samples.set(chunk.subarray(0, length), end);
    let energy = 0;
    for (let i = 0; i < length; i++) energy += chunk[i]! ** 2;
    const rms = Math.sqrt(energy / length);
    end += length;
    if (rms > 90) {
      lastVoice = end;
      voiced += length;
    }
    if (end - start >= SAMPLE_RATE * (preview ? 6.4 : 4.8) && rms < quietest) {
      quietest = rms;
      seam = end;
    }
    return Math.min(1, Math.log1p(rms / 200) / 4);
  }
  return {
    push,
    commitPreview() {
      if (previewEnd) {
        recognized = true;
        advance(previewEnd);
        previewTried = true;
      }
    },
    async finish(tail: Int16Array) {
      // Mark the stop boundary before waiting on another provider response.
      closed = true;
      if (tail.length) add(tail);
      await active;
      if (signal.aborted || failure) return false;
      const remaining = end - start;
      if (remaining > 0 && (lastVoice > start || !recognized)) {
        if (remaining < 2400 && start === 0) throw new Error('录音太短，请再说一次。');
        await segment(end, true);
      }
      if (signal.aborted || failure) return false;
      if (!recognized) throw new Error('未识别到语音，请靠近麦克风再试。');
      return true;
    },
    clear() {
      closed = true;
      samples.fill(0);
    },
  };
}
