import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { View } from './state';
import type { Access, Agent, Chat, Command, ConduitState, Config, Did, Disk, Exam, Exercise, Folder, Found, Machine, Notice, Overview, PhoneState, Plan, Rule, VoiceState } from './types';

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
  voice: () => call<VoiceState>('voice'),
  setUpVoice: () => call<VoiceState>('set_up_voice'),
  readers: () => call<{ name: string; language: string }[]>('readers'),
  /** Returns when it is read, or was stopped. */
  speak: (text: string) => call<null>('speak', { text }),
  conduit: () => call<ConduitState>('conduit'),
  /** Empty takes it away. */
  setConduitKey: (text: string) => call<ConduitState>('set_conduit_key', { text }),
  machine: () => call<Machine>('machine'),
  memory: () => call<Machine['memory']>('memory'),
  disk: () => call<Disk>('disk'),
  /** How many it ended. */
  freeMemory: () => call<number>('free_memory'),
  hush: () => call<null>('hush'),
  /** Without sound it only gets ready. */
  hear: (sound?: string) => call<string>('hear', { sound }),
  discuss: (id: string, text: string, pictures: string[]) => call<null>('discuss', { id, text, pictures }),
  send: (id: string, text: string, pictures: string[]) => call<null>('send', { id, text, pictures }),
  picture: (id: string, name: string) => call<string>('picture', { id, name }),
  settle: (id: string, item: string, take: boolean) => call<null>('settle', { id, item, take }),
  decide: (id: string, approval: string, allow: boolean, remember: boolean) =>
    call<null>('decide', { id, approval, allow, remember }),
  stop: (id: string) => call<null>('stop', { id }),
};

/** What only the app can do, not the page in a browser. */
export const desktop = {
  here: isTauri(),
  /** In a browser (tests only) the test sends the event to the page itself. */
  on: async <T>(name: string, act: (payload: T) => void): Promise<() => void> => {
    if (isTauri()) return listen<T>(name, (event) => act(event.payload));
    const take = (event: Event) => act((event as CustomEvent<T>).detail);
    window.addEventListener(name, take);
    return () => window.removeEventListener(name, take);
  },
  /** `on`: Escape is for Slave now. `shown`: the small window stays. */
  dictating: (on: boolean, shown: boolean) => invoke<null>('dictating', { on, shown }),
  /** Types it where the cursor is; false if it could only be copied. */
  writeHere: (text: string) => invoke<boolean>('write_here', { text }),
  mayType: (ask: boolean) => (isTauri() ? invoke<boolean>('may_type', { ask }) : Promise.resolve(false)),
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
