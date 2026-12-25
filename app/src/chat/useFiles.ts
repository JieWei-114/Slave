import { Away } from '../core/away';
import { dataUrl } from '../core/read';
import type { ChatFile, Given } from '../core/types';
import { keep } from './keep';

/** In one message. */
const MOST = 10;
const PART = 3 * 1024 * 1024;

/** The ways to Conduit, through the Mac: the window's or the phone's. */
export interface FilesApi {
  filePart: (key: string, data: string, at: number) => Promise<null>;
  fileState: (id: string, key: string, name: string, file?: number) => Promise<Given>;
  fileDrop: (id: string, key: string, file?: number) => Promise<null>;
}

export interface Upload {
  key: string;
  name: string;
  size: number;
  /** From 0 to 1. */
  sent: number;
  state: 'sending' | Given['state'];
  problem: string | null;
  file: ChatFile | null;
  read: number;
}

const base64 = async (part: Blob) => (await dataUrl(part)).split(',')[1] ?? '';

/** Where a file stands, in a few words. */
export function standing(f: Upload): string {
  switch (f.state) {
    case 'sending':
      return `${Math.round(f.sent * 100)}%`;
    case 'waiting':
      return 'waits for Conduit: open it';
    case 'key':
      return 'needs Conduit: set it up';
    case 'reading':
      return f.file?.pages ? `reading ${f.read} of ${f.file.pages}` : 'reading';
    case 'ready':
      return `${f.file?.pages ?? 0} ${f.file?.pages === 1 ? 'page' : 'pages'}`;
    case 'error':
      return f.problem ?? 'could not be read';
  }
}

const NONE: Upload[] = [];
const kept = keep(NONE);

/** Again and again while the Mac cannot be reached: a phone sleeps, or changes its network. */
async function until<T>(work: () => Promise<T>, wanted: () => boolean): Promise<T | undefined> {
  for (;;) {
    try {
      return await work();
    } catch (e) {
      if (!(e instanceof Away)) throw e;
      await new Promise((r) => setTimeout(r, 3000));
      if (!wanted()) return undefined;
    }
  }
}

/** Sends a file to Conduit a part at a time and waits until it is read there. */
async function bring(chat: string, api: FilesApi, key: string, file: File) {
  const here = () => kept.get(chat).some((f) => f.key === key);
  const change = (to: Partial<Upload>) => kept.set(chat, (old) => old.map((f) => (f.key === key ? { ...f, ...to } : f)));
  let known: number | undefined;
  const drop = () => void api.fileDrop(chat, key, known).catch(() => {});
  try {
    for (let at = 0; at === 0 || at < file.size; at += PART) {
      const part = await base64(file.slice(at, at + PART));
      await until(() => api.filePart(key, part, at), here);
      // taken out of the message meanwhile
      if (!here()) return drop();
      change({ sent: Math.min(1, (at + PART) / file.size) });
    }
    for (;;) {
      const now = await until(() => api.fileState(chat, key, file.name, known), here);
      known ??= now?.file?.id;
      if (!now || !here()) return drop();
      // the same file was added twice: Conduit has it once
      if (kept.get(chat).some((f) => f.key !== key && f.file && f.file.id === known)) {
        return kept.set(chat, (old) => old.filter((f) => f.key !== key));
      }
      change({ ...now, ...(now.file ? {} : { file: kept.get(chat).find((f) => f.key === key)?.file ?? null }) });
      if (now.state === 'ready' || now.state === 'error') return;
      await new Promise((r) => setTimeout(r, now.state === 'reading' ? 700 : 3000));
      if (!here()) return drop();
    }
  } catch (e) {
    if (!here()) return drop();
    change({ state: 'error', problem: e instanceof Error ? e.message : String(e) });
  }
}

/** The files of a message being written. */
export function useFiles(chat: string, api: FilesApi, onError: (error: string) => void) {
  const files = kept.use(chat);
  const add = (chosen: File[]) => {
    const room = MOST - kept.get(chat).length;
    if (chosen.length > room) onError(`At most ${MOST} files in a message`);
    for (const file of chosen.slice(0, room)) {
      const key = crypto.randomUUID();
      kept.set(chat, (old) => [...old, { key, name: file.name, size: file.size, sent: 0, state: 'sending', problem: null, file: null, read: 0 }]);
      void bring(chat, api, key, file);
    }
  };
  const remove = (key: string) => {
    const gone = files.find((f) => f.key === key);
    kept.set(chat, (old) => old.filter((f) => f.key !== key));
    // one on its way is dropped where it is being sent
    if (gone?.state === 'ready' || gone?.state === 'error') api.fileDrop(chat, key, gone.file?.id).catch((e) => onError(String(e)));
  };
  return {
    files,
    add,
    remove,
    /** These went with a message. */
    sent: (these: Upload[]) => kept.set(chat, (old) => old.filter((f) => !these.some((t) => t.key === f.key))),
    /** All can go. */
    ready: files.every((f) => f.state === 'ready'),
    ids: files.flatMap((f) => (f.file ? [f.file.id] : [])),
  };
}
