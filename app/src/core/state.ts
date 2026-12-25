import type { Access, Attempt, Chat, Command, Item, Notice, Spent, ToolStatus, Usage } from './types';

export interface Thread {
  /** Which turn it starts with, when the earlier ones are not known. */
  first?: number;
  items: Item[];
  running: boolean;
  /** The last notice that is in it already. */
  n?: number;
  /** What the agent is busy with, while nothing else comes. */
  status?: string;
}

/** Text that is added twice would be there twice. */
const has = (thread: Thread, notice: Notice) => (notice.n ?? Infinity) <= (thread.n ?? 0);

/** The open chat. */
export interface View extends Thread {
  chat: Chat;
  /** Its folder is closed to agents that need the internet. */
  access: Access;
  /** The helpers whose steps are known, by their chat. */
  members: Record<string, Thread>;
}

function step<T extends Thread>(thread: T, notice: Notice): T {
  if (has(thread, notice)) return thread;
  switch (notice.type) {
    case 'running':
      return { ...thread, running: notice.running, status: undefined };
    case 'status':
      return { ...thread, status: notice.text };
    case 'usage':
    case 'spent':
    case 'exam':
    case 'planned':
    case 'phone':
    case 'voice':
    case 'logged':
    case 'plans':
    case 'watched':
    case 'studio':
    case 'news':
    case 'waits':
      return thread;
    case 'item': {
      const at = thread.items.findIndex((item) => item.id === notice.item.id);
      const items = at < 0 ? [...thread.items, notice.item] : thread.items.with(at, notice.item);
      return { ...thread, items, status: undefined };
    }
    case 'delta': {
      const at = thread.items.findIndex((item) => item.id === notice.id);
      const old = thread.items[at] ?? { id: notice.id, kind: 'text' as const, text: '' };
      const item = { ...old, text: old.text + notice.text };
      const items = at < 0 ? [...thread.items, item] : thread.items.with(at, item);
      return { ...thread, status: undefined, items };
    }
  }
}

/** The first message names a chat, which the list hears of first. */
export const named = (view: View, chats: Chat[] = []): View => ({ ...view, chat: { ...view.chat, title: chats.find((c) => c.id === view.chat.id)?.title || view.chat.title } });

export function apply(view: View, notice: Notice): View {
  if (notice.chat !== view.chat.id) {
    const member = view.members[notice.chat];
    if (!member) return view;
    return { ...view, members: { ...view.members, [notice.chat]: step(member, notice) } };
  }
  if (has(view, notice)) return view;
  if (notice.type === 'usage') return { ...view, chat: { ...view.chat, usage: notice.usage } };
  if (notice.type === 'spent') return { ...view, chat: { ...view.chat, spent: notice.spent } };
  const next = step(view, notice);
  // a helper is announced before its first step, so nothing of it is missed
  const added = notice.type === 'item' ? notice.item.member : undefined;
  if (added?.status !== 'running' || view.members[added.chat]) return next;
  return { ...next, members: { ...next.members, [added.chat]: { first: added.turn, items: [], running: false } } };
}

/** A helper's steps, read just now, with what came while they were read. */
export const withMember = (view: View, id: string, thread: Thread, since: Notice[]): View =>
  since.filter((notice) => notice.chat === id).reduce(apply, { ...view, members: { ...view.members, [id]: thread } });

/** What a helper did for one of the questions it was given, if that is known. */
export function turnOf(thread: Thread | undefined, turn: number): Item[] | undefined {
  if (!thread) return undefined;
  const starts = thread.items.flatMap((item, at) => (item.kind === 'user' ? [at] : []));
  const n = turn - (thread.first ?? 1);
  if (n < 0) return undefined;
  return starts[n] === undefined ? [] : thread.items.slice(starts[n], starts[n + 1]);
}

export const add = (a: Spent, b: Spent): Spent => ({
  fresh: a.fresh + b.fresh,
  cached: a.cached + b.cached,
  written: a.written + b.written,
});

const asks = (thread: Thread) => 
  thread.items.some((i) => i.tool?.status === 'waiting' || i.member?.change?.review === 'waiting');

/** Something waits for the user's yes, from the agent or one of its helpers. */
export const waits = (view: View) => asks(view) || Object.values(view.members).some(asks);

type LineKind = 'add' | 'del' | 'hunk' | 'file' | 'same';

/** A diff's lines with what each one is. A line of content that starts like a header is not one. */
export function diffLines(diff: string): { kind: LineKind; text: string }[] {
  const lines = diff.replace(/\n+$/, '').split('\n');
  let inHunk = false;
  const kinds = lines.map((text) => {
    const kind: LineKind =
      !inHunk && (text.startsWith('--- ') || text.startsWith('+++ '))
        ? 'file'
        : text.startsWith('*** ')
          ? 'file'
          : text.startsWith('@@')
            ? 'hunk'
            : text.startsWith('+')
              ? 'add'
              : text.startsWith('-')
                ? 'del'
                : 'same';
    if (kind !== 'file') inHunk = true;
    else if (text.startsWith('*** ')) inHunk = false;
    return { kind, text };
  });
  return kinds.filter((line) => line.text !== '\\ No newline at end of file');
}

/** One diff of git for each file, without git's own lines before it. */
export function perFile(diff: string): { file: string; diff: string }[] {
  return diff.split(/^(?=diff --git )/m).filter(Boolean).map((part) => {
    const [head = '', ...lines] = part.split('\n');
    const from = lines.findIndex((line) => line.startsWith('@@'));
    const about = from < 0 ? lines : lines.slice(0, from);
    // the name after the change, or before it when the file is gone
    const name = /^\+\+\+ "?b\/(.*?)"?\t?$/m.exec(about.join('\n')) ?? /^--- "?a\/(.*?)"?\t?$/m.exec(about.join('\n'));
    const file = name?.[1] ?? / "?b\/(.*?)"?$/.exec(head)?.[1] ?? head;
    // nothing to show line by line: a new empty file, a picture, a mode
    const left = from < 0 ? about.filter((line) => line && !line.startsWith('index ')) : lines.slice(from);
    const gone = about.some((line) => line.startsWith('deleted file'));
    return { file: gone ? `${file} (deleted)` : file, diff: left.join('\n') };
  });
}

export const statusText: Record<ToolStatus, string> = {
  running: 'Running',
  waiting: 'Waiting for you',
  done: 'Done',
  failed: 'Failed',
  denied: 'Not allowed',
};

export function tokens(n: number): string {
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(1)}M`;
  return n >= 1000 ? `${Math.round(n / 1000)}k` : String(n);
}

/** `/name more` becomes the command's text, and what the user added to it. */
export function expand(message: string, commands: Command[]): string {
  const [, name, more] = /^\/(\S+)\s*([\s\S]*)$/.exec(message.trim()) ?? [];
  const command = commands.find((c) => c.name === name?.toLowerCase());
  if (!command) return message;
  return more ? `${command.text}\n\n${more}` : command.text;
}

type Limit = Usage['limits'][number];

/** A limit as it stands now: what was heard before it started again does not hold any more. */
export const usedNow = (limit: Limit, now: number) =>
  limit.resets_at !== null && limit.resets_at * 1000 <= now ? 0 : Math.round(limit.used_percent);

/** The limit that will be reached first. */
export function tightest(limits: Limit[], now: number): Limit | undefined {
  return limits.reduce<Limit | undefined>(
    (most, l) => (!most || usedNow(l, now) > usedNow(most, now) ? l : most),
    undefined,
  );
}

/** How long from now, in its two largest units. */
export function until(seconds: number, now: number): string {
  const minutes = Math.max(0, Math.round((seconds * 1000 - now) / 60_000));
  const [d, h, m] = [Math.floor(minutes / 1440), Math.floor((minutes % 1440) / 60), minutes % 60];
  return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`;
}

export const sum = (rows: { spent: Spent }[]) =>
  rows.reduce((all, row) => add(all, row.spent), { fresh: 0, cached: 0, written: 0 });

/** Steps that only looked or ran, and ended well, one after another: they are shown as one line. */
export function grouped(items: Item[]): (Item | Item[])[] {
  // whether an answer's evidence holds is for the user to see
  const quiet = ({ tool }: Item) => tool?.status === 'done' && tool.action !== 'edit' && tool.action !== 'send' && !tool.target.startsWith('Evidence: ');
  const rows: (Item | Item[])[] = [];
  for (let from = 0; from < items.length; ) {
    let to = from;
    while (to < items.length && quiet(items[to]!)) to++;
    if (to - from > 2) rows.push(items.slice(from, to));
    else rows.push(...items.slice(from, (to = Math.max(to, from + 1))));
    from = to;
  }
  return rows;
}

/** What a group of steps did: "Looked 4 times, ran 2 commands". */
export function summary(items: Item[]): string {
  const count = (action: string) => items.filter((i) => i.tool?.action === action).length;
  const [read, ran, other] = [count('read'), count('run'), count('other')];
  const parts = [
    read && `looked ${read} time${read > 1 ? 's' : ''}`,
    ran && `ran ${ran} command${ran > 1 ? 's' : ''}`,
    other && `used ${other} tool${other > 1 ? 's' : ''}`,
  ].filter(Boolean);
  const text = parts.join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export const ACCESS: Record<Access, { name: string; about: string }> = {
  all: { name: 'All agents', about: 'Claude, Codex and the ones on this Mac. What they read is sent to their company.' },
  local: { name: 'This Mac only', about: 'Only agents that run on this Mac, without internet. Nothing leaves it.' },
  none: { name: 'Nobody', about: 'No agent can read, change or run anything in it.' },
};

/** A path as people write it. */
export const home = (path: string) => path.replace(/^\/Users\/[^/]+/, '~');

interface Score {
  passed: number;
  tried: number;
  /** It broke off: says nothing about how good the agent is. */
  errors: number;
  /** On average, over what was tried. */
  ms: number;
  spent: Spent;
}

export function score(attempts: Attempt[]): Score {
  const tried = attempts.filter((a) => a.mark !== 'error');
  const n = Math.max(tried.length, 1);
  const all = tried.reduce((sum, a) => add(sum, a.spent), { fresh: 0, cached: 0, written: 0 });
  return {
    passed: tried.filter((a) => a.mark === 'passed').length,
    tried: tried.length,
    errors: attempts.length - tried.length,
    ms: tried.reduce((sum, a) => sum + a.ms, 0) / n,
    spent: { fresh: Math.round(all.fresh / n), cached: Math.round(all.cached / n), written: Math.round(all.written / n) },
  };
}

export const folderName = (path: string) => path.split('/').filter(Boolean).at(-1) ?? path;

/** Minutes in words. */
export function spell(minutes: number): string {
  const [n, unit] = minutes % 1440 === 0 ? [minutes / 1440, 'day'] : minutes % 60 === 0 ? [minutes / 60, 'hour'] : [minutes, 'minute'];
  return `${n} ${unit}${n === 1 ? '' : 's'}`;
}

/** "every hour", "every 5 minutes". */
export const every = (minutes: number) => `every ${spell(minutes).replace(/^1 /, '')}`;

/** A moment, with its day only when that is not today. */
export function when(at: number): string {
  const [then, now] = [new Date(at), new Date()];
  const time = then.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return then.toDateString() === now.toDateString()
    ? time
    : `${then.toLocaleDateString([], { month: 'short', day: 'numeric' })}, ${time}`;
}

/** Two short texts line by line: what both have, what went, what came. */
export function diffWords(before: string, after: string): { kind: string; text: string }[] {
  const [a, b] = [before ? before.split('\n') : [], after ? after.split('\n') : []];
  // the longest lines in common from each place on
  const same = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      same[i]![j] = a[i] === b[j] ? same[i + 1]![j + 1]! + 1 : Math.max(same[i + 1]![j]!, same[i]![j + 1]!);
  const lines: { kind: string; text: string }[] = [];
  for (let i = 0, j = 0; i < a.length || j < b.length; ) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      lines.push({ kind: 'ctx', text: a[i]! });
      i++;
      j++;
    } else if (i < a.length && (j >= b.length || same[i + 1]![j]! >= same[i]![j + 1]!)) lines.push({ kind: 'del', text: `- ${a[i++]}` });
    else lines.push({ kind: 'add', text: `+ ${b[j++]}` });
  }
  return lines;
}

/** From which item on a chat is drawn, so that the one a search led to is among them. At -1 it is
 *  none of the chat's own: a helper said it, anywhere, so all is drawn. Given its own answer it
 *  gives the same again: asked on every draw, anything else would never end. */
export const drawnFrom = (first: number, sought: number) => (sought < first ? Math.max(sought - 20, 0) : first);
