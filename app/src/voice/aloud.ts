import { api } from '../core/bridge';
import { spoken } from './spoken';
import type { Notice } from '../core/types';

let round = 0;
let queue = Promise.resolve();

/** Stops what is read, and what was to be read after it. */
export function hush() {
  round += 1;
  return api.hush();
}

/** In place of what is being read; returns when it is over. */
export async function read(text: string) {
  await hush();
  await api.speak(text);
}

function readNext(text: string) {
  const mine = round;
  queue = queue.then(() => (mine === round ? api.speak(text) : undefined)).then(
    () => {},
    () => {},
  );
}

const WORDS = {
  zh: { waits: '等你批准', done: '做完了' },
  ms: { waits: 'menunggu kelulusan anda', done: 'sudah siap' },
  en: { waits: 'waits for your yes', done: 'is done' },
};

const told = new Set<string>();
/** Chats the user stopped: they know. */
export const stopped = new Set<string>();

/** Says that an agent is done, or waits, if the user wants that. */
export async function announce(notice: Notice, current?: string) {
  const item = notice.type === 'item' ? notice.item : undefined;
  const approval =
    item?.tool?.status === 'waiting' ? item.tool.approval : item?.member?.change?.review === 'waiting' && item.id;
  if (approval ? told.has(approval) : notice.type !== 'running' || notice.running) return;
  if (approval) told.add(approval);
  if (!approval && stopped.delete(notice.chat)) return;
  const { voice } = await api.config();
  if (!voice.aloud) return;
  // what is not there is an exercise
  const chats = await api.chats();
  const chat = chats.find((c) => c.id === notice.chat);
  if (!chat || (chat.parent && !approval)) return;
  const language = (await api.readers()).find((r) => r.name === voice.reader)?.language.slice(0, 2);
  const words = WORDS[language as keyof typeof WORDS] ?? WORDS.en;
  const title = (chats.find((c) => c.id === chat.parent) ?? chat).title.slice(0, 40);
  if (approval) return readNext(`${title}, ${words.waits}`);
  const { items } = await api.open(chat.id);
  const last = items.findLast((i) => i.kind === 'text' || i.kind === 'error' || i.kind === 'user');
  if (!last || last.kind === 'user') return;
  const text = spoken(last.text, 160) || words.done;
  readNext(chat.id === current ? text : `${title}: ${text}`);
}
