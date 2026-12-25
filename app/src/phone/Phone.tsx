import { useCallback, useEffect, useRef, useState } from 'react';
import { apply, folderName, named, tightest, until, usedNow, withMember } from '../core/state';
import { quietly } from '../ui/useDraft';
import { useView } from '../core/useView';
import { ToolCard } from '../chat/ToolCard';
import type { Agent, AtWork, Chat, Command, Notice, Overview } from '../core/types';
import { NotPaired, api } from './bridge';
import { Alerts } from './Alerts';
import { ChatPage } from './ChatPage';

function Pair({ onPaired }: { onPaired: () => void }) {
  const [code, setCode] = useState(/^#[\w-]{8,9}$/.test(location.hash) ? location.hash.slice(1) : '');
  const [name, setName] = useState(/iPad/.test(navigator.userAgent) ? 'iPad' : /iPhone/.test(navigator.userAgent) ? 'iPhone' : 'Phone');
  const [error, setError] = useState('');
  return (
    <form
      className="pair"
      onSubmit={async (e) => {
        e.preventDefault();
        setError('');
        try {
          await api.pair(code, name);
          history.replaceState(null, '', '/');
          onPaired();
        } catch (x) {
          setError(x instanceof Error ? x.message : String(x));
        }
      }}
    >
      <h1>Slave</h1>
      <p>On your Mac: Phone, then "Pair a phone".</p>
      <label>
        Code
        <input value={code} autoCapitalize="characters" autoComplete="off" spellCheck={false} onChange={(e) => setCode(e.target.value)} />
      </label>
      <label>
        Name of this phone
        <input value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      {error && <p role="alert">{error}</p>}
      <button className="primary" disabled={!code.trim()}>
        Pair
      </button>
    </form>
  );
}

function Plans({ usage }: { usage: Overview }) {
  const now = Date.now();
  return (
    <p className="plans">
      {usage.plans.map((plan) => {
        const limit = tightest(plan.limits, now);
        if (!limit) return null;
        const percent = usedNow(limit, now);
        return (
          <span key={plan.name} className={percent >= 80 ? 'high' : ''}>
            {plan.name} <b>{percent}%</b> {percent > 0 && limit.resets_at && until(limit.resets_at, now)}
          </span>
        );
      })}
    </p>
  );
}

interface Desk {
  chats: Chat[];
  now: AtWork;
  usage: Overview;
}

export function Phone() {
  const [paired, setPaired] = useState<boolean | null>(null);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [commands, setCommands] = useState<Command[]>([]);
  const [desk, setDesk] = useState<Desk | null>(null);
  const { view, setView, hear, read } = useView();
  const [error, setError] = useState('');
  const [away, setAway] = useState(false);
  const wanted = useRef('');

  const run = useCallback(async (work: () => Promise<unknown>) => {
    try {
      await work();
      setError('');
      return true;
    } catch (e) {
      if (e instanceof NotPaired) setPaired(false);
      else setError(e instanceof Error ? e.message : String(e));
      return false;
    }
  }, []);

  const look = useCallback(async () => {
    const [chats, now, usage] = await Promise.all([api.chats(), api.now(), api.usage()]);
    setDesk({ chats: chats.filter((c) => !c.parent), now, usage });
    setPaired(true);
  }, []);

  const open = useCallback(async (id: string) => {
    wanted.current = id;
    await read(
      () => api.open(id),
      (next, since) => {
        if (wanted.current === id) setView(since.reduce(apply, next));
      },
    );
  }, [setView, read]);

  // from a notification, with Slave open or not
  useEffect(() => {
    if (!paired) return;
    const [, chat] = /^#chat=([\w-]+)$/.exec(location.hash) ?? [];
    if (chat) {
      history.replaceState(null, '', '/');
      void run(() => open(chat));
    }
    const told = (e: MessageEvent<{ chat?: string }>) => e.data.chat && void run(() => open(e.data.chat!));
    navigator.serviceWorker?.addEventListener('message', told);
    return () => navigator.serviceWorker?.removeEventListener('message', told);
  }, [paired, run, open]);

  // everything is read again whenever the line to the Mac comes back: the phone may have slept
  useEffect(() => {
    if (paired === false) return;
    let source: EventSource | undefined;
    let later: ReturnType<typeof setTimeout> | undefined;
    let soon: ReturnType<typeof setTimeout> | undefined;
    const lookSoon = () => {
      soon ??= setTimeout(() => {
        soon = undefined;
        void quietly(run, look);
      }, 300);
    };
    const connect = () => {
      clearTimeout(later);
      source?.close();
      source = new EventSource('/api/notices');
      source.onopen = () => {
        setAway(false);
        setError('');
        void run(async () => {
          setAgents(await api.agents());
          setCommands(await api.commands());
        });
        void quietly(run, look);
        if (wanted.current) void run(() => open(wanted.current));
      };
      source.onmessage = (event) => {
        const notice = JSON.parse(event.data) as Notice;
        hear(notice);
        if (notice.type === 'running' || notice.type === 'planned' || (notice.type === 'item' && notice.item.tool)) {
          lookSoon();
        }
      };
      source.onerror = () => {
        source?.close();
        setAway(true);
        // tells a phone that was removed from a Mac that sleeps
        void quietly(run, look);
        later = setTimeout(connect, 4000);
      };
    };
    connect();
    const back = () => document.visibilityState === 'visible' && connect();
    document.addEventListener('visibilitychange', back);
    return () => {
      document.removeEventListener('visibilitychange', back);
      clearTimeout(later);
      clearTimeout(soon);
      source?.close();
    };
  }, [paired === false, run, look, open, hear]);

  if (paired === false) return <Pair onPaired={() => setPaired(null)} />;

  const banner = (error || away) && (
    <div className="banner" role="alert">
      <span>{error || 'Connecting to your Mac…'}</span>
      {error && (
        <button className="ghost" onClick={() => setError('')}>
          Close
        </button>
      )}
    </div>
  );
  const decide = (chat: string, approval: string, allow: boolean) =>
    run(async () => {
      try {
        await api.decide(chat, approval, allow);
      } finally {
        await look();
      }
    });

  if (view) {
    return (
      <ChatPage
        key={view.chat.id}
        view={named(view, desk?.chats)}
        agents={agents}
        commands={commands}
        banner={banner}
        onBack={() => {
          wanted.current = '';
          setView(null);
          void quietly(run, look);
        }}
        onDecide={decide}
        onStop={() => run(() => api.stop(view.chat.id))}
        onError={setError}
        onSend={(text, discuss, pictures, files) => run(() => (discuss ? api.discuss : api.send)(view.chat.id, text, pictures, files))}
        onSettle={async (item, take) => {
          await run(() => api.settle(view.chat.id, item, take));
        }}
        onMember={(id) =>
          run(() =>
            read(
              () => api.open(id),
              ({ items, running, n }, since) => setView((v) => v && withMember(v, id, { items, running, n }, since)),
            ),
          )
        }
      />
    );
  }
  if (!desk) return <div className="phone">{banner || <p className="quiet">Loading…</p>}</div>;

  const { chats, now, usage } = desk;
  const projects = [...new Set(chats.map((c) => c.project))];
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  return (
    <div className="phone">
      {banner}
      <div className="scroll">
        <h1>Slave</h1>
        <Plans usage={usage} />
        <Alerts run={run} />
        {now.waiting.length > 0 && <h2>Waits for you</h2>}
        {now.waiting.map((w) => (
          <section key={`${w.chat} ${w.item.id}`}>
            <button className="from" onClick={() => run(() => open(w.top))}>
              {w.title || 'New chat'} <small>{w.agent}</small>
            </button>
            {w.item.tool && <ToolCard once tool={w.item.tool} onDecide={(approval, allow) => decide(w.chat, approval, allow)} />}
            {w.item.member?.change && (
              <button onClick={() => run(() => open(w.top))}>Look at what {w.item.member.agent} changed</button>
            )}
          </section>
        ))}
        {projects.map((project) => (
          <section key={project}>
            <h2>
              {folderName(project)}
              <button
                className="ghost"
                aria-label={`New chat in ${folderName(project)}`}
                onClick={() =>
                  run(async () => {
                    const last = chats.find((c) => c.project === project);
                    if (last) await open((await api.create(project, last.agent)).id);
                  })
                }
              >
                +
              </button>
            </h2>
            {chats
              .filter((c) => c.project === project)
              .map((c) => (
                <button key={c.id} className="row" onClick={() => run(() => open(c.id))}>
                  <span>{c.title || 'New chat'}</span>
                  <small>
                    {now.running.includes(c.id) && <i className="dot" aria-label="Working" />}
                    {name(c.agent)}
                  </small>
                </button>
              ))}
          </section>
        ))}
        {!chats.length && <p className="quiet">No chats yet. Open a folder on your Mac first.</p>}
      </div>
    </div>
  );
}
