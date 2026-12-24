import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { Field, Fold, SaveBar, Text } from '../ui/Fields';
import { folderName } from '../core/state';
import type { Agent, AgentConfig, Config } from '../core/types';
import { type Run, useDraft } from '../ui/useDraft';

const KINDS: Record<AgentConfig['kind'], { label: string; program: string }> = {
  claude_cli: { label: 'Claude Code', program: 'claude' },
  codex_app_server: { label: 'Codex', program: 'codex' },
  local: { label: 'On this Mac', program: 'mlx_lm.server' },
};

const NEW: AgentConfig = {
  id: '',
  name: '',
  kind: 'claude_cli',
  program: 'claude',
  about: '',
  model: null,
  context: 32768,
  thinking: false,
};

function Fields({ agent, onChange }: { agent: AgentConfig; onChange: (agent: AgentConfig) => void }) {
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
          placeholder={agent.kind === 'local' ? 'Name on Hugging Face, or a folder' : 'Its own default'}
          onChange={(e) => onChange({ ...agent, model: e.target.value || null })}
        />
      </Field>
      <Field label="Program">
        <input value={agent.program} onChange={(e) => onChange({ ...agent, program: e.target.value })} />
      </Field>
      <Field label="Good for (an agent in charge picks its helpers by this)" wide>
        <Text value={agent.about} onChange={(about) => onChange({ ...agent, about })} />
      </Field>
      {agent.kind === 'local' && (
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
          <Field label="Think first">
            <select value={String(agent.thinking)} onChange={(e) => onChange({ ...agent, thinking: e.target.value === 'true' })}>
              <option value="false">No, faster</option>
              <option value="true">Yes, better and several times slower</option>
            </select>
          </Field>
        </>
      )}
    </>
  );
}

function Form({ config, agents, onSave }: { config: Config; agents: Agent[]; onSave: (config: Config) => void }) {
  const { draft, setDraft, changed, undo } = useDraft(config);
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
                {KINDS[agent.kind].label}
                {agent.model && ` · ${folderName(agent.model)}`}
                {agent.about && ` · ${agent.about}`}
              </>
            }
            open={open === at}
            onToggle={() => setOpen(open === at ? -1 : at)}
          >
            <Fields agent={agent} onChange={(next) => set(draft.agents.with(at, next))} />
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
  useEffect(() => {
    void run(async () => setConfig(await api.config()));
  }, [run]);
  return (
    <div className="page">
      <header>
        <h1>Agents</h1>
        <p>One added here can be chosen everywhere: in chats, as a helper, in Who does what, Exercises and Schedule.</p>
      </header>
      {config && (
        <Form
          config={config}
          agents={agents}
          onSave={(next) =>
            run(async () => {
              setConfig(await api.setConfig(next));
              await onAgents();
            })
          }
        />
      )}
    </div>
  );
}
