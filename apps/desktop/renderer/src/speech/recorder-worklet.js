/* AudioWorklet global scope. Copy mono input into transferable 40 ms blocks.
   A stop message is an ordered barrier behind every block already posted. */
class DictationProcessor extends globalThis.AudioWorkletProcessor {
  constructor() {
    super();
    this.samples = new Int16Array(640);
    this.at = 0;
    this.closed = false;
    this.port.onmessage = () => {
      if (this.closed) return;
      this.closed = true;
      const tail = this.samples.slice(0, this.at);
      this.port.postMessage({ tail }, [tail.buffer]);
    };
  }
  process(inputs) {
    if (this.closed) return false;
    const channels = inputs[0];
    if (!channels?.length) return true;
    for (let i = 0; i < channels[0].length; i++) {
      let sum = 0;
      for (const channel of channels) sum += channel[i];
      this.samples[this.at++] = Math.round(
        Math.max(-1, Math.min(1, sum / channels.length)) * 32767,
      );
      if (this.at === this.samples.length) {
        this.port.postMessage(this.samples, [this.samples.buffer]);
        this.at = 0;
        this.samples = new Int16Array(640);
      }
    }
    return true;
  }
}
globalThis.registerProcessor('aura-dictation', DictationProcessor);
