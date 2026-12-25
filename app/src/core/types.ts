export type ToolStatus = 'running' | 'waiting' | 'done' | 'failed' | 'denied';

export interface Tool {
  action: 'edit' | 'run' | 'read' | 'send' | 'other';
  target: string;
  diff?: string;
  output?: string;
  status: ToolStatus;
  approval?: string;
}

/** A part of the work given to another agent; the item's text is its answer. */
export interface Member {
  chat: string;
  /** Which question to this helper it is, from 1. */
  turn: number;
  agent: string;
  task: string;
  /** Its chat is one of the user's own, not a helper's. */
  elsewhere?: boolean;
  /** Word for word all it was told; empty in older chats. */
  given?: string;
  /** What it does for whom, when that is not simply the lead's task. */
  note?: string;
  changes: boolean;
  status: ToolStatus;
  spent: Spent;
  /** What it changed in a copy of its own. */
  change?: Change;
}

export interface Change {
  files: string[];
  diff: string;
  review: 'waiting' | 'taken' | 'left';
  /** Files that were changed in the same places since: it could not be brought in. */
  clash?: string[];
  /** While it can be taken out of the folder again. */
  undo?: object;
  /** It was in the folder, and was taken out again. */
  undone?: boolean;
}

export interface Item {
  id: string;
  kind: 'user' | 'text' | 'tool' | 'error' | 'note' | 'member';
  text: string;
  tool?: Tool;
  member?: Member;
  /** Names of pictures the user sent with it. */
  pictures?: string[];
  files?: ChatFile[];
}

/** A file of a message; it is in Conduit. */
export interface ChatFile {
  /** 3 is F3 there. */
  id: number;
  name: string;
  pages: number;
  /** In the user's knowledge, not this chat's alone. */
  kept: boolean;
}

/** Where a file that was given stands. */
export interface Given {
  state: 'waiting' | 'key' | 'reading' | 'ready' | 'error';
  problem: string | null;
  file: ChatFile | null;
  read: number;
}

/** Tokens really used, everything that was sent again included. */
export interface Spent {
  fresh: number;
  cached: number;
  written: number;
}

export interface Usage {
  model: string | null;
  context_used: number | null;
  context_window: number | null;
  limits: { label: string; used_percent: number; resets_at: number | null }[];
}

export interface Chat {
  id: string;
  title: string;
  project: string;
  agent: string;
  updated_at: number;
  usage: Usage;
  spent: Spent;
  /** The chat it helps in. */
  parent: string | null;
  /** The agents that may help in it. */
  team: string[];
}

export interface Agent {
  id: string;
  name: string;
  installed: boolean;
  /** Runs on this machine, kept off the network. */
  offline: boolean;
  /** It can be given pictures. */
  sees: boolean;
  /** Its model could, once the program for it is there. */
  could_see: boolean;
  /** It can give work to others. */
  leads: boolean;
}

/** A kind of work and who does it: the first agent, the next if it fails, and who checks it. */
export interface Rule {
  work: string;
  agents: string[];
  check: string | null;
}

/** A message sent often, under a short name. */
export interface Command {
  name: string;
  text: string;
}

export interface AgentConfig {
  /** Empty for a new one. */
  id: string;
  name: string;
  kind: 'claude_cli' | 'codex_app_server' | 'local' | 'service';
  /** Of a service: where it is. */
  address?: string;
  /** Of a service: its model takes pictures. */
  sees?: boolean;
  program: string;
  about: string;
  model: string | null;
  context: number;
  thinking: boolean;
  /** Said to it before every conversation. */
  role: string;
  /** What it may use of Slave: found, tell, learn, and `to:` with the id of a connection. */
  uses: string[];
}

export interface Config {
  agents: AgentConfig[];
  blocked: string[];
  local_ports: string[];
  limits: { helpers_at_once: number; parts_a_message: number; plan_percent: number };
  voice: {
    model: string;
    words: string;
    reader: string;
    /** Words a minute. */
    pace: number;
    aloud: boolean;
    /** Keys that work in every app; empty for none. */
    keys_speak: string;
    keys_read: string;
    keys_ask: string;
  };
  conduit: { on: boolean; url: string; all: boolean; web: boolean };
  tools: Extra[];
}

/** A program that offers tools to the agents (MCP). */
export interface Extra {
  id: string;
  name: string;
  about: string;
  command: string;
  on: boolean;
  /** Asked before it does what may change something. */
  ask: boolean;
  /** Runs outside Slave's lock: Chrome does not start inside it. */
  unlocked?: boolean;
  /** About how much of each conversation it takes. */
  tokens: number;
}

export interface ExtraOffer {
  tools: { name: string; about: string; reads: boolean }[];
  tokens: number;
}

export interface ConduitState {
  key: boolean;
  /** How many an agent gets. */
  tools: number | null;
  problem: string | null;
}

interface Part {
  name: string;
  memory: number;
  /** Percent of one core. */
  cpu: number;
  processes: number;
}

export interface Group extends Omit<Part, 'processes'> {
  kind: 'ai' | 'app' | 'system';
  parts: Part[];
}

export interface Machine {
  memory: { total: number; used: number; swap: number; swap_total: number };
  cores: number;
  groups: Group[];
}

export interface Disk {
  total: number;
  free: number;
  /** What the last look through the whole disk found. */
  looked: { at: number; copies: number; shares: DiskShare[] } | null;
  /** Bytes found so far, while it looks. */
  looking: number | null;
  failed: string | null;
}

export interface DiskShare {
  what: 'files' | 'built' | 'caches' | 'docker' | 'models' | 'apps' | 'app_data' | 'shared' | 'swap' | 'macos' | 'unseen';
  size: number;
  places: Place[];
}

export interface Place {
  name: string;
  path: string;
  size: number;
  parts: Place[];
}

export interface VoiceState {
  ready: boolean;
  /** What is being downloaded now. */
  step: string | null;
  error: string | null;
}

export interface Overview {
  spending: { day: string; agent: string; spent: Spent }[];
  plans: { name: string; at: number; limits: Usage['limits'] }[];
  /** Why a plan could not be asked, by its name. */
  problems: Record<string, string>;
  today: string;
  /** Bytes of memory the local model takes now; null if it is not there. */
  local: number | null;
}

export interface Found {
  chat: string;
  title: string;
  item: string;
  text: string;
}

/** Work an agent begins by itself at a set time. */
export interface Plan {
  id: string;
  name: string;
  agent: string;
  project: string;
  text: string;
  time: string;
  days: number[];
  on: boolean;
  /** Minutes until it comes again; 0 is once a day. */
  every: number;
  until: string;
  /** A saved team; its lead is the agent then. */
  team: string;
  last?: string;
  round?: number;
  chat?: string;
  error?: string;
}

export interface Team {
  id: string;
  name: string;
  about: string;
  /** The agent the user talks to. */
  lead: string;
  members: string[];
}

export interface Watch {
  id: string;
  name: string;
  on: boolean;
  url: string;
  connection: string;
  /** Minutes. */
  every: number;
  read: { kind: 'list'; at: string } | { kind: 'number'; at: string } | { kind: 'page' };
  when:
    | { kind: 'new' }
    | { kind: 'words'; words: string[] }
    | { kind: 'above' | 'below'; limit: number }
    | { kind: 'moves'; percent: number };
  tell: boolean;
  work: { agent: string; team: string; project: string; text: string; gap: number } | null;
}

export interface Watched {
  watch: Watch;
  looked: number;
  error: string;
  /** Why the agent could not begin. */
  problem: string;
  last: number | null;
  waiting: number;
  chat: string;
}

/** How an address can be followed, with what is there now. */
export interface Offer {
  read: Watch['read'];
  shows: string[];
}

export interface Saw {
  id: number;
  at: number;
  title: string;
  body: string;
  link: string;
}

export interface Value {
  name: string;
  about: string;
  kind: 'text' | 'number';
  required: boolean;
  least: number | null;
  most: number | null;
  day: number | null;
  one_of: string[];
}

export interface Action {
  name: string;
  about: string;
  method: string;
  path: string;
  values: Value[];
  changes: boolean;
}

export interface Connection {
  id: string;
  name: string;
  about: string;
  url: string;
  header: string;
  mode: 'read' | 'practice' | 'real';
  per_day: number;
  actions: Action[];
}

/** Something an agent wanted to send. */
export interface Sent {
  id: string;
  at: number;
  action: string;
  chat: string;
  who: string;
  given: Record<string, unknown>;
  state: 'practised' | 'asked' | 'refused' | 'sending' | 'unknown' | 'done' | 'failed';
  answer: string;
}

export interface Lesson {
  id: string;
  agent: string;
  by: string | null;
  at: number;
  why: string;
  before: string;
  after: string;
  state: 'open' | 'taken' | 'back' | 'dropped';
  tries: { exercise: string; before: Attempt['mark']; after: Attempt['mark'] }[];
  problem: string;
  /** Why it cannot be taken over. */
  verdict: string | null;
}

export interface Lessons {
  lessons: Lesson[];
  testing: string | null;
  running: Exam['running'];
}

export interface Exercise {
  id: string;
  work: string;
  name: string;
  task: string;
  folder: string;
  at: string;
  files: Record<string, string>;
  hidden: string[];
  tests: Record<string, string>;
  check: { kind: 'command'; command: string } | { kind: 'answer'; pattern: string };
}

export interface Attempt {
  exercise: string;
  agent: string;
  model: string | null;
  at: number;
  mark: 'passed' | 'failed' | 'error';
  answer: string;
  detail: string;
  ms: number;
  spent: Spent;
}

export interface Exam {
  exercises: Exercise[];
  attempts: Attempt[];
  running: { done: number; total: number } | null;
}

/** Who may see a folder: all agents, those on this Mac, or none. */
export type Access = 'all' | 'local' | 'none';

export interface Folder {
  path: string;
  access: Access;
  /** The folder above that decides it. */
  by: string | null;
}

export interface Did {
  id: number;
  at: number;
  who: string;
  chat: string;
  folder: string;
  what: string;
  result: string;
}

export interface PhoneState {
  on: boolean;
  /** The Mac stays awake while it has power. */
  awake: boolean;
  port: number;
  error: string | null;
  tailscale: { installed: boolean; running: boolean; url: string | null; serving: boolean };
  phones: { id: string; name: string; added: number; seen: number }[];
}

/** What goes on in all chats. */
export interface AtWork {
  running: string[];
  /** `chat` is asked by the one that wants it, a helper perhaps; `top` is the chat it belongs to. */
  waiting: { chat: string; top: string; title: string; agent: string; item: Item }[];
}

/** `n` counts them: an opened chat says up to which one it holds. */
export type Notice = { chat: string; n?: number } & (
  | { type: 'item'; item: Item }
  | { type: 'delta'; id: string; text: string }
  | { type: 'usage'; usage: Usage }
  | { type: 'spent'; spent: Spent }
  | { type: 'status'; text: string }
  | { type: 'running'; running: boolean }
  | { type: 'exam' }
  | { type: 'planned' }
  | { type: 'phone' }
  | { type: 'voice' }
  | { type: 'logged' }
  | { type: 'plans' }
  | { type: 'watched' }
  | { type: 'studio' }
  | { type: 'news' | 'waits'; news: { title: string; body: string; chat: string } }
);

/** Who was asked in a search of the web, and how it went. */
export interface WebStep {
  name: string;
  state: 'answered' | 'failed' | 'resting' | 'spare';
  found: number;
  why?: string;
}

/** A page a search of the web found. */
export interface WebHit {
  title: string;
  url: string;
  about: string;
  date?: string;
}
