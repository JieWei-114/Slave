import { useEffect, useState } from 'react';
import { api } from './core/bridge';
import { folderName } from './core/state';
import type { Agent, Chat, Found } from './core/types';
import { UsagePanel } from './UsagePanel';

export const PAGES = {
  schedule: 'Schedule',
  activity: 'Activity',
  guide: 'Guide',
  settings: 'Settings',
  agents: 'Agents',
  folders: 'Folders',
  rules: 'Who does what',
  exercises: 'Exercises',
  usage: 'Usage',
  resources: 'Resources',
  conduit: 'Conduit',
  voice: 'Voice',
  phone: 'Phone',
};
/** They share one place, with tabs. */
const SETUP = ['settings', 'agents', 'folders', 'rules', 'exercises', 'usage', 'resources', 'conduit', 'voice', 'phone'] as const;
export type Page = 'chat' | keyof typeof PAGES;

interface Props {
  agents: Agent[];
  chats: Chat[];
  busy: Set<string>;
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

export function SetupTabs({ page, onPage }: { page: Page; onPage: (page: Page) => void }) {
  if (!SETUP.some((id) => id === page)) return null;
  return (
    <nav className="setup" aria-label="Settings">
      {SETUP.map((id) => (
        <button key={id} aria-current={page === id ? 'page' : undefined} onClick={() => onPage(id)}>
          {id === 'settings' ? 'General' : PAGES[id]}
        </button>
      ))}
    </nav>
  );
}

export function Sidebar(props: Props) {
  const { agents, chats, busy, beat, current, page, onPage, onError, onOpen, onCreate, onFolder, onRemove, onHide } = props;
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
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? id;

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
                      {busy.has(c.id) && <i className="dot" aria-label="Working" />}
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
      <div className="pages">
        <button className={page === 'schedule' ? 'on' : ''} onClick={() => onPage('schedule')}>
          {PAGES.schedule}
        </button>
        <button className={page === 'activity' ? 'on' : ''} onClick={() => onPage('activity')}>
          {PAGES.activity}
        </button>
        <button className={page === 'guide' ? 'on' : ''} title="How to use it, and shortcuts (⌘/)" onClick={() => onPage('guide')}>
          {PAGES.guide}
        </button>
        <button className={SETUP.some((id) => id === page) ? 'on' : ''} onClick={() => onPage('settings')}>
          {PAGES.settings}
        </button>
      </div>
    </nav>
  );
}
