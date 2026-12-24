import { useCallback, useEffect, useRef, useState } from 'react';
import { announce, hush, stopped } from './voice/aloud';
import { api, desktop, onNotice, pickFolder } from './core/bridge';
import { ActivityPage } from './pages/ActivityPage';
import { AgentsPage } from './pages/AgentsPage';
import { ChatView } from './chat/ChatView';
import { ConduitPage } from './pages/ConduitPage';
import { ExercisesPage } from './pages/ExercisesPage';
import { FoldersPage } from './pages/FoldersPage';
import { GuidePage } from './pages/GuidePage';
import { PhonePage } from './pages/PhonePage';
import { ResourcesPage } from './pages/ResourcesPage';
import { RulesPage } from './pages/RulesPage';
import { SchedulePage } from './pages/SchedulePage';
import { SettingsPage } from './pages/SettingsPage';
import { type Page, SetupTabs, SideIcon, Sidebar } from './Sidebar';
import { useView } from './core/useView';
import type { Agent, Chat, Command, Rule } from './core/types';
import { VoicePage } from './pages/VoicePage';
import { UsagePage } from './pages/UsagePage';

export function App() {
  const [agents, setAgents] = useState<Agent[]>([]);
  const [chats, setChats] = useState<Chat[]>([]);
  const [busy, setBusy] = useState<Set<string>>(new Set());
  const { view, setView, hear } = useView();
  const [rules, setRules] = useState<Rule[]>([]);
  const [page, setPage] = useState<Page>('chat');
  const [commands, setCommands] = useState<Command[]>([]);
  /** Moves on with every step of the exercises and all planned work. */
  const [beat, setBeat] = useState(0);
  /** What a search led to. */
  const [target, setTarget] = useState('');
  const [error, setError] = useState('');
  /** Text brought in from another app, for the box of the chat that opens. */
  const [given, setGiven] = useState('');
  const [hidden, setHidden] = useState(() => localStorage.getItem('sidebar') === 'hidden');
  const wanted = useRef('');
  const creating = useRef(() => {});

  useEffect(() => localStorage.setItem('sidebar', hidden ? 'hidden' : 'shown'), [hidden]);
  useEffect(() => {
    const keys: Record<string, () => void> = {
      b: () => setHidden((h) => !h),
      n: () => creating.current(),
      ',': () => setPage('settings'),
      '/': () => setPage('guide'),
    };
    const press = (e: KeyboardEvent) => {
      const act = keys[e.key.toLowerCase()];
      if (!act || !(e.metaKey || e.ctrlKey) || e.shiftKey || e.altKey) return;
      e.preventDefault();
      act();
    };
    document.addEventListener('keydown', press);
    return () => document.removeEventListener('keydown', press);
  }, []);

  const run = useCallback(async (work: () => Promise<unknown>) => {
    setError('');
    try {
      await work();
    } catch (e) {
      setError(String(e));
    }
  }, []);

  const open = useCallback(
    (id: string) =>
      run(async () => {
        wanted.current = id;
        const next = await api.open(id);
        // another chat was picked while this one was loading
        if (wanted.current === id) setView(next);
      }),
    [run, setView],
  );

  useEffect(() => {
    let closed = false;
    let close = () => {};
    void run(async () => {
      const off = await onNotice((notice) => {
        announce(notice, wanted.current).catch((e) => setError(String(e)));
        if (notice.type === 'exam' || notice.type === 'planned' || notice.type === 'phone' || notice.type === 'voice' || notice.type === 'plans' || notice.type === 'logged') {
          setBeat((n) => n + 1);
          if (notice.type === 'planned') void run(async () => setChats(await api.chats()));
          return;
        }
        hear(notice);
        if (notice.type !== 'running') return;
        setBusy((old) => {
          const next = new Set(old);
          if (notice.running) next.add(notice.chat);
          else next.delete(notice.chat);
          return next;
        });
      });
      if (closed) return off();
      close = off;
      // which agents are installed takes the user's shell some seconds to tell
      const agentsKnown = run(async () => setAgents(await api.agents()));
      const [chatList, ruleList, commandList] = await Promise.all([
        api.chats(),
        api.rules(),
        api.commands(),
      ]);
      setRules(ruleList);
      setCommands(commandList);
      setChats(chatList);
      const latest = chatList.find((c) => !c.parent);
      if (latest) await open(latest.id);
      await agentsKnown;
    });
    return () => {
      closed = true;
      close();
    };
  }, [open, run, hear]);

  const show = (id: string, item?: string) => {
    setPage('chat');
    setTarget(item ?? '');
    return open(id);
  };

  /** With the agent that was used there last. */
  const create = (project?: string) =>
    run(async () => {
      const folder = project ?? (await pickFolder());
      if (!folder) return;
      const own = chats.filter((c) => !c.parent);
      // one that nothing was said in yet will do
      const empty = own.find((c) => c.project === folder && !c.title);
      if (empty) return await show(empty.id);
      const last = own.find((c) => c.project === folder)?.agent ?? own[0]?.agent;
      const known = await api.agents();
      const agent = known.find((a) => a.id === last && a.installed) ?? known.find((a) => a.installed);
      if (!agent) throw 'No agent is installed. See Settings.';
      const chat = await api.create(folder, agent.id);
      setPage('chat');
      setChats(await api.chats());
      await open(chat.id);
    });

  const createHere = (project?: string) => create(project ?? view?.chat.project ?? chats[0]?.project);
  creating.current = () => void createHere();

  const asking = useRef((_: { text: string; error: string | null }) => {});
  asking.current = async ({ text, error }) => {
    if (error) return setError(error);
    await create(view?.chat.project ?? chats.find((c) => !c.parent)?.project);
    setGiven(text);
  };
  useEffect(() => {
    const off = desktop.on<{ text: string; error: string | null }>('ask', (e) => asking.current(e));
    return () => void off.then((stop) => stop());
  }, []);

  const remove = (id: string) =>
    run(async () => {
      await api.remove(id);
      if (wanted.current === id) {
        wanted.current = '';
        setView(null);
      }
      setChats(await api.chats());
    });

  const change = (id: string, agent: string) =>
    run(async () => {
      await api.switch(id, agent);
      setChats(await api.chats());
      await open(id);
    });

  const setTeam = (id: string, team: string[]) =>
    run(async () => {
      await api.team(id, team);
      await open(id);
    });

  const showMember = (id: string) =>
    run(async () => {
      const { items, running } = await api.open(id);
      setView((v) => v && { ...v, members: { ...v.members, [id]: { items, running } } });
    });

  const send = async (text: string, discuss: boolean, pictures: string[]) => {
    if (!view) return false;
    let sent = false;
    await run(async () => {
      await (discuss ? api.discuss : api.send)(view.chat.id, text, pictures);
      sent = true;
      setChats(await api.chats());
    });
    return sent;
  };

  return (
    <div className={`app${hidden ? ' wide' : ''}`}>
      {hidden && (
        <button className="ghost unhide" title="Show the chats (⌘B)" aria-label="Show the chats" onClick={() => setHidden(false)}>
          <SideIcon />
        </button>
      )}
      <Sidebar
        agents={agents}
        chats={chats.filter((c) => !c.parent)}
        busy={busy}
        beat={beat}
        current={view?.chat.id}
        page={page}
        onPage={setPage}
        onError={setError}
        onOpen={show}
        onHide={() => setHidden(true)}
        onCreate={createHere}
        onFolder={() => create()}
        onRemove={remove}
      />
      <main>
        {error && (
          <div className="banner" role="alert">
            <span>{error}</span>
            <button className="ghost" onClick={() => setError('')}>
              Close
            </button>
          </div>
        )}
        <SetupTabs page={page} onPage={setPage} />
        {page === 'rules' ? (
          <RulesPage
            rules={rules}
            agents={agents}
            onSave={(next) => run(async () => setRules(await api.setRules(next)))}
          />
        ) : page === 'exercises' ? (
          <ExercisesPage agents={agents} rules={rules} beat={beat} run={run} />
        ) : page === 'schedule' ? (
          <SchedulePage agents={agents} chats={chats} beat={beat} run={run} />
        ) : page === 'agents' ? (
          <AgentsPage agents={agents} run={run} onAgents={async () => setAgents(await api.agents())} />
        ) : page === 'folders' ? (
          <FoldersPage run={run} />
        ) : page === 'activity' ? (
          <ActivityPage run={run} beat={beat} onOpen={show} />
        ) : page === 'phone' ? (
          <PhonePage run={run} beat={beat} />
        ) : page === 'guide' ? (
          <GuidePage run={run} onPage={setPage} />
        ) : page === 'voice' ? (
          <VoicePage run={run} beat={beat} />
        ) : page === 'usage' ? (
          <UsagePage agents={agents} run={run} beat={beat} />
        ) : page === 'resources' ? (
          <ResourcesPage run={run} />
        ) : page === 'conduit' ? (
          <ConduitPage run={run} />
        ) : page === 'settings' ? (
          <SettingsPage
            commands={commands}
            run={run}
            onCommands={setCommands}
          />
        ) : view ? (
          <ChatView
            key={view.chat.id}
            view={view}
            agents={agents}
            rules={rules}
            commands={commands}
            target={target}
            onNew={() => create(view.chat.project)}
            onPage={setPage}
            onAgent={(agent) => change(view.chat.id, agent)}
            onTeam={(team) => setTeam(view.chat.id, team)}
            onMember={showMember}
            onSettle={(item, take) => run(() => api.settle(view.chat.id, item, take))}
            onSend={send}
            onError={setError}
            given={given}
            onGiven={() => setGiven('')}
            onDecide={(chat, approval, allow, remember) =>
              run(() => api.decide(chat, approval, allow, remember))
            }
            onStop={() => {
              stopped.add(view.chat.id);
              void hush();
              void run(() => api.stop(view.chat.id));
            }}
          />
        ) : (
          <div className="empty">
            <h1>Slave</h1>
            <p>Open a folder to begin. An agent reads in it by itself, and writes and runs only what you allow.</p>
            <button className="primary" onClick={() => create()}>
              Open folder
            </button>
          </div>
        )}
      </main>
    </div>
  );
}
