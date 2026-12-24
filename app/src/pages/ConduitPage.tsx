import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import type { ConduitState, Config } from '../core/types';
import { SaveBar, Setting } from '../ui/Fields';
import { type Run, useDraft } from '../ui/useDraft';

function Form({ config, onSave }: { config: Config; onSave: (config: Config) => void }) {
  const { draft, setDraft, changed, undo } = useDraft(config);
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
        <Setting name="What they get" about="Each tool costs tokens in every chat: about 7,000 or 22,500 at its start">
          <select value={String(conduit.all)} onChange={(e) => set({ all: e.target.value === 'true' })}>
            <option value="false">Notes, tasks, skills</option>
            <option value="true">All its tools</option>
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
    void run(async () => setConfig(await api.config()));
    void run(async () => setState(await api.conduit()));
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
          Your notes, tasks and skills for the agents here. They write tasks and notes themselves; knowledge and lessons
          wait for your yes in Conduit. Chats in offline folders, helpers and the local model do not get it.
        </p>
      </header>
      <Form
        config={config}
        onSave={(next) =>
          run(async () => {
            setConfig(await api.setConfig(next));
            setState(await api.conduit());
          })
        }
      />
      <section className="card">
        <h2>
          Connection
          <span className="tabs">
            <button onClick={look}>Test</button>
          </span>
        </h2>
        {state.tools !== null ? (
          <p>Works. An agent gets {state.tools} tools.</p>
        ) : (
          <p className={state.key ? 'wrong' : ''}>{state.problem}</p>
        )}
        {state.key ? (
          <div className="line">
            <span>Slave keeps the key. The agents never see it.</span>
            <button onClick={() => keep('')}>Remove the key</button>
          </div>
        ) : (
          <>
            <ol className="phone-steps">
              <li>In Conduit, open AI, then Rules, then Tokens, and make a token for Slave.</li>
              <li>Put it here. It is shown only once there.</li>
            </ol>
            <form
              className="line"
              onSubmit={(e) => {
                e.preventDefault();
                void keep(key);
              }}
            >
              <input type="password" aria-label="Token" placeholder="Token" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} />
              <button className="primary" disabled={!key.trim()}>
                Keep
              </button>
            </form>
          </>
        )}
      </section>
    </div>
  );
}
