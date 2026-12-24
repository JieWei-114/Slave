const RATE = 16000;

export interface Recording {
  /** What was said, as base64 of 16 kHz PCM16; empty if there was no sound. */
  finish: () => Promise<string>;
  cancel: () => void;
}

export function toBase64(sound: Float32Array): string {
  const pcm = new DataView(new ArrayBuffer(sound.length * 2));
  sound.forEach((s, at) => pcm.setInt16(at * 2, Math.max(-1, Math.min(1, s)) * 32767, true));
  const bytes = new Uint8Array(pcm.buffer);
  let text = '';
  // all at once is more arguments than a call may have
  for (let at = 0; at < bytes.length; at += 8192) text += String.fromCharCode(...bytes.subarray(at, at + 8192));
  return btoa(text);
}

/** `onLevel`: how loud it is now, 0 to 1. */
export async function record(onLevel: (level: number) => void): Promise<Recording> {
  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } });
  } catch (e) {
    const name = e instanceof DOMException ? e.name : '';
    if (name === 'NotFoundError') throw 'No microphone was found.';
    throw 'Slave may not use the microphone. Allow it in System Settings, Privacy & Security, Microphone.';
  }
  const audio = new AudioContext();
  const pieces: Float32Array[] = [];
  const close = () => {
    stream.getTracks().forEach((track) => track.stop());
    if (audio.state !== 'closed') void audio.close();
  };
  try {
    await audio.audioWorklet.addModule('/mic.js');
    const mic = new AudioWorkletNode(audio, 'mic', { numberOfOutputs: 0 });
    mic.port.onmessage = ({ data }: MessageEvent<Float32Array>) => {
      pieces.push(data);
      if (pieces.length % 12 === 0) onLevel(Math.min(1, Math.max(...data.map(Math.abs)) * 3));
    };
    audio.createMediaStreamSource(stream).connect(mic);
    await audio.resume();
  } catch (e) {
    close();
    throw e;
  }
  return {
    cancel: close,
    finish: async () => {
      const { sampleRate } = audio;
      close();
      const length = pieces.reduce((sum, p) => sum + p.length, 0);
      if (!length) return '';
      const offline = new OfflineAudioContext(1, Math.ceil((length * RATE) / sampleRate), RATE);
      const whole = offline.createBuffer(1, length, sampleRate);
      let at = 0;
      for (const piece of pieces) {
        whole.getChannelData(0).set(piece, at);
        at += piece.length;
      }
      const source = offline.createBufferSource();
      source.buffer = whole;
      source.connect(offline.destination);
      source.start();
      return toBase64((await offline.startRendering()).getChannelData(0));
    },
  };
}
