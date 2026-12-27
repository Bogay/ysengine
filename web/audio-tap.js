// @ts-check
// Records what reaches it, in the audio thread (web/audio-bus.js `record`):
// 16-bit samples, left and right in turn, posted a second at a time, then
// null. It ends after `frames`, or when it is told to stop. A sample is
// written as crates/gay-formats/src/wav.rs writes one.

/* global AudioWorkletProcessor, registerProcessor, sampleRate */

registerProcessor('gay-tap', class extends AudioWorkletProcessor {
  constructor({ processorOptions }) {
    super();
    this.left = processorOptions.frames;
    this.stopped = false;
    this.part = new Int16Array(2 * Math.ceil(sampleRate));
    this.at = 0;
    this.port.onmessage = () => { this.stopped = true; };
  }

  process([input], [output]) {
    // Nothing plays on the bus: no channels, and silence to keep.
    const [l, r = l] = input;
    const count = this.stopped ? 0 : Math.min(this.left, output[0].length);
    const pcm = (x) => Math.round(Math.min(1, Math.max(-1, x)) * 32767);
    for (let i = 0; i < count; i++) {
      this.part[this.at++] = l ? pcm(l[i]) : 0;
      this.part[this.at++] = r ? pcm(r[i]) : 0;
      if (this.at === this.part.length) this.give();
    }
    this.left -= count;
    if (this.left > 0 && !this.stopped) return true;
    this.give();
    this.port.postMessage(null);
    return false;
  }

  give() {
    if (this.at) this.port.postMessage(this.part.slice(0, this.at));
    this.at = 0;
  }
});
