import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Answer, Offered, Said, StudioState } from '../studio/types';
import type { View } from './state';
import type { Access, Agent, AtWork, Chat, Command, ConduitState, Config, Connection, Did, Disk, Exam, Exercise, Extra, ExtraOffer, Folder, Found, Given, Lessons, Machine, Notice, Offer, Overview, PhoneState, Plan, Rule, Saw, Sent, Team, VoiceState, Watch, Watched, WebHit, WebStep } from './types';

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
  /** Which chats work, and which wait for the user. */
  now: () => call<AtWork>('now'),
  open: (id: string) => call<View>('open', { id }),
  folders: () => call<Folder[]>('folders'),
  setFolder: (path: string, access: Access) => call<Folder[]>('set_folder', { path, access }),
  activity: (words: string) => call<Did[]>('activity', { words }),
  switch: (id: string, agent: string) => call<null>('switch', { id, agent }),
  openPage: (text: string) => call<null>('open_page', { text }),
  rename: (id: string, text: string) => call<null>('rename', { id, text }),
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
  /** Starts it once, to see what it offers. */
  tryTool: (tool: Extra) => call<ExtraOffer>('try_tool', { tool }),
  /** The user's own search of the web, through Conduit. */
  searchWeb: (words: string) => call<{ hits: WebHit[]; steps?: WebStep[] }>('search_web', { words }),
  plans: () => call<Plan[]>('plans'),
  setPlans: (plans: Plan[]) => call<Plan[]>('set_plans', { plans }),
  teams: () => call<Team[]>('teams'),
  setTeams: (teams: Team[]) => call<Team[]>('set_teams', { teams }),
  /** A chat with a saved team. */
  createWith: (project: string, team: string) => call<Chat>('create_with', { project, team }),
  watches: () => call<Watched[]>('watches'),
  setWatches: (watches: Watch[]) => call<Watched[]>('set_watches', { watches }),
  tryWatch: (url: string, connection: string) => call<Offer[]>('try_watch', { url, connection }),
  lookNow: (id: string) => call<null>('look_now', { id }),
  found: (id: string, words: string) => call<Saw[]>('found', { id, words }),
  connections: () => call<{ connections: Connection[]; keys: string[] }>('connections'),
  setConnections: (connections: Connection[]) =>
    call<{ connections: Connection[]; keys: string[] }>('set_connections', { connections }),
  /** Empty takes it away. */
  agentKeys: () => call<string[]>('agent_keys'),
  setAgentKey: (id: string, text: string) => call<string[]>('set_agent_key', { id, text }),
  setKey: (id: string, text: string) => call<string[]>('set_key', { id, text }),
  sends: (id: string) => call<Sent[]>('sends', { id }),
  lessons: () => call<Lessons>('lessons'),
  propose: (agent: string, role: string, why: string) => call<null>('propose', { agent, role, why }),
  editLesson: (id: string, text: string) => call<null>('edit_lesson', { id, text }),
  testLesson: (id: string, exercises: string[], rounds: number) => call<null>('test_lesson', { id, exercises, rounds }),
  takeLesson: (id: string) => call<null>('take_lesson', { id }),
  takeBackLesson: (id: string) => call<null>('take_back_lesson', { id }),
  dropLesson: (id: string) => call<null>('drop_lesson', { id }),
  setUpEyes: () => call<null>('set_up_eyes'),
  studio: () => call<StudioState>('studio'),
  /** One of the things the studio does (see `Do` in studio.rs); its work goes on in the background. */
  studioDo: (what: { do: string } & Record<string, unknown>) => call<string | null>('studio_do', what),
  studioAbout: (text: string) => call<Offered>('studio_about', { text }),
  studioLog: (id: string) => call<Said[]>('studio_log', { id }),
  studioAnswers: (id: string) => call<Answer[]>('studio_answers', { id }),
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
  lookAtDisk: () => call<null>('look_at_disk'),
  showPlace: (id: string) => call<null>('show_place', { id }),
  /** How many it ended. */
  freeMemory: () => call<number>('free_memory'),
  hush: () => call<null>('hush'),
  /** Without sound it only gets ready. */
  hear: (sound?: string) => call<string>('hear', { sound }),
  discuss: (id: string, text: string, pictures: string[], files: number[]) => call<null>('discuss', { id, text, pictures, files }),
  send: (id: string, text: string, pictures: string[], files: number[]) => call<null>('send', { id, text, pictures, files }),
  /** Another chat answers with what it knows, and this one goes on with it. */
  askChat: (id: string, other: string, text: string, pictures: string[], files: number[]) =>
    call<null>('ask_chat', { id, other, text, pictures, files }),
  filePart: (key: string, data: string, at: number) => call<null>('file_part', { key, data, at }),
  fileState: (id: string, key: string, name: string, file?: number) => call<Given>('file_state', { id, key, name, file }),
  fileDrop: (id: string, key: string, file?: number) => call<null>('file_drop', { id, key, file }),
  fileKeep: (id: string, item: string, file: number) => call<null>('file_keep', { id, item, file }),
  picture: (id: string, name: string) => call<string>('picture', { id, name }),
  settle: (id: string, item: string, take: boolean) => call<null>('settle', { id, item, take }),
  undo: (id: string, item: string) => call<null>('undo', { id, item }),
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
