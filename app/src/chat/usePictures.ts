import { useCallback, useState } from 'react';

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

const readFile = (file: File) =>
  new Promise<string>((done, failed) => {
    const reader = new FileReader();
    reader.onload = () => done(String(reader.result));
    reader.onerror = () => failed(reader.error);
    reader.readAsDataURL(file);
  });

/** Drawn anew: not larger than needed, and without what a camera writes into it, such as the place. */
async function draw(file: File, largest: number): Promise<string> {
  const image = new Image();
  image.src = await readFile(file);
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

/** The pictures of a message being written. */
export function usePictures(sees: boolean, onError: (error: string) => void) {
  const [pictures, setPictures] = useState<string[]>([]);
  const add = useCallback(
    async (files: Iterable<File>) => {
      const chosen = [...files].filter((file) => file.type.startsWith('image/'));
      if (!chosen.length) return;
      if (!sees) return onError('This agent cannot see pictures. Pick Claude or Codex below.');
      try {
        const room = MOST - pictures.length;
        const left = ALL - pictures.reduce((sum, url) => sum + url.length, 0);
        const taken = chosen.slice(0, room);
        // one after the other: twenty photos at once are gigabytes of memory
        for (const file of taken) {
          const url = await draw(file, Math.min(LARGEST, left / taken.length));
          setPictures((old) => [...old, url].slice(0, MOST));
        }
        if (chosen.length > room) onError(`At most ${MOST} pictures in a message`);
      } catch (e) {
        onError(String(e));
      }
    },
    [sees, onError, pictures],
  );
  const remove = (at: number) => setPictures((old) => old.filter((_, n) => n !== at));
  return { pictures, add, remove, clear: () => setPictures([]) };
}
