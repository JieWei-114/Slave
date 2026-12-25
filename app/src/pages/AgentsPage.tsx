import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { Field, Fold, SaveBar, Text } from '../ui/Fields';
import { folderName } from '../core/state';
import { Toggles } from '../ui/Pick';
import type { Agent, AgentConfig, Config, Connection } from '../core/types';
import { type Run, saved, useDraft, quietly } from '../ui/useDraft';
import { KeyField } from './ConnectionsPage';

const KINDS: Record<AgentConfig['kind'], { label: string; program: string }> = {
  claude_cli: { label: 'Claude Code', program: 'claude' },
  codex_app_server: { label: 'Codex', program: 'codex' },
  local: { label: 'On this Mac', program: 'mlx_lm.server' },
  service: { label: 'Any other AI, by its address', program: '' },
};

/** Addresses that are the same for everyone; any other that speaks as OpenAI's does works too. */
const PLACES = [
  ['Gemini', 'https://generativelanguage.googleapis.com/v1beta/openai'],
  ['OpenRouter', 'https://openrouter.ai/api/v1'],
  ['DeepSeek', 'https://api.deepseek.com/v1'],
  ['Groq', 'https://api.groq.com/openai/v1'],
  ['Mistral', 'https://api.mistral.ai/v1'],
  ['Ollama', 'http://localhost:11434/v1'],
  ['LM Studio', 'http://localhost:1234/v1'],
] as const;

const NEW: AgentConfig = {
  id: '',
  name: '',
  kind: 'claude_cli',
  program: 'claude',
  about: '',
  model: null,
  context: 32768,
  thinking: false,
  role: '',
  uses: [],
};

/** What Slave has for agents, each only for those that are given it. */
const USES = [
  { id: 'found', name: 'What Watch found', title: 'It can look through what your watches collected' },
  { id: 'tell', name: 'Notify me', title: 'It can send you a notification, 6 an hour at most' },
  { id: 'learn', name: 'Propose changes', title: 'It can propose changes to its own role; you decide under Improve' },
];

function Fields({ agent, kept, connections, hasKey, found, onEyes, onKey, onChange }: {
  agent: AgentConfig;
  /** Its address as it was saved: a key given now goes with that one. */
  kept: string | undefined;
  hasKey: boolean;
  onKey: (key: string) => Promise<boolean>;
  connections: Connection[];
  /** What Slave found out about it; none for a new one. */
  found: Agent | undefined;
  onEyes: () => Promise<unknown>;
  onChange: (agent: AgentConfig) => void;
}) {
  const own = agent.kind === 'local' || agent.kind === 'service';
  const here = agent.address?.startsWith('http://');
  return (
    <>
      <Field label="Name">
        <input value={agent.name} onChange={(e) => onChange({ ...agent, name: e.target.value })} />
      </Field>
      <Field label="Runs with">
        <select
          value={agent.kind}
          disabled={agent.id !== ''}
          onChange={(e) => {
            const kind = e.target.value as AgentConfig['kind'];
            onChange({ ...agent, kind, program: KINDS[kind].program });
          }}
        >
          {Object.entries(KINDS).map(([kind, { label }]) => (
            <option key={kind} value={kind}>
              {label}
            </option>
          ))}
        </select>
      </Field>
      <Field label="Model">
        <input
          value={agent.model ?? ''}
          placeholder={agent.kind === 'local' ? 'Name on Hugging Face, or a folder' : agent.kind === 'service' ? 'As the service names it' : 'Its own default'}
          onChange={(e) => onChange({ ...agent, model: e.target.value || null })}
        />
      </Field>
      {agent.kind === 'service' ? (
        <>
          <Field label="Address">
            <input
              value={agent.address ?? ''}
              placeholder="https://…/v1"
              spellCheck={false}
              onChange={(e) => onChange({ ...agent, address: e.target.value })}
            />
          </Field>
          <Toggles
            label="Known addresses"
            all={PLACES.map(([name, address]) => ({ id: address, name, title: address }))}
            chosen={agent.address ? [agent.address] : []}
            onChange={(chosen) => onChange({ ...agent, address: chosen.at(-1) ?? '' })}
          />
          {agent.id && agent.address === kept ? (
            <KeyField wide has={hasKey} onKey={onKey} />
          ) : (
            <div className="field">
              <span>Key</span>
              <p>{here ? 'A server on this Mac usually needs none.' : 'Save first, then give the key.'}</p>
            </div>
          )}
          <p className="wide">
            {here
              ? 'This server runs on your Mac, but Slave cannot tell whether it sends anything on. So it may not read offline folders.'
              : 'What you write, the files it reads and, with Conduit on, the notes it looks up go to this service, and it may charge you. It cannot read offline folders. If you change the address, give the key again.'}
          </p>
        </>
      ) : (
        <Field label="Program">
          <input value={agent.program} onChange={(e) => onChange({ ...agent, program: e.target.value })} />
        </Field>
      )}
      <Field label="Good for (an agent in charge picks its helpers by this)" wide>
        <Text value={agent.about} onChange={(about) => onChange({ ...agent, about })} />
      </Field>
      <Field label="Its role: what it is, how it works, what it never does. It is told this before every conversation" wide>
        <Text
          value={agent.role}
          rows={3}
          placeholder="You collect facts and check each at its source. You do not guess, and say what you could not find."
          onChange={(role) => onChange({ ...agent, role })}
        />
      </Field>
      {!own && (
        <Toggles
          label="It may use"
          all={[...USES, ...connections.map((c) => ({ id: `to:${c.id}`, name: c.name, title: 'A connection' }))]}
          chosen={agent.uses}
          onChange={(uses) => onChange({ ...agent, uses })}
        />
      )}
      {own && (
        <>
          <Field label="Longest conversation, in tokens">
            <input
              type="number"
              min={4096}
              step={4096}
              value={agent.context || ''}
              onChange={(e) => onChange({ ...agent, context: Math.round(Number(e.target.value)) })}
            />
          </Field>
          {agent.kind === 'service' && (
            <Field label="Pictures">
              <select value={String(!!agent.sees)} onChange={(e) => onChange({ ...agent, sees: e.target.value === 'true' })}>
                <option value="false">It cannot see them</option>
                <option value="true">It can see them</option>
              </select>
            </Field>
          )}
          {agent.kind === 'local' && found && <Eyes agent={found} onSetUp={onEyes} />}
          {agent.kind === 'local' && (
            <Field label="Think first">
              <select value={String(agent.thinking)} onChange={(e) => onChange({ ...agent, thinking: e.target.value === 'true' })}>
                <option value="false">No, faster</option>
                <option value="true">Yes, better and several times slower</option>
              </select>
            </Field>
          )}
        </>
      )}
    </>
  );
}

/** Whether a local model can look at pictures, and the program it needs for it. */
function Eyes({ agent, onSetUp }: { agent: Agent; onSetUp: () => Promise<unknown> }) {
  const [busy, setBusy] = useState(false);
  return (
    <div className="field wide">
      <span>Pictures</span>
      {agent.sees ? (
        <p>It can look at pictures. The first one in a chat loads the model again, which takes some seconds.</p>
      ) : agent.could_see ? (
        <>
          <p>This model can see, but needs one more program for it (about 800 MB). Until then only the words in a picture are read, with Conduit.</p>
          <button
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              await onSetUp();
              setBusy(false);
            }}
          >
            {busy ? 'Downloading…' : 'Let it see pictures'}
          </button>
        </>
      ) : (
        <p>This model cannot see. Only the words in a picture are read, with Conduit.</p>
      )}
    </div>
  );
}

function Form({ config, agents, connections, keys, onSave, onKey, onEyes }: {
  config: Config;
  agents: Agent[];
  connections: Connection[];
  keys: string[];
  onSave: (config: Config) => void;
  onKey: (id: string, key: string) => Promise<boolean>;
  onEyes: () => Promise<unknown>;
}) {
  const { draft, setDraft, changed, undo } = useDraft('agents', config, (c) => c.agents);
  const [open, setOpen] = useState(-1);
  const set = (next: AgentConfig[]) => setDraft({ ...draft, agents: next });
  return (
    <>
      <section className="card folds">
        {draft.agents.map((agent, at) => (
          <Fold
            key={agent.id || `new ${at}`}
            name={agent.name || 'New agent'}
            about={
              <>
                {agents.find((a) => a.id === agent.id)?.installed === false && <em>Not installed · </em>}
                {agent.kind === 'service' && agent.id && agent.address?.startsWith('https') && !keys.includes(agent.id) && <em>No key yet · </em>}
                {agent.kind === 'service' ? agent.address?.replace(/^https?:\/\//, '').split('/')[0] : KINDS[agent.kind].label}
                {agent.model && ` · ${folderName(agent.model)}`}
                {agent.about && ` · ${agent.about}`}
              </>
            }
            open={open === at}
            onToggle={() => setOpen(open === at ? -1 : at)}
          >
            <Fields agent={agent} kept={config.agents.find((a) => a.id === agent.id)?.address} connections={connections} hasKey={keys.includes(agent.id)} found={agents.find((a) => a.id === agent.id)} onEyes={onEyes} onKey={(key) => onKey(agent.id, key)} onChange={(next) => set(draft.agents.with(at, next))} />
            <button
              className="wide"
              onClick={() => {
                set(draft.agents.filter((_, n) => n !== at));
                setOpen(-1);
              }}
            >
              Remove this agent
            </button>
          </Fold>
        ))}
      </section>
      <button
        onClick={() => {
          set([...draft.agents, NEW]);
          setOpen(draft.agents.length);
        }}
      >
        Add an agent
      </button>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

export function AgentsPage({ agents, run, onAgents }: { agents: Agent[]; run: Run; onAgents: () => Promise<void> }) {
  const [config, setConfig] = useState<Config | null>(null);
  const [connections, setConnections] = useState<Connection[]>([]);
  const [keys, setKeys] = useState<string[]>([]);
  useEffect(() => {
    void quietly(run, async () => {
      setConnections((await api.connections()).connections);
      setKeys(await api.agentKeys());
      setConfig(await api.config());
    });
  }, [run]);
  return (
    <div className="page">
      <header>
        <h1>Agents</h1>
        <p>One added here can be chosen everywhere: in chats, teams, Who does what, Tests, Schedule and Watch.</p>
      </header>
      {config && (
        <Form
          config={config}
          agents={agents}
          connections={connections}
          keys={keys}
          onKey={(id, key) => run(async () => setKeys(await api.setAgentKey(id, key)))}
          onEyes={() =>
            run(async () => {
              await api.setUpEyes();
              await onAgents();
            })
          }
          onSave={(next) =>
            run(async () => {
              setConfig(saved(await api.setConfig({ ...(await api.config()), agents: next.agents })));
              setKeys(await api.agentKeys());
              await onAgents();
            })
          }
        />
      )}
    </div>
  );
}
