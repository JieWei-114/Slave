// Runs beside the page's sound: hands on what the microphone gives, piece by piece.
registerProcessor(
  'mic',
  class extends AudioWorkletProcessor {
    process([input]) {
      if (input[0]) this.port.postMessage(input[0].slice());
      return true;
    }
  },
);
