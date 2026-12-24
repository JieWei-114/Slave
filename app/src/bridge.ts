import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { View } from './state';
import type { Access, Agent, Chat, Command, Config, Did, Exam, Exercise, Folder, Found, Notice, Overview, PhoneState, Plan, Rule } from './types';

/** In a browser (tests only) the same backend is reached over HTTP; the page's #hash is its token. */
const token = location.hash.slice(1);

async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  if (isTauri()) return invoke<T>('call', { name, args });
  const response = await fetch(`/api/call/${name}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-token': token },
    body: JSON.stringify(args),
  });
  if (!response.ok) throw await response.text();
  return response.json();
}

export const api = {
  agents: () => call<Agent[]>('agents'),
  chats: () => call<Chat[]>('chats'),
  create: (project: string, agent: string) => call<Chat>('create', { project, agent }),
  open: (id: string) => call<View>('open', { id }),
  folders: () => call<Folder[]>('folders'),
  setFolder: (path: string, access: Access) => call<Folder[]>('set_folder', { path, access }),
  activity: (words: string) => call<Did[]>('activity', { words }),
  switch: (id: string, agent: string) => call<null>('switch', { id, agent }),
  remove: (id: string) => call<null>('delete', { id }),
  team: (id: string, team: string[]) => call<null>('team', { id, team }),
  rules: () => call<Rule[]>('rules'),
  setRules: (rules: Rule[]) => call<Rule[]>('set_rules', { rules }),
  commands: () => call<Command[]>('commands'),
  setCommands: (commands: Command[]) => call<Command[]>('set_commands', { commands }),
  config: () => call<Config>('config'),
  setConfig: (config: Config) => call<Config>('set_config', { config }),
  usage: (days: number) => call<Overview>('usage', { days }),
  search: (words: string) => call<Found[]>('search', { words }),
  plans: () => call<Plan[]>('plans'),
  setPlans: (plans: Plan[]) => call<Plan[]>('set_plans', { plans }),
  exam: () => call<Exam>('exam'),
  setExercises: (exercises: Exercise[]) => call<Exercise[]>('set_exercises', { exercises }),
  startExam: (exercises: string[], agents: string[]) =>
    call<null>('start_exam', { exercises, agents }),
  stopExam: () => call<null>('stop_exam'),
  phone: () => call<PhoneState>('phone'),
  setPhone: (on: boolean, awake: boolean) => call<PhoneState>('set_phone', { on, awake }),
  pairPhone: () => call<{ code: string; picture: string; seconds: number }>('pair_phone'),
  forgetPhone: (id: string) => call<null>('forget_phone', { id }),
  discuss: (id: string, text: string) => call<null>('discuss', { id, text }),
  send: (id: string, text: string) => call<null>('send', { id, text }),
  decide: (id: string, approval: string, allow: boolean, remember: boolean) =>
    call<null>('decide', { id, approval, allow, remember }),
  stop: (id: string) => call<null>('stop', { id }),
};

export const pickFolder = (): Promise<string | null> =>
  isTauri() ? invoke('pick_folder') : Promise.resolve(window.prompt('Project folder'));

/** Resolves once the notices really arrive: what happens before that would be missed. */
export async function onNotice(take: (notice: Notice) => void): Promise<() => void> {
  if (isTauri()) return listen<Notice>('notice', (event) => take(event.payload));
  const source = new EventSource(`/api/notices?token=${token}`);
  source.onmessage = (event) => take(JSON.parse(event.data));
  await new Promise((open) => (source.onopen = open));
  return () => source.close();
}
