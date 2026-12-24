export type ToolStatus = 'running' | 'waiting' | 'done' | 'failed' | 'denied';

export interface Tool {
  action: 'edit' | 'run' | 'read' | 'other';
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
}

export interface Item {
  id: string;
  kind: 'user' | 'text' | 'tool' | 'error' | 'note' | 'member';
  text: string;
  tool?: Tool;
  member?: Member;
  /** Names of pictures the user sent with it. */
  pictures?: string[];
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
  kind: 'claude_cli' | 'codex_app_server' | 'local';
  program: string;
  about: string;
  model: string | null;
  context: number;
  thinking: boolean;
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
  conduit: { on: boolean; url: string; all: boolean };
}

export interface ConduitState {
  key: boolean;
  /** How many an agent gets. */
  tools: number | null;
  problem: string | null;
}

export interface Part {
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
  stored: { name: string; size: number }[];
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
  last?: string;
  error?: string;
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

export type Notice = { chat: string } & (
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
);
