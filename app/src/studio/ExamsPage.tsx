import { useState } from 'react';
import { api } from '../core/bridge';
import { when } from '../core/state';
import { Field, Text } from '../ui/Fields';
import { Toggles } from '../ui/Pick';
import type { Run } from '../ui/useDraft';
import { Bar } from './Bar';
import { Drop } from '../ui/Drop';
import { short } from './shape';
import type { Answer, ModelExam, StudioState } from './types';
import { useStudio } from './useStudio';

const MARKS = { r: 'Right', w: 'Wrong', u: "Said it doesn't know", s: 'Learned from' } as const;

function Sit({ state, run }: { state: StudioState; run: Run }) {
  const questions = state.sets.filter((s) => s.kind === 'questions');
  const [models, setModels] = useState<string[]>([]);
  const [set, setSet] = useState('');
  const [prompt, setPrompt] = useState('Answer in a few words.');
  const [facts, setFacts] = useState(false);
  return (
    <section className="card form">
      <Toggles label="These models" all={state.models} chosen={models} onChange={setModels} />
      <Field label="Questions">
        <select value={set} onChange={(e) => setSet(e.target.value)}>
          <option value="">{questions.length ? 'Pick…' : 'Add some under Training data first'}</option>
          {questions.map((q) => (
            <option key={q.id} value={q.id}>
              {q.name} ({q.count.toLocaleString()})
            </option>
          ))}
        </select>
      </Field>
      <Field label="Told before each question">
        <Text value={prompt} onChange={setPrompt} />
      </Field>
      <label className="tick wide">
        <input type="checkbox" checked={facts} onChange={(e) => setFacts(e.target.checked)} />
        Give it the facts that come with each question, as if it had looked them up
      </label>
      <footer>
        <button
          className="primary"
          disabled={!state.ready || !!state.job || !models.length || !set}
          onClick={() => run(() => api.studioDo({ do: 'exam', models, set, prompt, with_facts: facts }))}
        >
          Examine
        </button>
      </footer>
    </section>
  );
}

function Answers({ exam, run }: { exam: ModelExam; run: Run }) {
  const [all, setAll] = useState<Answer[] | null>(null);
  const [mark, setMark] = useState<Answer['mark']>('w');
  const shown = all?.filter((a) => a.mark === mark).slice(0, 100);
  return (
    <details onToggle={(e) => e.currentTarget.open && !all && run(async () => setAll(await api.studioAnswers(exam.id)))}>
      <summary>What it answered</summary>
      {all && (
        <>
          <div className="toggles">
            {(Object.keys(MARKS) as Answer['mark'][]).filter((m) => m !== 's' || exam.seen).map((m) => (
              <button key={m} aria-pressed={mark === m} onClick={() => setMark(m)}>
                {MARKS[m]} ({all.filter((a) => a.mark === m).length})
              </button>
            ))}
          </div>
          <table className="answers">
            <thead>
              <tr>
                <th>Question</th>
                <th>It said</th>
                <th>Right is</th>
              </tr>
            </thead>
            <tbody>
              {shown!.map((a, n) => (
                <tr key={n}>
                  <td>{a.question}</td>
                  <td>{a.told}</td>
                  <td>{a.right}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      )}
    </details>
  );
}

function Result({ exam, name, run }: { exam: ModelExam; name: string; run: Run }) {
  const total = exam.right + exam.wrong + exam.unknown || 1;
  return (
    <div className="result">
      <div className="line">
        <b>{name}</b>
        <small>{when(exam.at)}</small>
      </div>
      <div className="score" role="img" aria-label={`${exam.right} right, ${exam.unknown} said it does not know, ${exam.wrong} wrong`}>
        <i className="right" style={{ flexGrow: exam.right }} />
        <i className="unknown" style={{ flexGrow: exam.unknown }} />
        <i className="bad" style={{ flexGrow: exam.wrong }} />
      </div>
      <p className="map-legend">
        <span>
          <i className="right" /> {exam.right} right
        </span>
        <span>
          <i className="unknown" /> {exam.unknown} said it doesn&apos;t know
        </span>
        <span>
          <i className="bad" /> {exam.wrong} wrong
        </span>
        <span>{short((exam.right - exam.wrong) / total)} points a question</span>
      </p>
      {exam.doubtful > 0 && <small>Where the question holds its own answer, repeating it counts as right: {exam.doubtful} of these.</small>}
      {!!exam.seen && <p>It learned from {exam.seen.toLocaleString()} of the questions; these are left out.</p>}
      <Answers exam={exam} run={run} />
      <div className="actions">
        <Drop what="this result" onDrop={() => run(() => api.studioDo({ do: 'remove', what: 'exam', id: exam.id }))} />
      </div>
    </div>
  );
}

export function ExamsPage({ beat, run }: { beat: number; run: Run }) {
  const state = useStudio(beat, run);
  if (!state) return <div className="page" />;
  const name = (id: string) => state.models.find((m) => m.id === id)?.name ?? 'A removed model';
  // side by side only what was asked in the same way
  const alike = new Map<string, ModelExam[]>();
  for (const e of state.exams.toReversed()) {
    const key = JSON.stringify([e.set, e.prompt, e.with_facts]);
    alike.set(key, [...(alike.get(key) ?? []), e]);
  }
  return (
    <div className="page">
      <header>
        <h1>Compare</h1>
        <p>
          The same questions to several models. A right answer is one point, a wrong one takes one away, and &quot;I don&apos;t know&quot; is
          none: so guessing does not pay.
        </p>
      </header>
      <Bar state={state} run={run} />
      <Sit state={state} run={run} />
      {[...alike.entries()].map(([key, exams]) => {
        const one = exams[0]!;
        return (
          <section key={key} className="card">
            <h2>{state.sets.find((s) => s.id === one.set)?.name ?? 'Questions'}</h2>
            <p>
              {one.prompt ? `Told: “${one.prompt}”` : 'Told nothing before'}
              {one.with_facts && ' · with the facts'}
            </p>
            {exams.map((exam) => (
              <Result key={exam.id} exam={exam} name={name(exam.model)} run={run} />
            ))}
          </section>
        );
      })}
    </div>
  );
}
