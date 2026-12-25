import { useState } from 'react';
import { api } from '../core/bridge';
import { size } from '../core/size';
import { when } from '../core/state';
import { Field, Fold, NumberBox, Remove } from '../ui/Fields';
import type { Run } from '../ui/useDraft';
import { Bar } from './Bar';
import { Drop } from '../ui/Drop';
import { LayerMap } from './Map';
import { count, grown, short, shrunk } from './shape';
import type { GrowPlan, Model, Offered, ShrinkPlan, StudioState } from './types';
import { learnBack } from './TrainPage';
import { useStudio } from './useStudio';

function Get({ state, run }: { state: StudioState; run: Run }) {
  const [name, setName] = useState('');
  const [offered, setOffered] = useState<Offered | null>(null);
  const here = name.trim().startsWith('/');
  const busy = !state.ready || !!state.job;
  return (
    <section className="card">
      <h2>Get a model</h2>
      <form
        className="line"
        onSubmit={(e) => {
          e.preventDefault();
          void run(async () => {
            if (here) await api.studioDo({ do: 'add', model: name });
            else return setOffered(await api.studioAbout(name));
            setName('');
          });
        }}
      >
        <input
          aria-label="A model"
          placeholder="Its name on Hugging Face, such as Qwen/Qwen3-0.6B, or a folder on this Mac"
          value={name}
          onChange={(e) => {
            setName(e.target.value);
            setOffered(null);
          }}
        />
        <button disabled={busy || !name.trim()}>{here ? 'Add' : 'Look it up'}</button>
      </form>
      {offered && (
        <div className="line offer">
          <span>
            <b>{offered.model}</b>
            <br />
            <small>
              {size(offered.bytes)} · licence: {offered.licence ?? 'not stated, look at its page first'}
              {offered.gated && ' · its owner wants you to sign in and agree first'}
              {state.free !== null && offered.bytes > state.free && ` · larger than the ${size(state.free)} of memory that is free`}
            </small>
          </span>
          <button
            className="primary"
            disabled={busy || offered.gated}
            onClick={() =>
              run(async () => {
                await api.studioDo({ do: 'fetch', model: offered.model, revision: offered.revision });
                setOffered(null);
                setName('');
              })
            }
          >
            Download
          </button>
        </div>
      )}
    </section>
  );
}

const nothing = (): GrowPlan => ({ layers: [], begin: 'random', seed: 0, parts: [] });

function Grow({ model, busy, run, onDone }: { model: Model; busy: boolean; run: Run; onDone: () => void }) {
  const [plan, setPlan] = useState(nothing);
  const [name, setName] = useState(`${model.name} grown`);
  const s = model.about.shape;
  const after = grown(model.about, plan);
  const set = (change: Partial<GrowPlan>) => setPlan({ ...plan, ...change });
  const some = plan.layers.length > 0 || plan.parts.length > 0 || !!plan.ffn || !!plan.hidden || !!plan.kv_heads;
  const wider = (label: string, now: number, key: 'ffn' | 'hidden' | 'kv_heads') => (
    <Field label={`${label} (now ${now.toLocaleString()})`}>
      <NumberBox value={plan[key] ?? null} empty="As it is" onChange={(n) => set({ [key]: n === null ? undefined : Math.round(n) })} />
    </Field>
  );
  return (
    <fieldset className="action wide">
      <legend>Grow it into a new model</legend>
      <p>What is added begins without a say: the new model answers as this one until it is trained. This one stays as it is.</p>
      <div className="form">
        <h3 className="wide">More layers</h3>
        {plan.layers.map((one, n) => {
          const change = (c: Partial<typeof one>) => set({ layers: plan.layers.with(n, { ...one, ...c }) });
          return (
            <div key={n} className="wide grow-line">
              <Field label="How many">
                <NumberBox value={one.count} onChange={(v) => change({ count: Math.round(v ?? 1) })} />
              </Field>
              <Field label={`Before layer (0 to ${s.layers})`}>
                <NumberBox value={one.at} onChange={(v) => change({ at: Math.round(v ?? 0) })} />
              </Field>
              <Field label="Begins as">
                <select value={one.like} onChange={(e) => change({ like: e.target.value as typeof one.like })}>
                  <option value="before">A copy of the layer before it</option>
                  <option value="after">A copy of the layer after it</option>
                  <option value="random">Random numbers</option>
                </select>
              </Field>
              <Remove what="these layers" onClick={() => set({ layers: plan.layers.filter((_, m) => m !== n) })} />
            </div>
          );
        })}
        <div className="wide actions">
          <button onClick={() => set({ layers: [...plan.layers, { at: s.layers, count: 1, like: 'before' }] })}>Add layers</button>
          <button
            title="One new layer after every fourth, all through the model (LLaMA Pro)"
            onClick={() =>
              set({ layers: Array.from({ length: Math.floor(s.layers / 4) }, (_, n) => ({ at: (n + 1) * 4, count: 1, like: 'before' as const })) })
            }
          >
            One after every fourth
          </button>
        </div>
        <h3 className="wide">Wider layers</h3>
        {wider('Hidden size', s.hidden, 'hidden')}
        {wider('Feed-forward size', s.ffn, 'ffn')}
        {wider(`Heads, in groups of ${s.heads / s.kv_heads}`, s.kv_heads, 'kv_heads')}
        <Field label="New features begin as">
          <select value={plan.begin} onChange={(e) => set({ begin: e.target.value as GrowPlan['begin'] })}>
            <option value="random">Random numbers</option>
            <option value="copy">Near copies of those there</option>
          </select>
        </Field>
        <h3 className="wide">More modules</h3>
        {plan.parts.map((one, n) => {
          const change = (c: Partial<typeof one>) => set({ parts: plan.parts.with(n, { ...one, ...c }) });
          return (
            <div key={n} className="wide grow-line four">
              <Field label="Kind">
                <select value={one.kind} onChange={(e) => change({ kind: e.target.value as typeof one.kind })}>
                  <option value="adapter">Adapter</option>
                  <option value="scale">Scale</option>
                </select>
              </Field>
              <Field label="After">
                <select value={one.place} onChange={(e) => change({ place: e.target.value as typeof one.place })}>
                  <option value="attn">Attention</option>
                  <option value="mlp">Feed-forward</option>
                </select>
              </Field>
              <Field label="In layers">
                <input value={one.layers} title="all, new, old, first 4, last 4, or 0-3, 7" onChange={(e) => change({ layers: e.target.value })} />
              </Field>
              {one.kind === 'adapter' ? (
                <Field label="Size">
                  <NumberBox value={one.size} onChange={(v) => change({ size: Math.round(v ?? 1) })} />
                </Field>
              ) : (
                <span />
              )}
              <Remove what="this module" onClick={() => set({ parts: plan.parts.filter((_, m) => m !== n) })} />
            </div>
          );
        })}
        <div className="wide actions">
          <button onClick={() => set({ parts: [...plan.parts, { layers: 'all', place: 'mlp', kind: 'adapter', size: 64 }] })}>Add a module</button>
        </div>
        <Field label="Name of the new model">
          <input value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Seed">
          <NumberBox value={plan.seed} onChange={(v) => set({ seed: Math.round(v ?? 0) })} />
        </Field>
        <footer>
          <span className={after.wrong ? 'wrong grow-sum' : 'grow-sum'} role="status">
            {after.wrong ||
              (some &&
                `${count(model.about.numbers)} → ${count(after.numbers)} numbers, about ${size(after.numbers * 2)} · ${after.shape.layers} layers`)}
          </span>
          <button
            className="primary"
            disabled={busy || !some || !!after.wrong}
            onClick={() =>
              run(async () => {
                await api.studioDo({ do: 'grow', model: model.id, name, plan });
                setPlan(nothing());
                onDone();
              })
            }
          >
            Grow
          </button>
        </footer>
      </div>
    </fieldset>
  );
}

/** Subtraction: what the user's own examples need least goes. */
function Shrink({ model, state, busy, run, onDone }: { model: Model; state: StudioState; busy: boolean; run: Run; onDone: () => void }) {
  const [plan, setPlan] = useState<ShrinkPlan>({ drop: '' });
  const [name, setName] = useState(`${model.name} smaller`);
  const sets = state.sets.filter((s) => s.kind === 'examples');
  const [picked, setPicked] = useState('');
  const set = picked || (sets.at(-1)?.id ?? '');
  const { about, weighed } = model;
  const s = about.shape;
  const after = shrunk(about, plan);
  const some = !!plan.drop.trim() || !!plan.ffn || !!plan.kv_heads || !!plan.experts;
  const change = (c: Partial<ShrinkPlan>) => setPlan({ ...plan, ...c });
  const fewer = (label: string, now: number, key: 'ffn' | 'kv_heads' | 'experts') => (
    <Field label={`${label} to keep (now ${now.toLocaleString()})`}>
      <NumberBox value={plan[key] ?? null} empty="All" onChange={(n) => change({ [key]: n === null ? undefined : Math.round(n) })} />
    </Field>
  );
  const least = (weighed?.without ?? []).map((loss, n) => ({ n, loss })).sort((a, b) => a.loss - b.loss).slice(0, 6);
  return (
    <fieldset className="action wide">
      <legend>Make a smaller model of it</legend>
      <p>
        Your examples decide what stays: what they need least goes, and with it what the model knew beyond them. The new model takes less memory and
        answers faster. This one stays as it is.
      </p>
      <div className="form">
        <Field label="Examples of what it is for" wide>
          <select value={set} onChange={(e) => setPicked(e.target.value)}>
            {!sets.length && <option value="">None yet: add some under Training data</option>}
            {sets.map((one) => (
              <option key={one.id} value={one.id}>
                {one.name} ({one.count.toLocaleString()})
              </option>
            ))}
          </select>
        </Field>
        <div className="wide actions">
          <button disabled={busy || !set} onClick={() => run(() => api.studioDo({ do: 'weigh', model: model.id, set }))}>
            See what they need
          </button>
          <span>{weighed ? `Looked at with ${weighed.set}` : 'Changes nothing. Do this first: it tells what can go'}</span>
        </div>
        {!!least.length && (
          <p className="wide">
            Needed least:{' '}
            {least.map(({ n, loss }, at) => (
              <span key={n}>
                {at > 0 && ', '}
                layer {n} ({loss >= 0 ? '+' : ''}
                {short(loss)})
              </span>
            ))}
            . The number is how much worse it gets without that layer; now its loss is {short(weighed!.loss)} (lower is better).
          </p>
        )}
        {weighed?.experts && (
          <p className="wide">
            In the layer that needs most, {weighed.experts['90']} of {s.experts} experts do 90% of the work, {weighed.experts['95']} do 95% and {weighed.experts['99']} do 99%.
          </p>
        )}
        {s.experts ? (
          fewer('Experts in each layer', s.experts, 'experts')
        ) : (
          <>
            <Field label={`Layers to take out (0 to ${s.layers - 1})`}>
              <input value={plan.drop} placeholder="None. Such as 14, 17-19" onChange={(e) => change({ drop: e.target.value })} />
            </Field>
            {fewer('Features (feed-forward)', s.ffn, 'ffn')}
            {about.type !== 'qwen2' && fewer(`Heads, in groups of ${s.heads / s.kv_heads},`, s.kv_heads, 'kv_heads')}
          </>
        )}
        <Field label="Name of the new model">
          <input value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <p className="wide">
          {s.experts
            ? 'Your examples decide which experts stay. What is not in them gets worse, other languages first. Taking 32 of 256 out of a 35B model changed nothing in its examples, English a little, Malay much. So give examples of every language and every kind of work you want to keep.'
            : 'It gets worse at first. Taking out features costs least, heads most: a third of the features often costs less than a quarter of the heads. Then press “Let it learn back” on the new model: the one it came from teaches it.'}
        </p>
        <footer>
          <span className={after.wrong ? 'wrong grow-sum' : 'grow-sum'} role="status">
            {after.wrong ||
              (some &&
                `${count(about.numbers)} → ${count(after.numbers)} numbers, ${size(about.bytes)} → about ${size((about.bytes * after.numbers) / about.numbers)} · ${after.layers} layers`)}
          </span>
          <button
            className="primary"
            disabled={busy || !some || !set || !!after.wrong}
            onClick={() =>
              run(async () => {
                await api.studioDo({ do: 'shrink', model: model.id, set, name, plan });
                onDone();
              })
            }
          >
            Make it smaller
          </button>
        </footer>
      </div>
    </fieldset>
  );
}

function One({ model, state, run, onAgents, onTrain }: { model: Model; state: StudioState; run: Run; onAgents: () => Promise<void>; onTrain: () => void }) {
  const [open, setOpen] = useState<'' | 'grow' | 'shrink'>('');
  const { about } = model;
  const s = about.shape;
  const busy = !state.ready || !!state.job;
  const verdict = state.verdicts[model.id];
  const name = (id?: string) => state.models.find((m) => m.id === id)?.name ?? 'a model that was removed';
  const same = model.same && ('exact' in model.same ? model.same.exact : model.same);
  const agent = state.used.includes(model.id);
  return (
    <>
      <dl className="facts wide">
        <dt>Shape</dt>
        <dd>
          {s.layers} layers · hidden {s.hidden.toLocaleString()} · feed-forward {s.ffn.toLocaleString()} · {s.heads} heads in {s.kv_heads} groups{s.experts ? ` · ${s.experts} experts, ${s.asked} for each word` : ''} · {s.vocab.toLocaleString()} words
        </dd>
        <dt>Licence</dt>
        <dd>{about.licence ?? 'not stated'}</dd>
        {model.how !== 'given' && (
          <>
            <dt>From</dt>
            <dd>
              {name(model.from)}
              {model.how === 'trained' && `, trained ${model.step} steps`}
            </dd>
          </>
        )}
        {model.how === 'grown' && same && (
          <>
            <dt>Before training</dt>
            <dd title={`The largest difference of any number: ${short(same.most)}`}>
              Answers as the one it came from: {same.same_word} of {same.words} words the same, difference {short(same.kl)} (KL)
            </dd>
          </>
        )}
        {model.how === 'shrunk' && same && typeof same.after === 'number' && (
          <>
            <dt>What it cost</dt>
            <dd>
              Loss {short(same.before!)} → {short(same.after)} (lower is better) at examples that had no say in it; {same.same_word} of {same.words} words the same
            </dd>
          </>
        )}
        {model.how === 'trained' && same && typeof same.after === 'number' && (
          <>
            <dt>Kept</dt>
            <dd className={same.lost ? 'wrong' : ''}>
              {same.lost ? 'Some of what it learned was lost as it was made a model' : 'All that it learned'}: loss {short(same.before!)} in training,{' '}
              {short(same.after)} as a model
            </dd>
          </>
        )}
        <dt>Where</dt>
        <dd>
          <code>{model.source}</code>
        </dd>
      </dl>
      <LayerMap about={about} />
      {verdict?.why && !agent && <p className="wide">Cannot become an agent yet: {verdict.why}.</p>}
      {verdict?.compared && (
        <p className="wide">
          Against {name(verdict.compared.with)}, at {verdict.compared.asked.toLocaleString()} questions: {verdict.compared.gain > 0 ? '+' : ''}
          {short(verdict.compared.gain)} points a question{verdict.compared.sure ? '' : ', which may be luck'}.
        </p>
      )}
      <div className="wide actions">
        <button className={verdict && !verdict.why ? 'primary' : ''} disabled={agent || !!verdict?.why} onClick={() => run(() => api.studioDo({ do: 'use', model: model.id, name: model.name }).then(onAgents))}>
          {agent ? 'It is an agent' : 'Make it an agent'}
        </button>
        {model.how === 'shrunk' && about.grows && state.models.some((m) => m.id === model.from) && (
          <button
            title="Opens Train with everything filled in: the model it came from is the teacher"
            onClick={() => {
              learnBack(model, model.from!, state.sets.findLast((one) => one.kind === 'examples')?.id ?? '');
              onTrain();
            }}
          >
            Let it learn back…
          </button>
        )}
        <button
          disabled={!about.grows}
          title={about.grows ? undefined : 'Needs the unquantized version of a Llama, Qwen 2 or Qwen 3 model'}
          aria-expanded={open === 'grow'}
          onClick={() => setOpen(open === 'grow' ? '' : 'grow')}
        >
          Add to it…
        </button>
        <button
          disabled={!about.grows && !s.experts}
          title={about.grows || s.experts ? undefined : 'Needs an unquantized Llama, Qwen 2 or Qwen 3 model, or a Qwen model with experts'}
          aria-expanded={open === 'shrink'}
          onClick={() => setOpen(open === 'shrink' ? '' : 'shrink')}
        >
          Take away…
        </button>
        <Drop
          what={model.how === 'given' ? 'it from the list' : 'its files'}
          about={model.how === 'given' ? 'Its files stay on the disk: other programs may use them' : undefined}
          disabled={busy}
          onDrop={() => run(() => api.studioDo({ do: 'remove', what: 'model', id: model.id }))}
        />
      </div>
      {open === 'grow' && <Grow model={model} busy={busy} run={run} onDone={() => setOpen('')} />}
      {open === 'shrink' && <Shrink model={model} state={state} busy={busy} run={run} onDone={() => setOpen('')} />}
    </>
  );
}

export function ModelsPage({ beat, run, onAgents, onTrain }: { beat: number; run: Run; onAgents: () => Promise<void>; onTrain: () => void }) {
  const state = useStudio(beat, run);
  const [open, setOpen] = useState('');
  if (!state) return <div className="page" />;
  return (
    <div className="page">
      <header>
        <h1>My models</h1>
        <p>Open models on this Mac. Training changes the model itself: what it knows and how it answers. To change only what an agent is told, use Team, Improve.</p>
      </header>
      <Bar state={state} run={run} />
      <Get state={state} run={run} />
      {state.models.length > 0 && (
        <section className="card folds">
          {state.models.toReversed().map((model) => (
            <Fold
              key={model.id}
              name={model.name}
              about={`${count(model.about.numbers)} numbers · ${size(model.about.bytes)}${model.about.quantized ? ` · ${model.about.quantized} bit` : ''} · ${
                { given: 'downloaded', grown: 'grown', shrunk: 'made smaller', trained: 'trained' }[model.how]
              } · ${when(model.at)}`}
              open={open === model.id}
              onToggle={() => setOpen(open === model.id ? '' : model.id)}
            >
              <One model={model} state={state} run={run} onAgents={onAgents} onTrain={onTrain} />
            </Fold>
          ))}
        </section>
      )}
    </div>
  );
}
