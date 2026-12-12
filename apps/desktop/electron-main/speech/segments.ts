import { SAMPLE_RATE } from '../../shared/speech.js';

// Prefer short pauses between phrases. Bound attention memory on long speech
// by cutting at the quietest frame near the limit even without a full pause.
export function segments(pcm: Int16Array): Float32Array[] {
  const frame = SAMPLE_RATE / 50;
  const chunks: Float32Array[] = [];
  let start = -1,
    lastVoice = 0,
    cut = 0,
    lowest = Infinity;
  const finish = (end: number) => {
    if (start >= 0 && end - start >= frame * 6)
      chunks.push(Float32Array.from(pcm.subarray(start, end), (v) => v / 32768));
    start = -1;
    lowest = Infinity;
  };
  for (let i = 0; i < pcm.length; i += frame) {
    const end = Math.min(i + frame, pcm.length);
    let energy = 0;
    for (let j = i; j < end; ++j) energy += pcm[j]! ** 2;
    const level = energy / (end - i);
    if (level > 110 ** 2) {
      if (start < 0) start = Math.max(0, i - 6 * frame, lastVoice);
      lastVoice = end;
    }
    if (start < 0) continue;
    if (end - lastVoice >= frame * 19 && end - start >= SAMPLE_RATE) {
      finish(lastVoice + 6 * frame);
    } else if (end - start >= 18 * SAMPLE_RATE) {
      if (level < lowest) {
        lowest = level;
        cut = i;
      }
      if (end - start >= 22 * SAMPLE_RATE) {
        finish(cut);
        start = cut;
      }
    }
  }
  if (start >= 0) finish(Math.min(pcm.length, lastVoice + 6 * frame));
  return chunks;
}
