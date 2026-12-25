import { useCallback, useEffect, useRef, useState } from 'react';
import { announce, hush, stopped } from './voice/aloud';
import { api, desktop, onNotice, pickFolder } from './core/bridge';
import { ActivityPage } from './pages/ActivityPage';
import { AgentsPage } from './pages/AgentsPage';
import { ChatView } from './chat/ChatView';
import { ConnectionsPage } from './pages/ConnectionsPage';
import { TeachingPage } from './pages/TeachingPage';
import { ExamplesPage } from './studio/ExamplesPage';
import { ExamsPage } from './studio/ExamsPage';
import { InsidePage } from './studio/InsidePage';
import { ModelsPage } from './studio/ModelsPage';
import { TrainPage } from './studio/TrainPage';
import { TeamsPage } from './pages/TeamsPage';
import { WatchPage } from './pages/WatchPage';
import type { How } from './chat/Composer';
import { ToolsPage } from './pages/ToolsPage';
import { ConduitPage } from './pages/ConduitPage';
import { ExercisesPage } from './pages/ExercisesPage';
import { FoldersPage } from './pages/FoldersPage';
import { GuidePage } from './pages/GuidePage';
import { PhonePage } from './pages/PhonePage';
import { ResourcesPage } from './pages/ResourcesPage';
import { RulesPage } from './pages/RulesPage';
import { SchedulePage } from './pages/SchedulePage';
import { SettingsPage } from './pages/SettingsPage';
import { type Page, GroupTabs, SideIcon, Sidebar } from './Sidebar';
import { forget } from './chat/keep';
import { apply, named, withMember } from './core/state';
import { useView } from './core/useView';
import { quietly, saved } from './ui/useDraft';
import { Broken, Guard } from './ui/Guard';
import type { Agent, Chat, Command, Rule, Team } from './core/types';
import { VoicePage } from './pages/VoicePage';
import { UsagePage } from './pages/UsagePage';

export function App() {
  const [agents, setAgents] = useState<Agent[]>([]);
  const [chats, setChats] = useState<Chat[]>([]);
  const [busy, setBusy] = useState<Set<string>>(new Set());
  /** Chats with a question for the user, their own or a helper's. */
  const [waiting, setWaiting] = useState<Set<string>>(new Set());
  const { view, setView, hear, read } = useView();
  const [rules, setRules] = useState<Rule[]>([]);
  const [page, setPage] = useState<Page>('chat');
  const [teams, setTeams] = useState<Team[]>([]);
  const [commands, setCommands] = useState<Command[]>([]);
  /** Moves on with every step of the exercises and all planned work. */
  const [beat, setBeat] = useState(0);
  const [studioBeat, setStudioBeat] = useState(0);
  /** What a search led to, and in which chat: until that one is open, another is shown. */
  const [target, setTarget] = useState({ chat: '', item: '', click: 0 });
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
      if (!act || !e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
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
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }, []);

  /** What went wrong on one page is not said on the next. */
  const go = useCallback((next: Page) => {
    setError('');
    setPage(next);
  }, []);

  const open = useCallback(
    (id: string) =>
      run(async () => {
        wanted.current = id;
        await read(
          () => api.open(id),
          (next, since) => {
            // another chat was picked while this one was loading
            if (wanted.current === id) setView(since.reduce(apply, next));
          },
        );
      }),
    [run, setView, read],
  );

  useEffect(() => {
    let closed = false;
    let close = () => {};
    let soon: ReturnType<typeof setTimeout> | undefined;
    const lookWaiting = () => {
      soon ??= setTimeout(() => {
        soon = undefined;
        void quietly(run, async () => setWaiting(new Set((await api.now()).waiting.map((w) => w.top))));
      }, 200);
    };
    void run(async () => {
      const off = await onNotice((notice) => {
        announce(notice, wanted.current).catch((e) => setError(String(e)));
        // macOS shows it
        if (notice.type === 'news' || notice.type === 'waits') return;
        // many a second while a model is trained; only its own pages care
        if (notice.type === 'studio') return setStudioBeat((n) => n + 1);
        if (['exam', 'planned', 'phone', 'voice', 'plans', 'logged', 'watched'].includes(notice.type)) {
          setBeat((n) => n + 1);
          if (notice.type === 'planned') void quietly(run, async () => setChats(await api.chats()));
          return;
        }
        hear(notice);
        if (notice.type === 'running' || (notice.type === 'item' && (notice.item.tool || notice.item.member))) lookWaiting();
        if (notice.type !== 'running') return;
        // begun on the phone, it is not in the list yet
        if (notice.running) void quietly(run, async () => setChats(await api.chats()));
        setBusy((old) => {
          const next = new Set(old);
          if (notice.running) next.add(notice.chat);
          else next.delete(notice.chat);
          return next;
        });
      });
      if (closed) return off();
      close = off;
      lookWaiting();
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
      clearTimeout(soon);
      close();
    };
  }, [open, run, hear]);

  const show = (id: string, item?: string) => {
    setPage('chat');
    setTarget((t) => ({ chat: id, item: item ?? '', click: t.click + 1 }));
    return open(id);
  };

  /** With the agent that was used there last. True when a chat is open for it. */
  const create = async (project?: string) => {
    let made = false;
    await run(async () => {
      const folder = project ?? (await pickFolder());
      if (!folder) return;
      const own = chats.filter((c) => !c.parent);
      // one that nothing was said in yet will do
      const empty = own.find((c) => c.project === folder && !c.title);
      if (empty) {
        made = await show(empty.id);
        return;
      }
      const last = own.find((c) => c.project === folder)?.agent ?? own[0]?.agent;
      const known = await api.agents();
      const agent = known.find((a) => a.id === last && a.installed) ?? known.find((a) => a.installed);
      if (!agent) throw 'No agent is installed. See Settings.';
      const chat = await api.create(folder, agent.id);
      setPage('chat');
      setChats(await api.chats());
      made = await open(chat.id);
    });
    return made;
  };

  const createHere = (project?: string) => create(project ?? view?.chat.project ?? chats[0]?.project);
  creating.current = () => void createHere();

  const asking = useRef((_: { text: string; error: string | null }) => {});
  asking.current = async ({ text, error }) => {
    if (error) return setError(error);
    // never into the chat that happens to be open
    if (await create(view?.chat.project ?? chats.find((c) => !c.parent)?.project)) setGiven(text);
  };
  useEffect(() => {
    const off = desktop.on<{ text: string; error: string | null }>('ask', (e) => asking.current(e));
    return () => void off.then((stop) => stop());
  }, []);

  const remove = (id: string) =>
    run(async () => {
      await api.remove(id);
      forget(id);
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

  const takeTeam = (id: string, agent: string, team: Team) =>
    run(async () => {
      if (agent !== team.lead) await api.switch(id, team.lead);
      await api.team(id, team.members);
      setChats(await api.chats());
      await open(id);
    });

  // another page may have changed them
  useEffect(() => {
    if (page === 'chat') void quietly(run, async () => setTeams(await api.teams()));
  }, [page, run]);

  const showNew = async (id: string) => {
    setChats(await api.chats());
    await show(id);
  };

  const showMember = (id: string) =>
    run(() =>
      read(
        () => api.open(id),
        ({ items, running, n }, since) => setView((v) => v && withMember(v, id, { items, running, n }, since)),
      ),
    );

  const send = async (text: string, how: How, pictures: string[], files: number[]) => {
    if (!view) return false;
    let sent = false;
    await run(async () => {
      const { id } = view.chat;
      if (typeof how === 'object') await api.askChat(id, how.chat, text, pictures, files);
      else await (how === 'discuss' ? api.discuss : api.send)(id, text, pictures, files);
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
        waiting={waiting}
        beat={beat}
        current={view?.chat.id}
        page={page}
        onPage={go}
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
        <GroupTabs page={page} onPage={go} />
        <Guard key={page === 'chat' ? `chat ${view?.chat.id}` : page} instead={<Broken />}>
        {page === 'rules' ? (
          <RulesPage
            rules={rules}
            agents={agents}
            onSave={(next) => run(async () => setRules(saved(await api.setRules(next))))}
          />
        ) : page === 'exercises' ? (
          <ExercisesPage agents={agents} rules={rules} beat={beat} run={run} />
        ) : page === 'schedule' ? (
          <SchedulePage agents={agents} chats={chats} beat={beat} run={run} />
        ) : page === 'watch' ? (
          <WatchPage agents={agents} chats={chats} beat={beat} run={run} onOpen={show} />
        ) : page === 'connections' ? (
          <ConnectionsPage beat={beat} run={run} onOpen={show} />
        ) : page === 'teams' ? (
          <TeamsPage agents={agents} run={run} onOpen={showNew} />
        ) : page === 'teaching' ? (
          <TeachingPage agents={agents} beat={beat} run={run} />
        ) : page === 'models' ? (
          <ModelsPage beat={studioBeat} run={run} onTrain={() => setPage('train')} onAgents={async () => setAgents(await api.agents())} />
        ) : page === 'examples' ? (
          <ExamplesPage beat={studioBeat} run={run} />
        ) : page === 'train' ? (
          <TrainPage beat={studioBeat} run={run} />
        ) : page === 'exams' ? (
          <ExamsPage beat={studioBeat} run={run} />
        ) : page === 'inside' ? (
          <InsidePage beat={studioBeat} run={run} />
        ) : page === 'agents' ? (
          <AgentsPage agents={agents} run={run} onAgents={async () => setAgents(await api.agents())} />
        ) : page === 'folders' ? (
          <FoldersPage run={run} />
        ) : page === 'activity' ? (
          <ActivityPage run={run} beat={beat} onOpen={show} />
        ) : page === 'phone' ? (
          <PhonePage run={run} beat={beat} />
        ) : page === 'guide' ? (
          <GuidePage run={run} onPage={go} />
        ) : page === 'voice' ? (
          <VoicePage run={run} beat={beat} />
        ) : page === 'usage' ? (
          <UsagePage agents={agents} run={run} beat={beat} />
        ) : page === 'resources' ? (
          <ResourcesPage run={run} />
        ) : page === 'tools' ? (
          <ToolsPage run={run} />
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
            view={named(view, chats)}
            agents={agents}
            rules={rules}
            commands={commands}
            target={target.chat === view.chat.id ? target.item : ''}
            click={target.click}
            onNew={() => create(view.chat.project)}
            chats={chats}
            onVisit={(id) => void show(id)}
            onPage={go}
            onRename={(title) =>
              run(async () => {
                await api.rename(view.chat.id, title);
                setChats(await api.chats());
              })
            }
            onAgent={(agent) => change(view.chat.id, agent)}
            onTeam={(team) => setTeam(view.chat.id, team)}
            teams={teams}
            onSaved={(team) => takeTeam(view.chat.id, view.chat.agent, team)}
            onMember={showMember}
            onSettle={(item, take) => run(() => api.settle(view.chat.id, item, take))}
            onUndo={(item) => run(() => api.undo(view.chat.id, item))}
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
        </Guard>
      </main>
    </div>
  );
}
