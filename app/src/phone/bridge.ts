import { Away } from '../core/away';
import type { View } from '../core/state';
import type { Agent, AtWork, Chat, Command, Given, Overview } from '../core/types';

/** The Mac does not know this phone, or not any more. */
export class NotPaired extends Error {}

async function post<T>(path: string, args: Record<string, unknown>): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-slave': '1' },
      body: JSON.stringify(args),
    });
  } catch {
    throw new Away('Your Mac cannot be reached. Is it awake, and Tailscale on?');
  }
  if (response.status === 401) throw new NotPaired();
  if (!response.ok) {
    // from what stands between, when Slave itself is not there
    if (response.status >= 500) throw new Away('Slave is not open on your Mac.');
    throw new Error(await response.text());
  }
  return response.json();
}

const call = <T>(name: string, args: Record<string, unknown> = {}) => post<T>(`/api/call/${name}`, args);

export const api = {
  pair: (code: string, name: string) => post<null>('/api/pair', { code, name }),
  agents: () => call<Agent[]>('agents'),
  chats: () => call<Chat[]>('chats'),
  now: () => call<AtWork>('now'),
  usage: () => call<Overview>('usage', { days: 1 }),
  commands: () => call<Command[]>('commands'),
  open: (id: string) => call<View>('open', { id }),
  create: (project: string, agent: string) => call<Chat>('create', { project, agent }),
  send: (id: string, text: string, pictures: string[], files: number[]) => call<null>('send', { id, text, pictures, files }),
  discuss: (id: string, text: string, pictures: string[], files: number[]) => call<null>('discuss', { id, text, pictures, files }),
  filePart: (key: string, data: string, at: number) => call<null>('file_part', { key, data, at }),
  fileState: (id: string, key: string, name: string, file?: number) => call<Given>('file_state', { id, key, name, file }),
  fileDrop: (id: string, key: string, file?: number) => call<null>('file_drop', { id, key, file }),
  fileKeep: (id: string, item: string, file: number) => call<null>('file_keep', { id, item, file }),
  picture: (id: string, name: string) => call<string>('picture', { id, name }),
  settle: (id: string, item: string, take: boolean) => call<null>('settle', { id, item, take }),
  decide: (id: string, approval: string, allow: boolean) => call<null>('decide', { id, approval, allow }),
  push: () => call<{ key: string; on: boolean }>('push'),
  pushOn: (address: PushSubscriptionJSON) => call<null>('push_on', { address }),
  pushOff: () => call<null>('push_off'),
  stop: (id: string) => call<null>('stop', { id }),
};
