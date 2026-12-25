import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import type { ConduitState, Config } from '../core/types';
import { SaveBar, Setting } from '../ui/Fields';
import { Drop } from '../ui/Drop';
import { type Run, saved, useDraft, quietly } from '../ui/useDraft';

function Form({ config, onSave }: { config: Config; onSave: (config: Config) => void }) {
  const { draft, setDraft, changed, undo } = useDraft('conduit', config, (c) => c.conduit);
  const { conduit } = draft;
  const set = (change: Partial<Config['conduit']>) => setDraft({ ...draft, conduit: { ...conduit, ...change } });
  return (
    <>
      <section className="card">
        <Setting name="Agents may use Conduit" about="What they read there goes to the company that runs the agent">
          <select value={String(conduit.on)} onChange={(e) => set({ on: e.target.value === 'true' })}>
            <option value="false">No</option>
            <option value="true">Yes</option>
          </select>
        </Setting>
        <Setting name="What they get" about="Each tool costs tokens in every chat: about 8,000 or 23,000 at its start">
          <select value={String(conduit.all)} onChange={(e) => set({ all: e.target.value === 'true' })}>
            <option value="false">Notes, tasks, skills</option>
            <option value="true">All its tools</option>
          </select>
        </Setting>
        <Setting name="The local model may look things up on the web" about="Conduit searches and reads for it. Only its search words and the addresses leave this Mac. Never in offline folders">
          <select value={String(conduit.web)} onChange={(e) => set({ web: e.target.value === 'true' })}>
            <option value="true">Yes</option>
            <option value="false">No</option>
          </select>
        </Setting>
        <Setting name="Address">
          <input className="address" value={conduit.url} spellCheck={false} onChange={(e) => set({ url: e.target.value })} />
        </Setting>
      </section>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

/** The agents' way to the user's notes, tasks and tools in Conduit. */
export function ConduitPage({ run }: { run: Run }) {
  const [config, setConfig] = useState<Config | null>(null);
  const [state, setState] = useState<ConduitState | null>(null);
  const [key, setKey] = useState('');
  const look = () => run(async () => setState(await api.conduit()));
  useEffect(() => {
    void quietly(run, async () => setConfig(await api.config()));
    void quietly(run, async () => setState(await api.conduit()));
  }, [run]);
  if (!config || !state) return <div className="page" />;
  const keep = (text: string) =>
    run(async () => {
      setState(await api.setConduitKey(text));
      setKey('');
    });

  return (
    <div className="page">
      <header>
        <h1>Conduit</h1>
        <p>
          Conduit is your other app: it holds your notes and tasks, and searches the web. Connect it once, and the agents
          here can use them.
        </p>
      </header>
      <section className="card">
        <h2>
          {state.key ? 'Connection' : 'Connect it'}
          <span className="tabs">
            <button onClick={look}>Test</button>
          </span>
        </h2>
        {state.key ? (
          <>
            {state.tools !== null ? (
              <p>Works. An agent gets {state.tools} tools.</p>
            ) : (
              <p className="wrong">{state.problem}</p>
            )}
            {!config.conduit.on && <p className="wrong">Agents may not use it yet: choose Yes below, then Save.</p>}
            <div className="line">
              <span>Slave keeps the token. The agents never see it.</span>
              <Drop what="the token" label="Remove the token" onDrop={() => void keep('')} />
            </div>
          </>
        ) : (
          <>
            <p>
              Conduit asks every program for a token: a password it makes itself. It costs nothing, and it is not a key
              from Claude, OpenAI or any website.
            </p>
            <ol className="phone-steps">
              <li>Open Conduit. Go to AI, then Rules, and scroll to Tokens.</li>
              <li>Write Slave as the name, leave &quot;Every tool&quot;, and press Make.</li>
              <li>Press Copy. It is shown only once; if you miss it, press Replace there for a new one.</li>
              <li>Paste it here and press Keep. Then choose Yes below, and Save.</li>
            </ol>
            <form
              className="line"
              onSubmit={(e) => {
                e.preventDefault();
                void keep(key);
              }}
            >
              <input type="password" aria-label="Token from Conduit" placeholder="Paste the token from Conduit" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} />
              <button className="primary" disabled={!key.trim()}>
                Keep
              </button>
            </form>
          </>
        )}
      </section>
      <Form
        config={config}
        onSave={(next) =>
          run(async () => {
            setConfig(saved(await api.setConfig({ ...(await api.config()), conduit: next.conduit })));
            setState(await api.conduit());
          })
        }
      />
      <section className="card">
        <h2>Who gets what</h2>
        <ul>
          <li>Claude and Codex: your notes, tasks and skills. They write tasks and notes themselves; knowledge and lessons wait for your yes in Conduit.</li>
          <li>The local model: it searches the web, and reads your notes and tasks. It changes nothing there, and what it reads stays on this Mac.</li>
          <li>In an offline folder: only the local model, and only your notes and tasks. Nothing goes to the web.</li>
          <li>Helpers: nothing. The agent that leads tells them what they need.</li>
        </ul>
      </section>
    </div>
  );
}
