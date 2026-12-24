import { useEffect, useState } from 'react';
import { api, pickFolder } from '../core/bridge';
import { Field, Fold, SaveBar, Text } from '../ui/Fields';
import { folderName } from '../core/state';
import type { Agent, Chat, Plan } from '../core/types';
import { type Run, useDraft } from '../ui/useDraft';

const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const WEEK = [1, 2, 3, 4, 5, 6, 0];

/** The days in as few words as they take. */
function daysOf(days: number[]) {
  const key = [...days].sort().join('');
  if (key === '0123456') return 'Every day';
  if (key === '12345') return 'Weekdays';
  return WEEK.filter((d) => days.includes(d)).map((d) => DAYS[d]).join(', ') || 'No day';
}

function PlanFields({ plan, agents, folders, onChange }: {
  plan: Plan;
  agents: Agent[];
  folders: string[];
  onChange: (plan: Plan) => void;
}) {
  const all = folders.includes(plan.project) || !plan.project ? folders : [plan.project, ...folders];
  return (
    <>
      <Field label="Name">
        <input value={plan.name} placeholder="Morning review" onChange={(e) => onChange({ ...plan, name: e.target.value })} />
      </Field>
      <Field label="Time">
        <input type="time" value={plan.time} onChange={(e) => onChange({ ...plan, time: e.target.value })} />
      </Field>
      <Field label="Agent">
        <select value={plan.agent} onChange={(e) => onChange({ ...plan, agent: e.target.value })}>
          {agents.map((a) => (
            <option key={a.id} value={a.id} disabled={!a.installed}>
              {a.name}
            </option>
          ))}
        </select>
      </Field>
      <Field label="Folder">
        <select
          value={plan.project}
          title={plan.project}
          onChange={async (e) => {
            const project = e.target.value || (await pickFolder());
            if (project) onChange({ ...plan, project });
          }}
        >
          {!plan.project && <option value="">Pick…</option>}
          {all.map((f) => (
            <option key={f} value={f}>
              {folderName(f)}
            </option>
          ))}
          {plan.project && <option value="">Another…</option>}
        </select>
      </Field>
      <div className="field wide">
        <span>Days</span>
        <div className="toggles" role="group" aria-label="Days">
          {WEEK.map((d) => (
            <button
              key={d}
              aria-pressed={plan.days.includes(d)}
              onClick={() =>
                onChange({
                  ...plan,
                  days: plan.days.includes(d) ? plan.days.filter((x) => x !== d) : [...plan.days, d].sort(),
                })
              }
            >
              {DAYS[d]}
            </button>
          ))}
        </div>
      </div>
      <Field label="What to do" wide>
        <Text
          value={plan.text}
          placeholder="Look at yesterday's changes and list what could break."
          onChange={(text) => onChange({ ...plan, text })}
        />
      </Field>
    </>
  );
}

function Form({ plans, agents, folders, onSave }: {
  plans: Plan[];
  agents: Agent[];
  folders: string[];
  onSave: (plans: Plan[]) => void;
}) {
  const { draft, setDraft, changed, undo } = useDraft(plans);
  const [open, setOpen] = useState(-1);
  const first = agents.find((a) => a.installed);
  const added = (agent: string): Plan => ({
    id: '',
    name: '',
    agent,
    project: folders[0] ?? '',
    text: '',
    time: '09:00',
    days: [1, 2, 3, 4, 5],
    on: true,
  });
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  return (
    <>
      {draft.length > 0 && (
        <section className="card folds">
          {draft.map((plan, at) => (
            <Fold
              key={plan.id || `new ${at}`}
              before={
                <input
                  type="checkbox"
                  aria-label={`${plan.name || 'This plan'} is on`}
                  title="On or off"
                  checked={plan.on}
                  onChange={(e) => setDraft(draft.with(at, { ...plan, on: e.target.checked }))}
                />
              }
              name={plan.name || 'New work'}
              about={
                <>
                  {plan.error && (
                    <em>
                      Did not begin on {plan.last}: {plan.error} ·{' '}
                    </em>
                  )}
                  {plan.time} · {daysOf(plan.days)} · {name(plan.agent)}
                  {plan.project && ` · ${folderName(plan.project)}`}
                </>
              }
              open={open === at}
              onToggle={() => setOpen(open === at ? -1 : at)}
            >
              <PlanFields plan={plan} agents={agents} folders={folders} onChange={(next) => setDraft(draft.with(at, next))} />
              <button
                className="wide"
                onClick={() => {
                  setDraft(draft.filter((_, n) => n !== at));
                  setOpen(-1);
                }}
              >
                Remove this work
              </button>
            </Fold>
          ))}
        </section>
      )}
      <button
        disabled={!first}
        onClick={() => {
          if (!first) return;
          setDraft([...draft, added(first.id)]);
          setOpen(draft.length);
        }}
      >
        Add work
      </button>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

export function SchedulePage({ agents, chats, beat, run }: {
  agents: Agent[];
  chats: Chat[];
  beat: number;
  run: Run;
}) {
  const [plans, setPlans] = useState<Plan[] | null>(null);
  useEffect(() => {
    void run(async () => setPlans(await api.plans()));
  }, [beat, run]);
  const folders = [...new Set(chats.filter((c) => !c.parent).map((c) => c.project))];

  return (
    <div className="page">
      <header>
        <h1>Schedule</h1>
        <p>
          Each begins a new chat at its time. It reads by itself; changes and commands wait there for your yes. Slave
          has to be open. If it was closed, the work begins when you open it that day.
        </p>
      </header>
      {plans && (
        <Form
          plans={plans}
          agents={agents}
          folders={folders}
          onSave={(next) => run(async () => setPlans(await api.setPlans(next)))}
        />
      )}
    </div>
  );
}
