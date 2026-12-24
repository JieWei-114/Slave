import type { View } from '../core/state';
import type { Agent, AtWork, Chat, Command, Overview } from '../core/types';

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
    throw new Error('Your Mac cannot be reached. Is it awake, and Tailscale on?');
  }
  if (response.status === 401) throw new NotPaired();
  if (!response.ok) {
    // from what stands between, when Slave itself is not there
    throw new Error(response.status >= 500 ? 'Slave is not open on your Mac.' : await response.text());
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
  send: (id: string, text: string, pictures: string[]) => call<null>('send', { id, text, pictures }),
  discuss: (id: string, text: string, pictures: string[]) => call<null>('discuss', { id, text, pictures }),
  picture: (id: string, name: string) => call<string>('picture', { id, name }),
  settle: (id: string, item: string, take: boolean) => call<null>('settle', { id, item, take }),
  decide: (id: string, approval: string, allow: boolean) => call<null>('decide', { id, approval, allow }),
  push: () => call<{ key: string; on: boolean }>('push'),
  pushOn: (address: PushSubscriptionJSON) => call<null>('push_on', { address }),
  pushOff: () => call<null>('push_off'),
  stop: (id: string) => call<null>('stop', { id }),
};
