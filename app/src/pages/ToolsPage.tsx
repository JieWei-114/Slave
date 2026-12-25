import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import type { Config, Extra, ExtraOffer } from '../core/types';
import { Drop } from '../ui/Drop';
import { Field, Setting } from '../ui/Fields';
import { type Run, quietly } from '../ui/useDraft';

/** Ready to be turned on. The versions are fixed, so that what was tried is what runs. */
const READY: Extra[] = [
  {
    id: 'context7',
    name: 'Context7',
    about: 'The current documentation of libraries, so that agents do not write code for an old version. What is looked up goes to Context7.',
    command: 'npx -y @upstash/context7-mcp@4.9.19',
    on: false,
    ask: true,
    tokens: 0,
  },
  {
    id: 'browser',
    name: 'Browser',
    about: 'A browser of its own (Playwright): open a site, click, fill in, take a picture. It knows none of your logins.',
    command: 'npx -y @playwright/mcp@0.0.88 --isolated',
    on: false,
    ask: true,
    tokens: 0,
  },
];
const OWN: Extra = { id: '', name: '', about: '', command: '', on: false, ask: true, tokens: 0 };

const size = (tokens: number) => `about ${tokens.toLocaleString()} tokens`;

function Card({ tool, own, onSave, onRemove }: { tool: Extra; own: boolean; onSave: (tool: Extra) => Promise<string>; onRemove: () => Promise<string> }) {
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [offer, setOffer] = useState<ExtraOffer | null>(null);
  const [command, setCommand] = useState(tool.command);
  const save = async (next: Extra) => setError(await onSave(next));
  const look = async (next: Extra, then: (offer: ExtraOffer) => Promise<void> | void) => {
    setBusy('Starting it…');
    setError('');
    try {
      const got = await api.tryTool(next);
      setOffer(got);
      await then(got);
    } catch (e) {
      setError(String(e));
    }
    setBusy('');
  };
  const turn = (on: boolean) => (on ? look(tool, (got) => save({ ...tool, on: true, tokens: got.tokens })) : save({ ...tool, on: false }));
  return (
    <section className="card tool-card" aria-label={tool.name}>
      <header>
        <h2>{tool.name}</h2>
        <label className="line">
          <input type="checkbox" role="switch" checked={tool.on} disabled={!!busy} onChange={(e) => void turn(e.target.checked)} />
          {tool.on ? 'On' : 'Off'}
        </label>
      </header>
      {tool.about && <p>{tool.about}</p>}
      <p role="status">{busy || (tool.on ? `Takes ${size(tool.tokens)} of each conversation.` : 'Off: it takes nothing of any conversation.')}</p>
      {error && (
        <p className="wrong" role="alert">
          {error}
        </p>
      )}
      <details>
        <summary>More</summary>
        <Setting name="Ask me first" about="What the tool says only looks is never asked about; clicking, filling in or changing is">
          <select value={String(tool.ask)} onChange={(e) => void save({ ...tool, ask: e.target.value === 'true' })}>
            <option value="true">Before changes</option>
            <option value="false">Never</option>
          </select>
        </Setting>
        {own && (
          <Setting name="Keep it out of closed folders" about="Turn this off only for a tool that opens Chrome: it does not start otherwise">
            <input type="checkbox" role="switch" checked={!tool.unlocked} onChange={(e) => void save({ ...tool, unlocked: !e.target.checked })} />
          </Setting>
        )}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const next = { ...tool, command };
            void look(next, (got) => save({ ...next, tokens: got.tokens }));
          }}
        >
          <Field label="How it is started">
            <input value={command} spellCheck={false} onChange={(e) => setCommand(e.target.value)} />
          </Field>
          <div className="line">
            <button disabled={!!busy || !command.trim()}>{command === tool.command ? 'See what it offers' : 'Try it and save'}</button>
            {own && <Drop what={tool.name} onDrop={() => void onRemove().then(setError)} />}
          </div>
        </form>
        {offer && (
          <>
            <p>
              {offer.tools.length} tools, {size(offer.tokens)}:
            </p>
            <ul>
              {offer.tools.map((t) => (
                <li key={t.name}>
                  <b>{t.name}</b> {t.about} {!t.reads && <small>may change something</small>}
                </li>
              ))}
            </ul>
          </>
        )}
      </details>
    </section>
  );
}

/** Tools for the agents besides their own, each with its switch. */
export function ToolsPage({ run }: { run: Run }) {
  const [config, setConfig] = useState<Config | null>(null);
  const [own, setOwn] = useState<Extra | null>(null);
  const [wrong, setWrong] = useState('');
  useEffect(() => void quietly(run, async () => setConfig(await api.config())), [run]);
  if (!config) return <div className="page" />;
  const has = (id: string) => config.tools.some((t) => t.id === id);
  const all = [...READY.map((r) => config.tools.find((t) => t.id === r.id) ?? r), ...config.tools.filter((t) => !READY.some((r) => r.id === t.id))];
  const on = all.filter((t) => t.on);
  const keep = async (tools: (now: Extra[]) => Extra[]) => {
    try {
      const now = await api.config();
      setConfig(await api.setConfig({ ...now, tools: tools(now.tools) }));
      return '';
    } catch (e) {
      return String(e);
    }
  };
  const save = (tool: Extra) => keep((now) => (tool.id && has(tool.id) ? now.map((t) => (t.id === tool.id ? tool : t)) : [...now, tool]));
  return (
    <div className="page">
      <header>
        <h1>Tools</h1>
        <p>
          What Claude and Codex may use besides their own tools. Each one that is on takes room in every conversation; one that is off takes none.{' '}
          {on.length ? `On now: ${on.map((t) => t.name).join(', ')}, together ${size(on.reduce((sum, t) => sum + t.tokens, 0))}.` : 'None is on now.'}
        </p>
      </header>
      {all.map((t) => (
        <Card key={t.id + t.command} tool={t} own={!READY.some((r) => r.id === t.id)} onSave={save} onRemove={() => keep((now) => now.filter((x) => x.id !== t.id))} />
      ))}
      {own ? (
        <form
          className="card tool-card"
          onSubmit={(e) => {
            e.preventDefault();
            void save(own).then((e) => (setWrong(e), e || setOwn(null)));
          }}
        >
          <h2>A tool of your own</h2>
          <Field label="Name">
            <input value={own.name} autoFocus onChange={(e) => setOwn({ ...own, name: e.target.value })} />
          </Field>
          <Field label="How it is started, as its page says for MCP">
            <input value={own.command} spellCheck={false} placeholder="npx -y some-mcp-server {project}" onChange={(e) => setOwn({ ...own, command: e.target.value })} />
          </Field>
          <p>It runs as a program of yours and can do what you can on this Mac, except in the folders you closed: add only what you trust. {'{project}'} stands for the folder of the chat. Do not write a key here.</p>
          {wrong && (
            <p className="wrong" role="alert">
              {wrong}
            </p>
          )}
          <div className="line">
            <button className="primary" disabled={!own.name.trim() || !own.command.trim()}>
              Add
            </button>
            <button type="button" onClick={() => setOwn(null)}>
              Cancel
            </button>
          </div>
        </form>
      ) : (
        <button onClick={() => (setWrong(''), setOwn(OWN))}>Add a tool of your own</button>
      )}
    </div>
  );
}
