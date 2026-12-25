import { useEffect, useState } from 'react';
import { api, pickFolder } from '../core/bridge';
import { Field, Text } from '../ui/Fields';
import { home, score, tokens } from '../core/state';
import type { Agent, Attempt, Exam, Exercise, Rule } from '../core/types';
import { Drop } from '../ui/Drop';
import { type Run, quietly } from '../ui/useDraft';

const MARKS = { passed: 'Passed', failed: 'Failed', error: 'Could not be tried' };
const seconds = (ms: number) => `${Math.round(ms / 1000)}s`;

function Cell({ attempts }: { attempts: Attempt[] }) {
  const s = score(attempts);
  if (!attempts.length) return <td className="none">–</td>;
  const kind = !s.tried ? 'none' : s.passed === s.tried ? 'good' : s.passed ? 'mixed' : 'bad';
  return (
    <td className={kind}>
      <b>{s.tried ? `${s.passed} of ${s.tried}` : 'Error'}</b>
      {s.tried > 0 && (
        <small title="On average: time, and tokens new / again / written">
          {seconds(s.ms)} · {tokens(s.spent.fresh)} / {tokens(s.spent.cached)} / {tokens(s.spent.written)}
        </small>
      )}
    </td>
  );
}

const EMPTY: Exercise = {
  id: '',
  work: '',
  name: '',
  task: '',
  folder: '',
  at: '',
  files: {},
  hidden: [],
  tests: {},
  check: { kind: 'command', command: '' },
};

function Editor({ exercise, works, onSave, onClose }: {
  exercise: Exercise;
  works: string[];
  onSave: (exercise: Exercise) => void;
  onClose: () => void;
}) {
  const [e, setE] = useState(exercise);
  const own = Object.keys(e.files).length > 0;
  return (
    <div className="card form">
      <Field label="Name">
        <input value={e.name} onChange={(x) => setE({ ...e, name: x.target.value })} />
      </Field>
      <Field label="Work">
        <input list="works" value={e.work} onChange={(x) => setE({ ...e, work: x.target.value })} />
        <datalist id="works">
          {works.map((w) => (
            <option key={w} value={w} />
          ))}
        </datalist>
      </Field>
      <Field label="Task" wide>
        <Text value={e.task} onChange={(task) => setE({ ...e, task })} />
      </Field>
      {own ? (
        <p className="wide">Its files come with it: {Object.keys(e.files).join(', ')}</p>
      ) : (
        <>
          <Field label="Folder (the agent gets a copy)">
            <select
              value={e.folder}
              title={e.folder}
              onChange={async (x) => {
                const folder = x.target.value === 'other' ? await pickFolder() : x.target.value;
                if (folder) setE({ ...e, folder });
              }}
            >
              <option value={e.folder}>{e.folder ? home(e.folder) : 'Pick…'}</option>
              <option value="other">{e.folder ? 'Another…' : 'Choose a folder…'}</option>
            </select>
          </Field>
          <Field label="As of commit or branch">
            <input value={e.at} placeholder="As it is now" onChange={(x) => setE({ ...e, at: x.target.value })} />
          </Field>
          <Field label="Files the agent does not see, such as the tests">
            <input
              value={e.hidden.join(', ')}
              placeholder="None"
              onChange={(x) => setE({ ...e, hidden: x.target.value ? x.target.value.split(/,\s*/) : [] })}
            />
          </Field>
        </>
      )}
      <Field label="It is right when">
        <select
          value={e.check.kind}
          onChange={(x) =>
            setE({
              ...e,
              check: x.target.value === 'answer' ? { kind: 'answer', pattern: '' } : { kind: 'command', command: '' },
            })
          }
        >
          <option value="command">this command ends well</option>
          <option value="answer">its answer matches</option>
        </select>
      </Field>
      <Field label={e.check.kind === 'command' ? 'Command (no network, 60 seconds)' : 'Pattern (regular expression)'}>
        <input
          className="mono"
          value={e.check.kind === 'command' ? e.check.command : e.check.pattern}
          placeholder={e.check.kind === 'command' ? 'node --test' : ''}
          onChange={(x) =>
            setE({
              ...e,
              check:
                e.check.kind === 'command'
                  ? { kind: 'command', command: x.target.value }
                  : { kind: 'answer', pattern: x.target.value },
            })
          }
        />
      </Field>
      <footer>
        <button onClick={onClose}>Cancel</button>
        <button className="primary" onClick={() => onSave(e)}>
          Save
        </button>
      </footer>
    </div>
  );
}

export function ExercisesPage({ agents, rules, beat, run }: {
  agents: Agent[];
  rules: Rule[];
  beat: number;
  run: Run;
}) {
  const [exam, setExam] = useState<Exam | null>(null);
  const [takers, setTakers] = useState<string[]>([]);
  const [chosen, setChosen] = useState<string[] | null>(null);
  const [open, setOpen] = useState('');
  const [editing, setEditing] = useState<Exercise | null>(null);
  useEffect(() => {
    void quietly(run, async () => setExam(await api.exam()));
  }, [beat, run]);
  if (!exam) return null;

  const { exercises, attempts, running } = exam;
  const picked = chosen ?? exercises.map((e) => e.id);
  const shown = agents.filter((a) => takers.includes(a.id) || attempts.some((t) => t.agent === a.id));
  const works = [...new Set(exercises.map((e) => e.work))];
  const toggle = (list: string[], id: string) => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);
  const count = picked.length * takers.length;
  const save = (next: Exercise[]) =>
    run(async () => {
      const kept = await api.setExercises(next);
      setExam({ ...(await api.exam()), exercises: kept });
      setEditing(null);
      setChosen(null);
    });

  return (
    <div className="page">
      <header>
        <h1>Tests</h1>
        <p>
          Shows which agent is good at which work; nothing about the agents changes. Each works in a fresh copy of the
          files, off the network, and Slave checks the result. It uses your plans like any other work.
        </p>
      </header>
      <section className="card">
        <div className="toggles run">
          <span>Try with</span>
          {agents.map((a) => (
            <button
              key={a.id}
              aria-pressed={takers.includes(a.id)}
              disabled={!a.installed || running !== null}
              title={a.installed ? '' : 'Its program is not installed'}
              onClick={() => setTakers(toggle(takers, a.id))}
            >
              {a.installed ? a.name : `${a.name}: not installed`}
            </button>
          ))}
          {running ? (
            <button className="stop" onClick={() => run(api.stopExam)}>
              Stop ({running.done} of {running.total} done)
            </button>
          ) : (
            <button className="primary" disabled={!count} onClick={() => run(() => api.startExam(picked, takers))}>
              {count ? `Run ${count}` : 'Run'}
            </button>
          )}
        </div>
      </section>
      {editing && (
        <Editor
          key={editing.id}
          exercise={editing}
          works={[...new Set([...rules.map((r) => r.work), ...works])]}
          onClose={() => setEditing(null)}
          onSave={(e) =>
            void save(e.id ? exercises.map((old) => (old.id === e.id ? e : old)) : [...exercises, e])
          }
        />
      )}
      <div className="wide">
        <table className="marks">
          <thead>
            <tr>
              <th>Work and test</th>
              {shown.map((a) => (
                <th key={a.id}>{a.name}</th>
              ))}
            </tr>
          </thead>
          {works.map((work) => {
            const own = exercises.filter((e) => e.work === work);
            const of = (agent: string, ids: string[]) =>
              attempts.filter((t) => t.agent === agent && ids.includes(t.exercise));
            return (
              <tbody key={work}>
                <tr className="work">
                  <th>{work}</th>
                  {shown.map((a) => (
                    <Cell key={a.id} attempts={of(a.id, own.map((e) => e.id))} />
                  ))}
                </tr>
                {own.map((e) => (
                  <tr key={e.id}>
                    <td>
                      <div className="tick">
                        <input
                          type="checkbox"
                          aria-label={`Include ${e.name}`}
                          checked={picked.includes(e.id)}
                          disabled={running !== null}
                          onChange={() => setChosen(toggle(picked, e.id))}
                        />
                        <button className="ghost" aria-expanded={open === e.id} onClick={() => setOpen(open === e.id ? '' : e.id)}>
                          {e.name}
                        </button>
                      </div>
                    </td>
                    {shown.map((a) => (
                      <Cell key={a.id} attempts={of(a.id, [e.id])} />
                    ))}
                  </tr>
                ))}
              </tbody>
            );
          })}
        </table>
      </div>
      <button disabled={running !== null} onClick={() => setEditing(EMPTY)}>
        Add an exercise
      </button>
      {exercises
        .filter((e) => e.id === open)
        .map((e) => (
          <section key={e.id} className="card">
            <h2>
              {e.name}
              <span className="tabs">
                <button disabled={running !== null} title="Its marks so far are dropped when it changes" onClick={() => setEditing(e)}>
                  Edit
                </button>
                <Drop what="it and its marks" disabled={running !== null} onDrop={() => void save(exercises.filter((x) => x.id !== e.id))} />
              </span>
            </h2>
            <p className="pre">{e.task}</p>
            {attempts
              .filter((t) => t.exercise === e.id)
              .reverse()
              .map((t) => (
                <details key={`${t.agent} ${t.at}`}>
                  <summary>
                    <b className={t.mark}>{MARKS[t.mark]}</b> {agents.find((a) => a.id === t.agent)?.name ?? t.agent}
                    {t.model && ` (${t.model})`} · {seconds(t.ms)} · {new Date(t.at).toLocaleString()}
                  </summary>
                  {t.detail && <pre>{t.detail}</pre>}
                  {t.answer && <p className="pre">{t.answer}</p>}
                </details>
              ))}
          </section>
        ))}
    </div>
  );
}
