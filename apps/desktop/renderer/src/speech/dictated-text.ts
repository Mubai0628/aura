import { tidySpeech } from './cleanup';

export type SpeechRange = { start: number; end: number };
type Fragment = SpeechRange & { raw: string };
const join = (left: string, right: string) =>
  /[a-z0-9.,!?]$/iu.test(left) && /^[a-z0-9]/iu.test(right) ? ' ' : '';

// Track only the spans inserted by this recording. Typed corrections become
// ordinary draft text; cancelling removes only the remaining recognized spans.
export class DictatedText {
  value: string;
  spans: Fragment[] = [];
  private preview = false;
  private at: number;
  private to: number;
  private replaced = '';
  private restoreAt = 0;
  constructor(value: string, start: number, end: number) {
    this.value = value;
    this.at = start;
    this.to = end;
  }
  edit(next: string) {
    const prev = this.value;
    if (next === prev) return;
    this.preview = false;
    let left = 0;
    while (left < prev.length && left < next.length && prev[left] === next[left]) left++;
    const diff = next.length - prev.length;
    let right = prev.length;
    while (right > left && right + diff > left && prev[right - 1] === next[right + diff - 1])
      right--;
    const map = (point: number) =>
      point < left ? point : point >= right ? point + diff : right + diff;
    const spans: Fragment[] = [];
    for (const part of this.spans) {
      const { start, end } = part;
      if (end <= left) spans.push(part);
      else if (start >= right) spans.push({ ...part, start: start + diff, end: end + diff });
      else {
        if (start < left) spans.push({ start, end: left, raw: prev.slice(start, left) });
        if (end > right)
          spans.push({ start: right + diff, end: end + diff, raw: prev.slice(right, end) });
      }
    }
    if (this.replaced && left <= this.restoreAt && right > this.restoreAt) this.replaced = '';
    if (left < this.restoreAt) this.restoreAt = map(this.restoreAt);
    if (this.at < this.to && left < this.to && right > this.at) this.at = this.to = right + diff;
    else {
      this.at = map(this.at);
      this.to = map(this.to);
    }
    this.spans = spans;
    this.value = next;
  }
  confirm() {
    this.preview = false;
  }
  append(raw: string, clean: boolean, preview = false) {
    const revise = this.preview ? this.spans.at(-1) : undefined;
    if (revise) {
      this.at = revise.start;
      this.spans = this.spans.slice(0, -1);
    }
    this.preview = preview;
    const before = this.value.slice(0, this.at);
    const after = this.value.slice(this.to);
    if (!revise && this.to > this.at) {
      this.replaced = this.value.slice(this.at, this.to);
      this.restoreAt = this.at;
    }
    const text = clean ? tidySpeech(raw) : raw;
    const gap = this.spans.length ? join(before, text) : '';
    const next = this.at + gap.length + text.length;
    this.spans = [...this.spans, { start: this.at, end: next, raw: gap + raw }];
    const change = { from: this.at, to: this.to, end: next };
    this.at = this.to = next;
    this.value = before + gap + text + after;
    return change;
  }
  render(mode: 'cancel' | 'original') {
    let result = this.value;
    for (let i = this.spans.length - 1; i >= 0; i--) {
      const part = this.spans[i]!;
      result =
        result.slice(0, part.start) + (mode === 'cancel' ? '' : part.raw) + result.slice(part.end);
    }
    if (mode === 'cancel' && this.replaced)
      result = result.slice(0, this.restoreAt) + this.replaced + result.slice(this.restoreAt);
    return result;
  }
}
