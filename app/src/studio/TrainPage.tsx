import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { size } from '../core/size';
import { when } from '../core/state';
import { Field, Fold, NumberBox } from '../ui/Fields';
import { type Run, quietly } from '../ui/useDraft';
import { Bar } from './Bar';
import { Drop } from '../ui/Drop';
import { Chart } from './Chart';
import { Settings, wrongRules } from './Settings';
import { count, learning, PARTS, planned, short, SPEC, WAYS } from './shape';
import type { Begin, Model, Said, Spec, StudioState, TrainRun } from './types';
import { useStudio } from './useStudio';

/** What is being written, kept while other pages are looked at. */
interface Draft {
  name: string;
  model: string;
  set: string;
  way: string;
  spec: Spec;
  begin: Begin | null;
}
let kept: Draft = { name: '', model: '', set: '', way: 'small', spec: SPEC, begin: null };

/** The next training, filled in: a model that was made smaller learns back from the one it came from. */
export function learnBack(model: Model, from: string, set: string) {
  const teacher = { model: from, soft: 0.9, heat: 1, way: 'forward' as const, layers: [], layer_share: 0 };
  const { rules, lr } = WAYS.whole!;
  kept = { name: `${model.name} learns back`, model: model.id, set, way: 'whole', begin: null, spec: { ...SPEC, rules, lr, only_answers: false, teacher } };
}

function New({ state, draft, onDraft, run }: { state: StudioState; draft: Draft; onDraft: (d: Draft) => void; run: Run }) {
  const set = (change: Partial<Draft>) => onDraft({ ...draft, ...change });
  const { spec } = draft;
  const model = state.models.find((m) => m.id === draft.model);
  const sets = state.sets.filter((s) => s.kind === 'examples');
  const examples = sets.find((s) => s.id === draft.set);
  const busy = !state.ready || !!state.job;
  const wrong = model ? wrongRules(model.about, spec.rules) : '';
  const learns = model ? learning(model.about, planned(model.about, spec.rules)) : 0;
  const found = state.found?.memory ? state.found : null;
  const from = draft.begin && state.runs.find((r) => r.id === draft.begin!.run);
  const go = (test: boolean) =>
    run(async () => {
      await api.studioDo({ do: 'train', name: draft.name, model: draft.model, set: draft.set, spec, begin: draft.begin, test });
      if (!test) set({ name: '', begin: null });
    });
  return (
    <section className="card form">
      <h2 className="wide">Train a model</h2>
      <Field label="Model">
        <select
          value={draft.model}
          onChange={(e) => {
            const next = state.models.find((m) => m.id === e.target.value);
            const way = next && !WAYS[draft.way]?.fits(next.about) ? 'small' : draft.way;
            const teacher = spec.teacher?.model === e.target.value ? null : spec.teacher;
            set({ model: e.target.value, begin: null, way, spec: { ...spec, teacher, ...(way === draft.way ? {} : { rules: WAYS[way]!.rules, lr: WAYS[way]!.lr }) } });
          }}
        >
          <option value="">{state.models.length ? 'Pick…' : 'Get one under Models first'}</option>
          {state.models.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}
            </option>
          ))}
        </select>
      </Field>
      <Field label="Examples">
        <select value={draft.set} onChange={(e) => set({ set: e.target.value })}>
          <option value="">{sets.length ? 'Pick…' : 'Make some under Training data first'}</option>
          {sets.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name} ({s.count.toLocaleString()})
            </option>
          ))}
        </select>
      </Field>
      {from && (
        <p className="wide line">
          <span>
            Begins with what <b>{from.name}</b> had learned at step {draft.begin!.step}.
          </span>
          <button onClick={() => set({ begin: null })}>Begin afresh instead</button>
        </p>
      )}
      <Field label="What learns" wide>
        <select
          value={draft.way}
          onChange={(e) => {
            const way = WAYS[e.target.value];
            set(way ? { way: e.target.value, spec: { ...spec, rules: way.rules, lr: way.lr } } : { way: e.target.value });
          }}
        >
          {Object.entries(WAYS).map(([id, way]) => (
            <option key={id} value={id} disabled={!!model && !way.fits(model.about)}>
              {way.name}
            </option>
          ))}
          <option value="own">As set below</option>
        </select>
      </Field>
      <p className="wide">{WAYS[draft.way]?.about ?? 'Your own rules, under All settings.'}</p>
      <Field label="Steps">
        <NumberBox value={spec.steps} onChange={(v) => set({ spec: { ...spec, steps: Math.round(v ?? 1) } })} />
      </Field>
      <Field label="Learning rate">
        <NumberBox value={spec.lr} onChange={(v) => set({ spec: { ...spec, lr: v ?? 0 } })} />
      </Field>
      <Field label="Examples at a time">
        <NumberBox value={spec.batch} onChange={(v) => set({ spec: { ...spec, batch: Math.round(v ?? 1) } })} />
      </Field>
      <Field label="Name of this run">
        <input value={draft.name} onChange={(e) => set({ name: e.target.value })} />
      </Field>
      {model && (
        <details className="wide">
          <summary>All settings</summary>
          <Settings
            spec={spec}
            model={model}
            models={state.models}
            onChange={(next) => set({ spec: next, way: next.rules === spec.rules ? draft.way : 'own' })}
          />
        </details>
      )}
      <p className="wide" role="status">
        {wrong ? (
          <span className="wrong">{wrong}</span>
        ) : (
          model && (
            <>
              {count(learns)} of {count(model.about.numbers)} numbers learn ({short((learns / model.about.numbers) * 100)}%)
              {examples && ` · sees each example about ${short((spec.steps * spec.batch * spec.gather) / examples.count)} times`}
              {state.free !== null && ` · ${size(state.free)} of memory is free`}
              {found && ` · the try took ${found.memory!.toFixed(1)} GB`}
              {!!found?.plan?.cut && ` · ${found.plan.cut} examples are cut short`}
            </>
          )
        )}
      </p>
      <footer>
        <button disabled={busy || !model || !examples || !!wrong} title="With the longest examples, to see what it takes" onClick={() => go(true)}>
          Try two steps
        </button>
        <button className="primary" disabled={busy || !model || !examples || !!wrong || !draft.name.trim()} onClick={() => go(false)}>
          Start
        </button>
      </footer>
    </section>
  );
}

/** A colour for each layer at each time it was looked at: the darker, the larger. */
function Heat({ title, about, rows }: { title: string; about: string; rows: { step: number; of: Record<string, number> }[] }) {
  if (rows.length < 2) return null;
  const names = [...new Set(rows.flatMap((r) => Object.keys(r.of)))].sort((a, b) => (Number(a) - Number(b) || 0) || a.localeCompare(b));
  // at most as many columns as can be told apart
  const every = Math.ceil(rows.length / 60);
  const called = (name: string) => (/^\d+$/.test(name) ? `Layer ${name}` : (PARTS[name]?.name ?? name));
  const shown = rows.filter((_, n) => n % every === 0);
  const most = Math.max(...shown.flatMap((r) => Object.values(r.of))) || 1;
  return (
    <figure className="chart">
      <figcaption>
        <b>{title}</b>
        <span>{about}</span>
      </figcaption>
      <div className="heat" style={{ gridTemplateColumns: `64px repeat(${shown.length}, minmax(3px, 1fr))` }}>
        {names.map((name) => [
          <span key={name}>{called(name)}</span>,
          ...shown.map((r) => (
            <i
              key={`${name} ${r.step}`}
              title={`${called(name)}, step ${r.step}: ${short(r.of[name] ?? 0)}`}
              style={{ opacity: 0.08 + 0.92 * Math.sqrt((r.of[name] ?? 0) / most) }}
            />
          )),
        ])}
      </div>
    </figure>
  );
}

function One({ one, state, beat, run, onBranch }: { one: TrainRun; state: StudioState; beat: number; run: Run; onBranch: (step: number) => void }) {
  const [log, setLog] = useState<Said[]>([]);
  const [step, setStep] = useState<number | null>(null);
  const [name, setName] = useState(`${one.name} trained`);
  const [bits, setBits] = useState(16);
  const [more, setMore] = useState(one.spec.steps);
  const [rate, setRate] = useState(1);
  const live = one.state === 'running';
  useEffect(() => {
    void quietly(run, async () => setLog(await api.studioLog(one.id)));
    // one that is over says nothing new
  }, [live ? beat : 0, live, one.id, run]);
  const of = (kind: string) => log.filter((l) => l.kind === kind);
  const steps = of('step');
  const held = of('held');
  const line = (all: Said[], key: 'hard' | 'soft' | 'layers' | 'lr' | 'slope') =>
    all.flatMap((l) => (typeof l[key] === 'number' ? [{ x: l.step!, y: l[key] }] : []));
  const last = steps.at(-1);
  const chosen = step ?? (one.best && one.saved.includes(one.best.step) ? one.best.step : one.saved.at(-1)) ?? null;
  const busy = !!state.job;
  const given = one.saved.filter((s) => s > (chosen ?? 0));
  const model = state.models.find((m) => m.id === one.model);
  return (
    <>
      {one.problem && <p className="wide wrong">{one.problem}</p>}
      <div className="wide charts">
        <Chart
          title="Loss (lower is better)"
          mark={one.best?.step}
          lines={[
            { name: 'What it learns from', color: 'one', points: line(steps, 'hard') },
            { name: 'Held back', color: 'two', points: line(held, 'hard') },
          ]}
        />
        {one.spec.teacher && (
          <Chart
            title="Distance to the teacher"
            lines={[
              { name: 'What it learns from', color: 'one', points: line(steps, 'soft') },
              { name: 'Held back', color: 'two', points: line(held, 'soft') },
            ]}
          />
        )}
        <details>
          <summary>Inside the model</summary>
          <Heat
            title="How strongly each layer is pushed"
            about="gradient, before it is cut"
            rows={steps.flatMap((l) => (l.norms ? [{ step: l.step!, of: l.norms }] : []))}
          />
          <Heat title="How far each layer moved" about="share of its size, by LoRA" rows={of('moved').flatMap((l) => (l.by ? [{ step: l.step!, of: l.by }] : []))} />
          <Chart title="Gradient, all together" lines={[{ name: 'Length', color: 'one', points: line(steps, 'slope') }]} />
          <Chart title="Learning rate" lines={[{ name: 'Rate', color: 'one', points: line(steps, 'lr') }]} />
        </details>
      </div>
      {last && (
        <p className="wide">
          Step {last.step} · {short(last.seconds ?? 0)} s a step · {Math.round(last.words ?? 0).toLocaleString()} tokens a second ·{' '}
          {(last.memory ?? 0).toFixed(1)} GB
          {last.rate !== undefined && last.rate !== 1 && ` · learning rate × ${short(last.rate)}`}
          {live && last.steps && ` · about ${Math.max(1, Math.round(((last.steps - last.step!) * (last.seconds ?? 0)) / 60))} min left`}
        </p>
      )}
      {live && (
        <div className="wide with low">
          <Field label="Learning rate ×, from now on">
            <NumberBox value={rate} onChange={(v) => setRate(v ?? 1)} />
          </Field>
          <button onClick={() => run(() => api.studioDo({ do: 'tell', order: { do: 'lr', value: rate } }))}>Set</button>
        </div>
      )}
      {!live && one.saved.length > 0 && (
        <fieldset className="action wide">
          <legend>From a checkpoint</legend>
          <div className="form">
            <Field label="Checkpoint">
              <select value={chosen ?? ''} onChange={(e) => setStep(Number(e.target.value))}>
                {one.saved.map((s) => (
                  <option key={s} value={s}>
                    Step {s}
                    {one.best?.step === s ? ' (did best at what was held back)' : ''}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Name of the model">
              <input value={name} onChange={(e) => setName(e.target.value)} />
            </Field>
            {!!model?.about.quantized && (
              <Field label="The parts that learned become" wide>
                <select value={bits} onChange={(e) => setBits(Number(e.target.value))}>
                  <option value={16}>16 bit: keeps all it learned, takes more memory</option>
                  <option value={8}>8 bit: smaller, may lose some of it</option>
                </select>
              </Field>
            )}
            <div className="wide actions">
              <button
                className="primary"
                disabled={busy || !name.trim()}
                onClick={() => run(() => api.studioDo({ do: 'bake', run: one.id, step: chosen, name, bits }))}
              >
                Make it a model
              </button>
              <button title="A new run with other settings, which begins with what this one learned" onClick={() => onBranch(chosen!)}>
                Branch off
              </button>
            </div>
            <Field label="Train on up to step">
              <NumberBox value={more} onChange={(v) => setMore(Math.round(v ?? 0))} />
            </Field>
            <div className="field low">
              <button disabled={busy || more <= chosen!} onClick={() => run(() => api.studioDo({ do: 'go_on', run: one.id, step: chosen, steps: more }))}>
                {given.length ? `Go on, without ${given.length > 1 ? 'steps' : 'step'} ${given.join(', ')}` : 'Go on'}
              </button>
            </div>
            {given.length > 0 && <p className="wide">Going on from step {chosen} is another way than the one it took: the checkpoints after it are deleted. To keep them, branch off.</p>}
          </div>
        </fieldset>
      )}
      {one.best?.step === 0 && !live && (
        <p className="wide">It never did better at what was held back than before it was trained: other settings or more examples are needed.</p>
      )}
      <details className="wide">
        <summary>Its settings</summary>
        <pre>{JSON.stringify({ model: model?.name, source: model?.source, begin: one.begin, ...one.spec }, null, 2)}</pre>
      </details>
      <div className="wide actions">
        <Drop what="it and its checkpoints" disabled={busy} onDrop={() => run(() => api.studioDo({ do: 'remove', what: 'run', id: one.id }))} />
      </div>
    </>
  );
}

const STATES = { running: 'Training', stopped: 'Stopped', done: 'Done', failed: 'Failed' };

export function TrainPage({ beat, run }: { beat: number; run: Run }) {
  const state = useStudio(beat, run);
  const [draft, setDraft] = useState(kept);
  const [open, setOpen] = useState('');
  const change = (next: Draft) => {
    kept = next;
    setDraft(next);
  };
  if (!state) return <div className="page" />;
  // kept only as it ends; until then the job tells
  const at = (one: TrainRun) => (one.state === 'running' && state.job?.about === one.id && state.job.progress?.step) || one.step;
  const shown = open || (state.job?.kind === 'train' ? state.job.about : '');
  return (
    <div className="page">
      <header>
        <h1>Train</h1>
        <p>Change what a model does by changing its weights. The model you begin with is never touched.</p>
      </header>
      <Bar state={state} run={run} />
      <New state={state} draft={draft} onDraft={change} run={run} />
      {state.runs.length > 0 && (
        <section className="card folds">
          {state.runs.toReversed().map((one) => (
            <Fold
              key={one.id}
              name={one.name}
              about={`${STATES[one.state]}, ${at(one)} of ${one.spec.steps} steps · ${state.models.find((m) => m.id === one.model)?.name ?? ''} · ${when(one.at)}`}
              open={shown === one.id}
              onToggle={() => setOpen(shown === one.id ? 'none' : one.id)}
            >
              <One
                one={one}
                state={state}
                beat={beat}
                run={run}
                onBranch={(step) => {
                  change({ name: `${one.name} 2`, model: one.model, set: one.set, way: 'own', spec: one.spec, begin: { run: one.id, step } });
                  document.querySelector('.page')?.scrollTo({ top: 0, behavior: 'smooth' });
                }}
              />
            </Fold>
          ))}
        </section>
      )}
    </div>
  );
}
