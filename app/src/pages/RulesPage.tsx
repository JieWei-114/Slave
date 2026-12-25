import { Remove, SaveBar, Table } from '../ui/Fields';
import type { Agent, Rule } from '../core/types';
import { useDraft } from '../ui/useDraft';

interface Props {
  rules: Rule[];
  agents: Agent[];
  onSave: (rules: Rule[]) => Promise<unknown>;
}

/** Who does which work. Slave keeps to it whenever a chat has these agents as helpers. */
export function RulesPage({ rules, agents, onSave }: Props) {
  const { draft, setDraft, changed, undo } = useDraft('rules', rules);
  const edit = (at: number, rule: Rule) => setDraft(draft.with(at, rule));

  const pick = (label: string, value: string, set: (id: string) => void, none?: string, not?: string) => (
    <select aria-label={label} value={value} onChange={(e) => set(e.target.value)}>
      {none && <option value="">{none}</option>}
      {agents.map((a) => (
        <option key={a.id} value={a.id} disabled={a.id === not}>
          {a.name}
        </option>
      ))}
    </select>
  );

  return (
    <div className="page">
      <header>
        <h1>Who does what</h1>
        <p>
          For chats with helpers. Each part of the work goes to the first agent, to the next one if that fails, and
          then to the one that checks it. If it finds faults, the work goes back once.
        </p>
      </header>
      <Table
        columns="minmax(0, 1.7fr) repeat(3, minmax(0, 1fr))"
        names={['Work', 'First', 'If it fails', 'Checked by']}
      >
      {draft.map((rule, at) => {
        const [first = '', next = ''] = rule.agents;
        return (
          <div key={at}>
              <input
                aria-label="Work"
                value={rule.work}
                maxLength={100}
                placeholder="Writing tests"
                onChange={(e) => edit(at, { ...rule, work: e.target.value })}
              />
            {pick('First', first, (id) =>
              edit(at, {
                ...rule,
                agents: [id, ...rule.agents.slice(1).filter((a) => a !== id)],
                check: rule.check === id ? null : rule.check,
              }),
            )}
            {pick('If it fails', next, (id) => edit(at, { ...rule, agents: id ? [first, id] : [first] }), 'Nobody', first)}
            {pick('Checked by', rule.check ?? '', (id) => edit(at, { ...rule, check: id || null }), 'Nobody', first)}
            <Remove what={rule.work || 'this kind of work'} onClick={() => setDraft(draft.filter((_, n) => n !== at))} />
          </div>
        );
      })}
      </Table>
      <button
        disabled={!agents[0]}
        onClick={() => setDraft([...draft, { work: '', agents: [agents[0]!.id], check: null }])}
      >
        Add a kind of work
      </button>
      <SaveBar changed={changed} onUndo={undo} onSave={() => void onSave(draft)} />
    </div>
  );
}
