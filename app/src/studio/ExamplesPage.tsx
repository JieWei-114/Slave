import { useState } from 'react';
import { api } from '../core/bridge';
import { when } from '../core/state';
import { Field, Fold, NumberBox, Text } from '../ui/Fields';
import type { Run } from '../ui/useDraft';
import { Bar } from './Bar';
import { Drop } from '../ui/Drop';
import type { ExampleSet, StudioState } from './types';
import { useStudio } from './useStudio';

const FORMS = {
  questions: '{"question": "Who wrote Hamlet?", "answers": ["Shakespeare"], "facts": "optional: what a search would find"}',
  examples: '{"prompt": "…", "completion": "…"}   or   {"messages": […]}   or   {"text": "…"}',
};

function FromFile({ run }: { run: Run }) {
  const [kind, setKind] = useState<ExampleSet['kind']>('questions');
  return (
    <section className="card form">
      <h2 className="wide">From a file</h2>
      <Field label="It holds">
        <select value={kind} onChange={(e) => setKind(e.target.value as ExampleSet['kind'])}>
          <option value="questions">Questions with their right answers</option>
          <option value="examples">Examples to learn from</option>
        </select>
      </Field>
      <label className="field">
        <span>The file (JSONL: one of these a line)</span>
        <input
          type="file"
          accept=".jsonl,.json,.txt"
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = '';
            if (file)
              void run(async () =>
                api.studioDo({ do: 'import', name: file.name.replace(/\.\w+$/, ''), kind, text: await file.text() }),
              );
          }}
        />
      </label>
      <p className="wide">
        <code>{FORMS[kind]}</code>
      </p>
    </section>
  );
}

function FromModel({ state, run }: { state: StudioState; run: Run }) {
  const [how, setHow] = useState<'sort' | 'write'>('sort');
  const questions = state.sets.filter((s) => s.kind === 'questions');
  const [model, setModel] = useState('');
  const [set, setSet] = useState('');
  const [name, setName] = useState('');
  const [o, setO] = useState({ prompt: 'Answer in a few words.', tries: 5, need: 0.6, share: 0.5, heat: 0.7, phrase: "I don't know.", most: 64, seed: 0 });
  const change = (c: Partial<typeof o>) => setO({ ...o, ...c });
  const number = (label: string, key: 'tries' | 'need' | 'share' | 'heat' | 'most' | 'seed') => (
    <Field label={label}>
      <NumberBox value={o[key]} onChange={(v) => change({ [key]: v ?? 0 })} />
    </Field>
  );
  const options = how === 'sort' ? o : { prompt: o.prompt, heat: 0, most: Math.max(o.most, 256), seed: o.seed };
  return (
    <section className="card form">
      <h2 className="wide">From questions, by a model</h2>
      <Field label="Make" wide>
        <select value={how} onChange={(e) => setHow(e.target.value as typeof how)}>
          <option value="sort">Examples of saying &quot;I don&apos;t know&quot; where the model does not know</option>
          <option value="write">A teacher&apos;s answers, for a smaller model to learn from</option>
        </select>
      </Field>
      <p className="wide">
        {how === 'sort'
          ? 'The model that will be trained answers each question several times. What it mostly gets right stays its answer; what it never gets right becomes "I don’t know". The rest, where it guesses, is left out. So it learns where its own knowledge ends.'
          : 'The teacher answers each question. Only right answers are kept.'}
      </p>
      <Field label={how === 'sort' ? 'The model that will be trained' : 'The teacher'}>
        <select value={model} onChange={(e) => setModel(e.target.value)}>
          <option value="">Pick…</option>
          {state.models.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}
            </option>
          ))}
        </select>
      </Field>
      <Field label="Questions">
        <select value={set} onChange={(e) => setSet(e.target.value)}>
          <option value="">{questions.length ? 'Pick…' : 'Add some from a file first'}</option>
          {questions.map((q) => (
            <option key={q.id} value={q.id}>
              {q.name} ({q.count.toLocaleString()})
            </option>
          ))}
        </select>
      </Field>
      <Field label="Name of the new set" wide>
        <input value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      <details className="wide">
        <summary>All settings</summary>
        <div className="form">
          <Field label="What it is told before each question" wide>
            <Text value={o.prompt} onChange={(prompt) => change({ prompt })} />
          </Field>
          {how === 'sort' && (
            <>
              {number('Times it answers each', 'tries')}
              {number('It knows it if this share is right', 'need')}
              {number('Share of "I don’t know" among the examples', 'share')}
              {number('How freely it answers (temperature)', 'heat')}
              <Field label="What it says when it does not know">
                <input value={o.phrase} onChange={(e) => change({ phrase: e.target.value })} />
              </Field>
            </>
          )}
          {number('Longest answer, in tokens', 'most')}
          {number('Seed', 'seed')}
        </div>
      </details>
      <footer>
        <button
          className="primary"
          disabled={!state.ready || !!state.job || !model || !set || !name.trim()}
          onClick={() =>
            run(async () => {
              await api.studioDo({ do: how, model, set, name, options });
              setName('');
            })
          }
        >
          Make them
        </button>
      </footer>
    </section>
  );
}

export function ExamplesPage({ beat, run }: { beat: number; run: Run }) {
  const state = useStudio(beat, run);
  const [open, setOpen] = useState('');
  if (!state) return <div className="page" />;
  return (
    <div className="page">
      <header>
        <h1>Training data</h1>
        <p>
          What models learn from, and the questions they are compared with. Never use the same questions for both: a model that has seen
          them remembers the answers, and the comparison says nothing.
        </p>
      </header>
      <Bar state={state} run={run} />
      <FromFile run={run} />
      <FromModel state={state} run={run} />
      {state.sets.length > 0 && (
        <section className="card folds">
          {state.sets.toReversed().map((set) => (
            <Fold
              key={set.id}
              name={set.name}
              about={`${set.count.toLocaleString()} ${set.kind}${set.held ? `, and ${set.held} held back to check with` : ''} · ${when(set.at)}`}
              open={open === set.id}
              onToggle={() => setOpen(open === set.id ? '' : set.id)}
            >
              <p className="wide">Made {set.about}.</p>
              <div className="wide actions">
                <Drop what="it and its results" disabled={!!state.job} onDrop={() => run(() => api.studioDo({ do: 'remove', what: 'set', id: set.id }))} />
              </div>
            </Fold>
          ))}
        </section>
      )}
    </div>
  );
}
