import { useSyncExternalStore } from 'react';

const all: ((chat: string) => void)[] = [];
/** The chat was deleted. */
export const forget = (chat: string) => all.forEach((leave) => leave(chat));

/** Something of a message being written, by chat. It is still there after another page was open,
    and what goes on in the background reaches it. */
export function keep<T>(empty: T) {
  const kept = new Map<string, T>();
  const heard = new Set<() => void>();
  const get = (chat: string) => kept.get(chat) ?? empty;
  const set = (chat: string, change: (old: T) => T) => {
    const next = change(get(chat));
    if (next === empty) kept.delete(chat);
    else kept.set(chat, next);
    heard.forEach((hear) => hear());
  };
  all.push((chat) => set(chat, () => empty));
  const listen = (hear: () => void) => {
    heard.add(hear);
    return () => void heard.delete(hear);
  };
  return { get, set, use: (chat: string) => useSyncExternalStore(listen, () => get(chat)) };
}

export const words = keep('');
/** The other chat that is asked. */
export const asked = keep('');
/** On its way: it waits for Conduit. */
export const going = keep(false);
