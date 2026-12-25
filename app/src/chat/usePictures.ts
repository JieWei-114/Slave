import { dataUrl } from '../core/read';
import { keep } from './keep';

/** In one message. */
export const MOST = 20;
/** More than this no agent looks at; text in a screenshot stays readable. */
const LONGEST = 2000;
const LARGEST = 3_300_000;
/** Of a message together, a little under what the backend takes. */
const ALL = 23_000_000;

export function fit(width: number, height: number): [number, number] {
  const scale = Math.min(1, LONGEST / Math.max(width, height));
  return [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))];
}

/** Drawn anew: not larger than needed, and without what a camera writes into it, such as the place. */
async function draw(file: File, largest: number): Promise<string> {
  const image = new Image();
  image.src = await dataUrl(file);
  try {
    await image.decode();
  } catch {
    throw `${file.name || 'This'} is not a picture that can be opened`;
  }
  const canvas = document.createElement('canvas');
  [canvas.width, canvas.height] = fit(image.naturalWidth, image.naturalHeight);
  const pen = canvas.getContext('2d')!;
  pen.drawImage(image, 0, 0, canvas.width, canvas.height);
  const exact = canvas.toDataURL('image/png');
  if (exact.length <= largest) return exact;
  // JPEG has no see-through parts: they would turn black
  pen.globalCompositeOperation = 'destination-over';
  pen.fillStyle = '#fff';
  pen.fillRect(0, 0, canvas.width, canvas.height);
  for (const quality of [0.9, 0.75, 0.5]) {
    const url = canvas.toDataURL('image/jpeg', quality);
    if (url.length <= largest) return url;
  }
  throw 'This picture is too large';
}

const NONE: string[] = [];
const kept = keep(NONE);
const drawing = keep(0);

/** The pictures of a message being written. */
export function usePictures(chat: string, onError: (error: string) => void) {
  const pictures = kept.use(chat);
  const ready = drawing.use(chat) === 0;
  const add = async (chosen: File[]) => {
    if (!chosen.length) return;
    drawing.set(chat, (n) => n + 1);
    try {
      const room = MOST - pictures.length;
      const left = ALL - pictures.reduce((sum, url) => sum + url.length, 0);
      const taken = chosen.slice(0, room);
      // one after the other: twenty photos at once are gigabytes of memory
      for (const file of taken) {
        const url = await draw(file, Math.min(LARGEST, left / taken.length));
        kept.set(chat, (old) => [...old, url].slice(0, MOST));
      }
      if (chosen.length > room) onError(`At most ${MOST} pictures in a message`);
    } catch (e) {
      onError(String(e));
    } finally {
      drawing.set(chat, (n) => n - 1);
    }
  };
  const remove = (at: number) => kept.set(chat, (old) => old.filter((_, n) => n !== at));
  /** These went with a message. */
  const sent = (these: string[]) => kept.set(chat, (old) => old.filter((p) => !these.includes(p)));
  return { pictures, add, remove, sent, ready };
}
