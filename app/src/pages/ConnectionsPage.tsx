import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { when } from '../core/state';
import type { Action, Connection, Sent, Value } from '../core/types';
import { Field, Fold, NumberBox, Remove, SaveBar, Text, WordsBox } from '../ui/Fields';
import { Drop } from '../ui/Drop';
import { type Run, saved, useDraft, quietly } from '../ui/useDraft';

const MODES: Record<Connection['mode'], [name: string, about: string]> = {
  read: ['Only look', 'Agents can read. Whatever would change something is refused.'],
  practice: ['Practice', 'What an agent wants to send is checked and written down below, and not sent.'],
  real: ['Real', 'Each one waits for your yes, with all its values shown, and is then sent once.'],
};

const STATES: Record<Sent['state'], string> = {
  practised: 'Practice',
  asked: 'Waits for you',
  refused: 'Not sent',
  sending: 'On its way',
  unknown: 'Not known if it arrived',
  done: 'Sent',
  failed: 'Refused there',
};

function Limit({ label, value, onChange }: { label: string; value: number | null; onChange: (n: number | null) => void }) {
  return (
    <Field label={label}>
      <NumberBox value={value} empty="No limit" onChange={onChange} />
    </Field>
  );
}

function ValueFields({ value, onChange, onRemove }: { value: Value; onChange: (value: Value) => void; onRemove: () => void }) {
  const set = (next: Partial<Value>) => onChange({ ...value, ...next });
  return (
    <div className="value">
      <Field label="Value">
        <input value={value.name} placeholder="amount" onChange={(e) => set({ name: e.target.value })} />
      </Field>
      <Field label="Is">
        <select
          value={value.kind}
          onChange={(e) =>
            set(e.target.value === 'number' ? { kind: 'number', one_of: [] } : { kind: 'text', least: null, most: null, day: null })
          }
        >
          <option value="text">Text</option>
          <option value="number">A number</option>
        </select>
      </Field>
      <Field label="Needed">
        <select value={String(value.required)} onChange={(e) => set({ required: e.target.value === 'true' })}>
          <option value="true">Always</option>
          <option value="false">May be left out</option>
        </select>
      </Field>
      <Remove what={value.name || 'this value'} onClick={onRemove} />
      {value.kind === 'number' ? (
        <>
          <Limit label="At least" value={value.least} onChange={(least) => set({ least })} />
          <Limit label="At most" value={value.most} onChange={(most) => set({ most })} />
          <Limit label="At most in a day, together" value={value.day} onChange={(day) => set({ day })} />
        </>
      ) : (
        <div className="all">
          <Field label="Only one of these, with commas (empty: anything)">
            <WordsBox value={value.one_of} onChange={(one_of) => set({ one_of })} />
          </Field>
        </div>
      )}
      <div className="all">
        <Field label="What it means, for the agent">
          <input value={value.about} onChange={(e) => set({ about: e.target.value })} />
        </Field>
      </div>
    </div>
  );
}

function ActionFields({ action, onChange, onRemove }: { action: Action; onChange: (action: Action) => void; onRemove: () => void }) {
  const set = (next: Partial<Action>) => onChange({ ...action, ...next });
  return (
    <fieldset className="wide action">
      <legend>{action.name || 'New action'}</legend>
      <div className="form">
        <Field label="Name">
          <input value={action.name} placeholder="place order" onChange={(e) => set({ name: e.target.value })} />
        </Field>
        <Field label="It">
          <select
            value={String(action.changes)}
            onChange={(e) => set(e.target.value === 'true' ? { changes: true, method: 'POST' } : { changes: false, method: 'GET' })}
          >
            <option value="false">only looks</option>
            <option value="true">changes something there</option>
          </select>
        </Field>
        <Field label="Method">
          <select value={action.method} onChange={(e) => set({ method: e.target.value })}>
            {(action.changes ? ['POST', 'PUT', 'PATCH', 'DELETE'] : ['GET', 'POST']).map((m) => (
              <option key={m}>{m}</option>
            ))}
          </select>
        </Field>
        <Field label="Path ({name} is the place of a value)">
          <input className="mono" value={action.path} placeholder="orders" onChange={(e) => set({ path: e.target.value })} />
        </Field>
        <Field label="What it does, for the agent" wide>
          <Text value={action.about} onChange={(about) => set({ about })} />
        </Field>
        {action.values.map((value, at) => (
          <ValueFields
            key={at}
            value={value}
            onChange={(next) => set({ values: action.values.with(at, next) })}
            onRemove={() => set({ values: action.values.filter((_, n) => n !== at) })}
          />
        ))}
        <div className="wide actions">
          <button
            onClick={() =>
              set({
                values: [
                  ...action.values,
                  { name: '', about: '', kind: 'text', required: true, least: null, most: null, day: null, one_of: [] },
                ],
              })
            }
          >
            Add a value
          </button>
          <button onClick={onRemove}>Remove this action</button>
        </div>
      </div>
    </fieldset>
  );
}

/** Goes straight to its file; it is never shown again. */
export function KeyField({ has, wide, onKey }: { has: boolean; wide?: boolean; onKey: (key: string) => Promise<boolean> }) {
  const [key, setKey] = useState('');
  return (
    <div className={wide ? 'field wide' : 'field'}>
      <span>{has ? 'Key: kept, and shown to no agent' : 'Key: none yet'}</span>
      <div className="with">
        <input
          type="password"
          aria-label="Key"
          autoComplete="off"
          value={key}
          placeholder={has ? 'A new one' : 'As the service wants it'}
          onChange={(e) => setKey(e.target.value)}
        />
        {!key.trim() && has ? (
          <Drop what="the key" label="Take away" onDrop={() => void onKey('')} />
        ) : (
          <button
            disabled={!key.trim()}
            onClick={async () => {
              // one that was not kept is not typed again
              if (await onKey(key)) setKey('');
            }}
          >
            Keep
          </button>
        )}
      </div>
    </div>
  );
}

function Sends({ connection, beat, run, onOpen }: { connection: string; beat: number; run: Run; onOpen: (chat: string) => void }) {
  const [sends, setSends] = useState<Sent[]>([]);
  useEffect(() => {
    void quietly(run, async () => setSends(await api.sends(connection)));
  }, [connection, beat, run]);
  if (!sends.length) return null;
  return (
    <div className="wide found-list">
      <h3>What agents sent</h3>
      {sends.map((send) => (
        <details key={send.id}>
          <summary>
            <small>{when(send.at)}</small> <b className={`sent ${send.state}`}>{STATES[send.state]}</b> {send.action} · {send.who}
          </summary>
          <pre>{Object.entries(send.given).map(([name, value]) => `${name}: ${value}`).join('\n')}</pre>
          {send.answer && <pre>{send.answer}</pre>}
          <button onClick={() => onOpen(send.chat)}>Open the chat</button>
        </details>
      ))}
    </div>
  );
}

const NEW: Connection = { id: '', name: '', about: '', url: '', header: '', mode: 'practice', per_day: 10, actions: [] };

function Form({ all, keys, beat, run, onSave, onKey, onOpen }: {
  all: Connection[];
  keys: string[];
  beat: number;
  run: Run;
  onSave: (all: Connection[]) => void;
  onKey: (id: string, key: string) => Promise<boolean>;
  onOpen: (chat: string) => void;
}) {
  const { draft, setDraft, changed, undo } = useDraft('connections', all);
  const [open, setOpen] = useState(-1);
  return (
    <>
      {draft.length > 0 && (
        <section className="card folds">
          {draft.map((one, at) => {
            const set = (next: Partial<Connection>) => setDraft(draft.with(at, { ...one, ...next }));
            return (
              <Fold
                key={one.id || `new ${at}`}
                name={one.name || 'New connection'}
                about={
                  <>
                    {one.id && one.header && !keys.includes(one.id) && <em>No key yet · </em>}
                    {MODES[one.mode][0]} · {one.actions.length} {one.actions.length === 1 ? 'action' : 'actions'} · {one.url}
                  </>
                }
                open={open === at}
                onToggle={() => setOpen(open === at ? -1 : at)}
              >
                <Field label="Name">
                  <input value={one.name} placeholder="Broker" onChange={(e) => set({ name: e.target.value })} />
                </Field>
                <Field label="Address that all of it begins with">
                  <input value={one.url} placeholder="https://" onChange={(e) => set({ url: e.target.value })} />
                </Field>
                <Field label="Header for the key (empty: it needs none)">
                  <input value={one.header} placeholder="Authorization" onChange={(e) => set({ header: e.target.value })} />
                </Field>
                {one.id && one.header ? (
                  <KeyField has={keys.includes(one.id)} onKey={(key) => onKey(one.id, key)} />
                ) : (
                  <div className="field">
                    <span>Key</span>
                    <p>{one.header ? 'Save first, then give the key.' : 'Not needed.'}</p>
                  </div>
                )}
                <Field label="What an agent may do">
                  <select value={one.mode} onChange={(e) => set({ mode: e.target.value as Connection['mode'] })}>
                    {Object.entries(MODES).map(([id, [name]]) => (
                      <option key={id} value={id}>
                        {name}
                      </option>
                    ))}
                  </select>
                </Field>
                <Field label="Most sent in a day">
                  <NumberBox value={one.per_day} onChange={(n) => set({ per_day: Math.round(n ?? 0) })} />
                </Field>
                <p className="wide">{MODES[one.mode][1]}</p>
                <Field label="What it is, for the agent" wide>
                  <Text value={one.about} onChange={(about) => set({ about })} />
                </Field>
                {one.actions.map((action, n) => (
                  <ActionFields
                    key={n}
                    action={action}
                    onChange={(next) => set({ actions: one.actions.with(n, next) })}
                    onRemove={() => set({ actions: one.actions.filter((_, x) => x !== n) })}
                  />
                ))}
                <div className="wide actions">
                  <button
                    onClick={() =>
                      set({ actions: [...one.actions, { name: '', about: '', method: 'GET', path: '', values: [], changes: false }] })
                    }
                  >
                    Add an action
                  </button>
                  <button
                    onClick={() => {
                      setDraft(draft.filter((_, n) => n !== at));
                      setOpen(-1);
                    }}
                  >
                    Remove this connection
                  </button>
                </div>
                {one.id && <Sends connection={one.id} beat={beat} run={run} onOpen={onOpen} />}
              </Fold>
            );
          })}
        </section>
      )}
      <button
        onClick={() => {
          setDraft([...draft, NEW]);
          setOpen(draft.length);
        }}
      >
        Add a connection
      </button>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

export function ConnectionsPage({ beat, run, onOpen }: { beat: number; run: Run; onOpen: (chat: string) => void }) {
  const [all, setAll] = useState<{ connections: Connection[]; keys: string[] } | null>(null);
  useEffect(() => {
    void quietly(run, async () => setAll(await api.connections()));
  }, [run]);
  return (
    <div className="page">
      <header>
        <h1>Connections</h1>
        <p>
          Services outside that agents may use: a broker, a shop, a server of yours. You say what can be asked and how far
          it may go; Slave keeps to that whatever an agent wants. Give one to an agent under Team, Agents.
        </p>
      </header>
      {all && (
        <Form
          all={all.connections}
          keys={all.keys}
          beat={beat}
          run={run}
          onOpen={onOpen}
          onSave={(next) =>
            run(async () => {
              const { connections, keys } = await api.setConnections(next);
              setAll({ connections: saved(connections), keys });
            })
          }
          onKey={(id, key) =>
            run(async () => {
              const keys = await api.setKey(id, key);
              setAll((old) => old && { ...old, keys });
            })
          }
        />
      )}
    </div>
  );
}
