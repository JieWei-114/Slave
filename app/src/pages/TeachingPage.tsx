import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { diffWords, when } from '../core/state';
import type { Agent, AgentConfig, Exercise, Lesson, Lessons } from '../core/types';
import { Field, Fold, Text } from '../ui/Fields';
import { Toggles } from '../ui/Pick';
import { type Run, quietly } from '../ui/useDraft';

const STAGES: Record<Lesson['state'], string> = {
  open: 'Waits for you',
  taken: 'In use',
  back: 'Taken back',
  dropped: 'Dropped',
};

function Propose({ agents, run }: { agents: AgentConfig[]; run: Run }) {
  const [agent, setAgent] = useState('');
  const [role, setRole] = useState('');
  const [why, setWhy] = useState('');
  const now = agents.find((a) => a.id === agent);
  return (
    <section className="card form">
      <Field label="Agent">
        <select
          value={agent}
          onChange={(e) => {
            setAgent(e.target.value);
            setRole(agents.find((a) => a.id === e.target.value)?.role ?? '');
          }}
        >
          <option value="">Pick an agent…</option>
          {agents.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </select>
      </Field>
      {now && (
        <>
          <Field label="Its role as it should be" wide>
            <Text value={role} rows={4} placeholder="What it is, how it works, what it never does." onChange={setRole} />
          </Field>
          <Field label="Why" wide>
            <Text value={why} placeholder="What went wrong, or could be better" onChange={setWhy} />
          </Field>
          <footer>
            <button
              className="primary"
              disabled={role.trim() === now.role}
              onClick={() =>
                run(async () => {
                  await api.propose(agent, role, why);
                  setAgent('');
                  setWhy('');
                })
              }
            >
              Propose
            </button>
          </footer>
        </>
      )}
    </section>
  );
}

function Tries({ lesson, exercises }: { lesson: Lesson; exercises: Exercise[] }) {
  const ids = [...new Set(lesson.tries.map((t) => t.exercise))];
  const count = (id: string, side: 'before' | 'after') => {
    const own = lesson.tries.filter((t) => t.exercise === id && t.before !== 'error' && t.after !== 'error');
    return `${own.filter((t) => t[side] === 'passed').length} of ${own.length}`;
  };
  return (
    <div className="wide">
      <table className="marks">
        <thead>
          <tr>
            <th>Test</th>
            <th>As it is</th>
            <th>With the change</th>
          </tr>
        </thead>
        <tbody>
          {ids.map((id) => (
            <tr key={id}>
              <td>{exercises.find((e) => e.id === id)?.name ?? id}</td>
              <td>{count(id, 'before')}</td>
              <td>{count(id, 'after')}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function One({ lesson, exercises, all, run }: { lesson: Lesson; exercises: Exercise[]; all: Lessons; run: Run }) {
  const [text, setText] = useState(lesson.after);
  const [chosen, setChosen] = useState<string[]>([]);
  const [rounds, setRounds] = useState(3);
  const [removing, setRemoving] = useState(false);
  const testing = all.testing === lesson.id;
  const open = lesson.state === 'open';
  return (
    <>
      {lesson.why && <p className="wide pre">{lesson.why}</p>}
      <pre className="wide diff">
        {diffWords(lesson.before, lesson.after).map((line, n) => (
          <div key={n} className={line.kind}>
            {line.text || ' '}
          </div>
        ))}
      </pre>
      {open && !testing && (
        <details className="wide">
          <summary>Change the wording</summary>
          <Text aria-label="What it is told, with the change" value={text} onChange={setText} />
          <button disabled={text.trim() === lesson.after} onClick={() => run(() => api.editLesson(lesson.id, text))}>
            Keep this wording
          </button>
        </details>
      )}
      {lesson.problem && <p className="wide wrong">{lesson.problem}</p>}
      {lesson.tries.length > 0 && <Tries lesson={lesson} exercises={exercises} />}
      {open && !testing && (
        <>
          <Toggles label="Try it on these tests" all={exercises} chosen={chosen} onChange={setChosen} />
          <Field label="Rounds (more tell luck from skill)">
            <input type="number" min={1} max={10} value={rounds || ''} onChange={(e) => setRounds(Math.round(Number(e.target.value)))} />
          </Field>
        </>
      )}
      <div className="wide actions">
        {testing && all.running && (
          <button className="stop" onClick={() => run(api.stopExam)}>
            Stop ({all.running.done} of {all.running.total} done)
          </button>
        )}
        {open && !testing && (
          <>
            <button
              className={lesson.verdict ? 'primary' : ''}
              disabled={!chosen.length || !!all.running}
              title={all.running ? 'Agents are at their tests' : 'Each test is done twice a round: as it is, and with the change'}
              onClick={() => run(() => api.testLesson(lesson.id, chosen, rounds))}
            >
              Test{chosen.length ? ` (${chosen.length * rounds * 2} runs)` : ''}
            </button>
            <button className={lesson.verdict ? '' : 'primary'} disabled={!!lesson.verdict} onClick={() => run(() => api.takeLesson(lesson.id))}>
              Take it over
            </button>
            <button
              onBlur={() => setRemoving(false)}
              onClick={() => (removing ? void run(() => api.dropLesson(lesson.id)) : setRemoving(true))}
            >
              {removing ? 'Drop it for good?' : 'Drop'}
            </button>
          </>
        )}
        {lesson.state === 'taken' && <button onClick={() => run(() => api.takeBackLesson(lesson.id))}>Take it back</button>}
      </div>
      {open && lesson.verdict && <p className="wide">Cannot be taken over yet: {lesson.verdict}.</p>}
    </>
  );
}

export function TeachingPage({ agents, beat, run }: { agents: Agent[]; beat: number; run: Run }) {
  const [all, setAll] = useState<Lessons | null>(null);
  const [exercises, setExercises] = useState<Exercise[]>([]);
  const [configs, setConfigs] = useState<AgentConfig[]>([]);
  const [open, setOpen] = useState('');
  useEffect(() => {
    void quietly(run, async () => {
      setAll(await api.lessons());
      setExercises((await api.exam()).exercises);
      setConfigs((await api.config()).agents);
    });
  }, [beat, run]);
  if (!all) return null;
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  return (
    <div className="page">
      <header>
        <h1>Improve</h1>
        <p>
          Change what an agent is told, and see whether it helps: the agent as it is and the one with the change do the
          same tests side by side. The model behind it stays the same. It is taken over only if it passes more, and none less often. Agents can propose changes
          too, if you let them.
        </p>
      </header>
      <Propose agents={configs} run={run} />
      {all.lessons.length > 0 && (
        <section className="card folds">
          {all.lessons.toReversed().map((lesson) => (
            <Fold
              key={lesson.id}
              name={name(lesson.agent)}
              about={
                <>
                  {all.testing === lesson.id ? 'Being tested' : STAGES[lesson.state]} · {lesson.by ? 'its own idea' : 'yours'} ·{' '}
                  {when(lesson.at)}
                  {lesson.why && ` · ${lesson.why}`}
                </>
              }
              open={open === lesson.id}
              onToggle={() => setOpen(open === lesson.id ? '' : lesson.id)}
            >
              <One key={lesson.after} lesson={lesson} exercises={exercises} all={all} run={run} />
            </Fold>
          ))}
        </section>
      )}
    </div>
  );
}
