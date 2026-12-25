import { useEffect, useState } from 'react';
import { api } from './core/bridge';
import { folderName } from './core/state';
import type { Agent, Chat, Found } from './core/types';
import { UsagePanel } from './UsagePanel';

export const PAGES = {
  agents: 'Agents',
  teams: 'Teams',
  rules: 'Who does what',
  exercises: 'Tests',
  teaching: 'Improve',
  schedule: 'Schedule',
  watch: 'Watch',
  connections: 'Connections',
  models: 'My models',
  examples: 'Training data',
  train: 'Train',
  exams: 'Compare',
  inside: 'Look inside',
  activity: 'Activity',
  usage: 'Usage',
  settings: 'Settings',
  folders: 'Folders',
  resources: 'Resources',
  conduit: 'Conduit',
  tools: 'Tools',
  voice: 'Voice',
  phone: 'Phone',
  guide: 'Guide',
};
interface Group {
  name: string;
  pages: (keyof typeof PAGES)[];
  title?: string;
  /** Its picture, drawn on 16 by 16. */
  icon: string;
}
/** What the work is done with: a line each, at the foot of the sidebar. Pages that share one have tabs. */
const WORK: Group[] = [
  {
    name: 'Team',
    pages: ['agents', 'teams', 'rules', 'exercises', 'teaching'],
    title: 'Who your agents are, what they are told, and how they work together',
    icon: 'M6 7.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5ZM1.5 13.5c0-2.5 2-4 4.5-4s4.5 1.5 4.5 4M10.5 2.8a2.3 2.3 0 0 1 0 4.4M12.2 9.9c1.4.6 2.3 1.9 2.3 3.6',
  },
  {
    name: 'Automation',
    pages: ['schedule', 'watch', 'connections'],
    title: 'What happens by itself, and services outside',
    icon: 'M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12ZM8 4.8V8l2.2 1.6',
  },
  {
    name: 'Models',
    pages: ['models', 'examples', 'train', 'exams', 'inside'],
    title: 'Make a model of your own on this Mac: train it, and compare it',
    icon: 'M8 2 14 5 8 8 2 5ZM2 8l6 3 6-3M2 11l6 3 6-3',
  },
];
/** What is looked at now and then: side by side in the last row. */
const MORE: Group[] = [
  { name: 'Activity', pages: ['activity'], title: 'What the agents did', icon: 'M1.5 8.5h3l2-5 3 9 2-4h3' },
  { name: 'Usage', pages: ['usage'], title: 'What each plan and model used', icon: 'M3 13.5v-4M8 13.5v-11M13 13.5V6' },
  {
    name: 'Settings',
    pages: ['settings', 'folders', 'resources', 'tools', 'conduit', 'voice', 'phone'],
    title: '⌘ ,',
    icon: 'M1.5 4.5h7M12.5 4.5h2M10.5 6.5a2 2 0 1 0 0-4 2 2 0 0 0 0 4ZM1.5 11.5h2M7.5 11.5h7M5.5 13.5a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z',
  },
  {
    name: 'Guide',
    pages: ['guide'],
    title: 'How to use it, and shortcuts (⌘ /)',
    icon: 'M8 4.2C6.5 3 4.5 2.7 2 2.8v9.7c2.5-.1 4.5.2 6 1.3 1.5-1.1 3.5-1.4 6-1.3V2.8c-2.5-.1-4.5.2-6 1.4ZM8 4.2v9.6',
  },
];
const GROUPS = [...WORK, ...MORE];
export type Page = 'chat' | keyof typeof PAGES;

interface Props {
  agents: Agent[];
  chats: Chat[];
  busy: Set<string>;
  /** They go on only when the user answers. */
  waiting: Set<string>;
  beat: number;
  current?: string;
  page: Page;
  onPage: (page: Page) => void;
  onError: (error: string) => void;
  /** `item`: what to show of it. */
  onOpen: (id: string, item?: string) => void;
  /** In the folder in use, unless another is given. */
  onCreate: (project?: string) => void;
  onFolder: () => void;
  onRemove: (id: string) => void;
  onHide: () => void;
}

export const SideIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" aria-hidden>
    <rect x="1.5" y="2.5" width="13" height="11" rx="2" />
    <path d="M6 2.5v11" />
  </svg>
);

function PageButtons({ className, groups, page, onPage }: { className: string; groups: Group[]; page: Page; onPage: (page: Page) => void }) {
  return (
    <div className={`pages ${className}`}>
      {groups.map(({ name, pages, title, icon }) => {
        const on = pages.some((id) => id === page);
        return (
          <button key={name} title={title} className={on ? 'on' : ''} aria-current={on ? 'page' : undefined} onClick={() => onPage(pages[0]!)}>
            <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
              <path d={icon} />
            </svg>
            {name}
          </button>
        );
      })}
    </div>
  );
}

export function GroupTabs({ page, onPage }: { page: Page; onPage: (page: Page) => void }) {
  const group = GROUPS.find((g) => g.pages.some((id) => id === page));
  if (!group || group.pages.length < 2) return null;
  return (
    <nav className="setup" aria-label={group.name}>
      {group.pages.map((id) => (
        <button key={id} aria-current={page === id ? 'page' : undefined} onClick={() => onPage(id)}>
          {id === 'settings' ? 'General' : PAGES[id]}
        </button>
      ))}
    </nav>
  );
}

export function Sidebar(props: Props) {
  const { agents, chats, busy, waiting, beat, current, page, onPage, onError, onOpen, onCreate, onFolder, onRemove, onHide } = props;
  const [removing, setRemoving] = useState('');
  const [words, setWords] = useState('');
  const [found, setFound] = useState<Found[] | null>(null);
  const searching = words.trim().length > 1;

  useEffect(() => {
    if (!searching) return setFound(null);
    let old = false;
    const wait = setTimeout(async () => {
      try {
        const next = await api.search(words);
        if (!old) setFound(next);
      } catch (e) {
        onError(String(e));
      }
    }, 200);
    return () => {
      old = true;
      clearTimeout(wait);
    };
  }, [words, searching, onError]);

  const projects = [...new Set(chats.map((c) => c.project))];
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? (agents.length ? id : '');

  return (
    <nav className="sidebar" aria-label="Chats">
      <div className="new">
        <button className="primary" onClick={() => onCreate()}>
          New chat
        </button>
        <button title="Start in another folder" onClick={onFolder}>
          Open folder
        </button>
        <button className="ghost" title="Hide the chats (⌘B)" aria-label="Hide the chats" onClick={onHide}>
          <SideIcon />
        </button>
      </div>
      <input
        className="search"
        type="search"
        aria-label="Search all chats"
        placeholder="Search all chats"
        value={words}
        onChange={(e) => setWords(e.target.value)}
      />
      {searching && (
        <div className="chats" aria-label="Found">
          {found?.map((f) => (
            <button key={`${f.chat} ${f.item}`} className="found" onClick={() => onOpen(f.chat, f.item)}>
              <b>{f.title || 'New chat'}</b>
              <span>{f.text}</span>
            </button>
          ))}
          {found && !found.length && <p>Nothing found.</p>}
        </div>
      )}
      <div className="chats" hidden={searching}>
        {projects.map((project) => (
          <section key={project}>
            <header title={project}>
              <span>{folderName(project)}</span>
              <button
                className="ghost"
                title="New chat in this folder"
                aria-label={`New chat in ${folderName(project)}`}
                onClick={() => onCreate(project)}
              >
                +
              </button>
            </header>
            {chats
              .filter((c) => c.project === project)
              .map((c) => (
                <div key={c.id} className={`chat${c.id === current && page === 'chat' ? ' on' : ''}`}>
                  <button className="open" onClick={() => onOpen(c.id)}>
                    <span className="title">{c.title || 'New chat'}</span>
                    <span className="sub">
                      {waiting.has(c.id) ? (
                        <b className="waits">Waits for you</b>
                      ) : (
                        busy.has(c.id) && <i className="dot" role="img" aria-label="Working" />
                      )}
                      {name(c.agent)}
                    </span>
                  </button>
                  <button
                    className={`ghost remove${removing === c.id ? ' armed' : ''}`}
                    aria-label={removing === c.id ? 'Delete this chat for good' : 'Delete chat'}
                    onBlur={() => setRemoving('')}
                    onClick={() => {
                      if (removing !== c.id) return setRemoving(c.id);
                      setRemoving('');
                      onRemove(c.id);
                    }}
                  >
                    {removing === c.id ? 'Delete?' : '×'}
                  </button>
                </div>
              ))}
          </section>
        ))}
      </div>
      <UsagePanel agents={agents} busy={busy.size} beat={beat} onPage={onPage} onError={onError} />
      <PageButtons className="work" groups={WORK} page={page} onPage={onPage} />
      <PageButtons className="more" groups={MORE} page={page} onPage={onPage} />
    </nav>
  );
}
