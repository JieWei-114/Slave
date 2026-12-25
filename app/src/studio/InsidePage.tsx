import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { Field, NumberBox, Text } from '../ui/Fields';
import type { Run } from '../ui/useDraft';
import { Bar } from './Bar';
import type { Change, Inside, StudioState } from './types';
import { useStudio } from './useStudio';

const SEEN = ['llama', 'qwen2', 'qwen3', 'qwen3_moe'];

/** What is being looked at, kept while other pages are. */
let kept = { model: '', text: 'The capital of France is', talk: false, changes: [] as Change[], seen: null as Inside | null };

const percent = (share: number) => `${share >= 0.0995 || share === 0 ? Math.round(share * 100) : (share * 100).toFixed(1)}%`;
/** So that an empty word can be seen too. */
const plain = (word: string) => word.replace(/\n/g, '↵').trim() || '␣';
const tint = (share: number, colour = 'one') => ({ background: `color-mix(in srgb, var(--${colour}) ${Math.round(Math.min(Math.max(share, 0), 1) * 70)}%, transparent)` });

function Ask({ state, run }: { state: StudioState; run: Run }) {
  const [draft, setDraft] = useState(kept);
  const set = (change: Partial<typeof kept>) => setDraft((kept = { ...kept, ...change }));
  const models = state.models.filter((m) => SEEN.includes(m.about.type));
  const model = models.find((m) => m.id === draft.model) ?? models.at(-1);
  const look = (changes: Change[]) => {
    set({ changes });
    return run(() => api.studioDo({ do: 'inside', model: model!.id, text: draft.text, talk: draft.talk, changes }));
  };
  // what was found last, also when it came while another page was open
  const found = state.found?.inside;
  useEffect(() => {
    if (found) setDraft((now) => (kept = { ...now, seen: found }));
  }, [found]);
  const seen = draft.seen?.model === model?.id ? draft.seen : null;
  const busy = !!state.job || !state.ready;
  const change = (n: number, one: Partial<Change>) => set({ changes: draft.changes.map((c, m) => (m === n ? { ...c, ...one } : c)) });
  const off = (layer: number, head?: number) => {
    const same = (c: Change) => c.layer === layer && c.head === head;
    set({ changes: draft.changes.some(same) ? draft.changes.filter((c) => !same(c)) : [...draft.changes, { layer, head, by: 0 }] });
  };
  const turned = (layer: number, head?: number) => draft.changes.some((c) => c.layer === layer && c.head === head);

  return (
    <>
      <section className="card form">
        <Field label="Model">
          <select value={model?.id ?? ''} onChange={(e) => set({ model: e.target.value, changes: [] })}>
            {!models.length && <option value="">Add a Llama, Qwen 2 or Qwen 3 model under My models</option>}
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="How it reads the text">
          <select value={draft.talk ? 'talk' : 'text'} onChange={(e) => set({ talk: e.target.value === 'talk' })}>
            <option value="text">Goes on writing it</option>
            <option value="talk">Answers it, as in a chat</option>
          </select>
        </Field>
        <Field label="Text (short: up to about 60 words)" wide>
          <Text value={draft.text} onChange={(text) => set({ text })} />
        </Field>
        {draft.changes.map((one, n) => (
          <div key={n} className="wide grow-line two">
            <span>{one.head === undefined ? `Layer ${one.layer}` : `Layer ${one.layer}, head ${one.head}`}</span>
            <Field label="Strength: 0 is off, 1 as it is, up to 4">
              <NumberBox value={one.by} onChange={(by) => change(n, { by: Math.min(Math.max(by ?? 0, 0), 4) })} />
            </Field>
            <button className="ghost remove" aria-label="Take back this change" title="Take back" onClick={() => off(one.layer, one.head)}>
              ×
            </button>
          </div>
        ))}
        <footer>
          <span className="grow-sum">Nothing here changes the model itself.</span>
          {!!draft.changes.length && (
            <button disabled={busy} onClick={() => look([])}>
              Look without changes
            </button>
          )}
          <button className="primary" disabled={busy || !model || !draft.text.trim()} onClick={() => look(draft.changes)}>
            {draft.changes.length ? 'Look with these changes' : 'Look inside'}
          </button>
        </footer>
      </section>
      {seen && <Seen seen={seen} off={off} turned={turned} />}
    </>
  );
}

function Seen({ seen, off, turned }: { seen: Inside; off: (layer: number, head?: number) => void; turned: (layer: number, head?: number) => boolean }) {
  const [layer, setLayer] = useState<number | null>(null);
  const count = seen.looked.length;
  const [said, sure] = seen.next[0]!;
  const last = seen.words.slice(-seen.leans[0]!.length);
  const heads = seen.heads[0]!.length;
  // most of it goes to the first word, whatever stands there: left out, or nothing else could be told apart
  const shares = seen.words.map((_, w) => {
    const from = layer === null ? seen.looked : [seen.looked[layer]!];
    return from.flat().reduce((sum, head) => sum + head[w]!, 0) / from.flat().length;
  });
  const most = Math.max(...shares.slice(1), 1e-6);
  const fall = (left: number) => (sure ? (sure - left) / sure : 0);
  const needed = seen.without.map(([left], n) => ({ n, fall: fall(left) })).sort((a, b) => b.fall - a.fall);
  return (
    <>
      <section className="card">
        <h2>What it says</h2>
        <p>
          Next comes {seen.next.map(([word, share], n) => (
            <span key={n}>
              {n > 0 && ', '}
              <b>“{plain(word)}”</b> {percent(share)}
            </span>
          ))}
          .
          {seen.own[1] !== seen.own[2] && ` Your changes took it from ${percent(seen.own[1])} to ${percent(seen.own[2])} sure of “${plain(seen.own[0])}”.`}
        </p>
        <div className="answers-two">
          <div>
            <small>As the model is</small>
            <p>{seen.plain}</p>
          </div>
          {seen.changed !== seen.plain && (
            <div>
              <small>With your changes</small>
              <p>{seen.changed}</p>
            </div>
          )}
        </div>
      </section>
      <section className="card">
        <h2>How the answer takes shape</h2>
        <p>
          Read from top to bottom. Each row is a layer, and shows the word the model would say after each piece of your text if it stopped there. A
          stronger colour means more sure. The first layers do not think in words yet, so what stands there says little; trust the lower rows.
        </p>
        <div className="inside" style={{ gridTemplateColumns: `64px repeat(${last.length}, minmax(56px, 1fr))` }}>
          <span>After</span>
          {last.map((word, n) => (
            <b key={n} title={word}>
              {plain(word)}
            </b>
          ))}
          {seen.leans.map((row, n) => [
            <span key={n}>{n ? `Layer ${n - 1}` : 'Start'}</span>,
            ...row.map(([word, share], at) => (
              <em key={`${n}:${at}`} style={tint(share)} title={`${word} ${percent(share)}`}>
                {plain(word)}
              </em>
            )),
          ])}
        </div>
      </section>
      <section className="card">
        <h2>Where it looks before it answers</h2>
        <p>
          A stronger colour means more attention from the last word. The first piece gets {percent(shares[0]!)}, as nearly always, whatever it says, so it
          is left out of the colours. Attention shows what was looked at, not that it decided the answer; for that see below.
        </p>
        <Field label="Seen by">
          <select value={layer ?? ''} onChange={(e) => setLayer(e.target.value === '' ? null : Number(e.target.value))}>
            <option value="">All layers together</option>
            {seen.looked.map((_, n) => (
              <option key={n} value={n}>
                Layer {n}
              </option>
            ))}
          </select>
        </Field>
        <p className="reading">
          {seen.words.map((word, n) => (
            <span key={n} style={n ? tint(shares[n]! / most) : undefined} title={percent(shares[n]!)}>
              {plain(word)}
            </span>
          ))}
        </p>
      </section>
      <section className="card">
        <h2>What the answer needs</h2>
        <p>
          It is {percent(sure)} sure of “{plain(said)}”. The colour tells how much of that is lost without the part. Needed most:{' '}
          {needed.slice(0, 3).map(({ n }, at) => `${at ? ', ' : ''}layer ${n} (then “${plain(seen.without[n]![1])}” ${percent(seen.without[n]![0])})`)}.
          Press a part to turn it off, then look again. Other parts often step in for a missing one, so a pale part may still do work.
        </p>
        <div className="inside" style={{ gridTemplateColumns: `64px minmax(48px, 2fr) repeat(${heads}, minmax(14px, 1fr))` }}>
          <span />
          <b>Whole</b>
          {Array.from({ length: heads }, (_, h) => (
            <b key={h}>{h % 4 ? '' : h}</b>
          ))}
          {Array.from({ length: count }, (_, n) => [
            <span key={n}>Layer {n}</span>,
            <button
              key={`${n}:all`}
              className={turned(n) ? 'turned' : ''}
              aria-pressed={turned(n)}
              aria-label={`Layer ${n}`}
              title={`Without layer ${n}: ${percent(seen.without[n]![0])}, it says “${seen.without[n]![1]}”`}
              style={tint(fall(seen.without[n]![0]))}
              onClick={() => off(n)}
            />,
            ...seen.heads[n]!.map((left, h) => (
              <button
                key={`${n}:${h}`}
                className={turned(n, h) ? 'turned' : ''}
                aria-pressed={turned(n, h)}
                aria-label={`Layer ${n}, head ${h}`}
                title={`Without head ${h} of layer ${n}: ${percent(left)}`}
                style={tint(fall(left))}
                onClick={() => off(n, h)}
              />
            )),
          ])}
        </div>
      </section>
    </>
  );
}

/** What goes on in a model while it answers, and what happens when parts are turned off. */
export function InsidePage({ beat, run }: { beat: number; run: Run }) {
  const state = useStudio(beat, run);
  if (!state) return null;
  return (
    <div className="page">
      <header>
        <h1>Look inside</h1>
        <p>
          See a model answer, layer by layer, and turn parts of it off to see what they were for. Nobody can yet explain in full why a large model says
          what it says. This page shows what can be measured, and tells how far to trust it.
        </p>
      </header>
      <Bar state={state} run={run} />
      <Ask state={state} run={run} />
    </div>
  );
}
