import { useState } from 'react';
import { api } from '../core/bridge';
import type { Run } from '../ui/useDraft';
import type { StudioState } from './types';

const DOING: Record<string, string> = {
  set_up: 'Setting up',
  about: 'Looking it up',
  fetch: 'Downloading',
  look: 'Reading',
  grow: 'Growing',
  inside: 'Looking inside',
  weigh: 'Seeing what your examples need',
  shrink: 'Making it smaller',
  sort: 'Asking the model, to see what it knows',
  write: 'The teacher is writing',
  test: 'Trying two steps',
  train: 'Training',
  bake: 'Making a model',
  exam: 'Comparing',
};

/** What the studio does now, on each of its pages. */
export function Bar({ state, run }: { state: StudioState; run: Run }) {
  const [sure, setSure] = useState(false);
  const { job } = state;
  if (!state.ready && !job)
    return (
      <section className="card line">
        <span>
          <b>The studio is not set up</b>
          <br />
          <small>It needs its own programs (MLX, about 500 MB). All training happens on this Mac.</small>
        </span>
        <button className="primary" onClick={() => run(() => api.studioDo({ do: 'set_up' }))}>
          Set up
        </button>
      </section>
    );
  if (!job) return state.problem ? <p className="wrong studio-problem" role="alert">{state.problem}</p> : null;
  const said = job.progress;
  const training = job.kind === 'train';
  const name = training ? state.runs.find((r) => r.id === job.about)?.name : job.about;
  const paused = said?.kind === 'state' && said.state === 'paused';
  const [done, total] = said?.kind === 'step' ? [said.step, said.steps] : [said?.done, said?.total];
  const tell = (order: object) => run(() => api.studioDo({ do: 'tell', order }));
  return (
    <section className="card studio-job" role="status">
      <span>
        <b>
          {paused ? 'Paused' : DOING[job.kind]}
          {name ? `: ${name}` : ''}
        </b>
        <small>
          {job.ending ? 'Ending…' : total ? `${done!.toLocaleString()} of ${total.toLocaleString()}` : (said?.text ?? (said?.state === 'loading' ? 'Loading the model' : ''))}
        </small>
      </span>
      <progress max={total ?? 1} value={total ? done : undefined} />
      {training && !job.ending && (
        <>
          <button onClick={() => tell({ do: paused ? 'go' : 'pause' })}>{paused ? 'Go on' : 'Pause'}</button>
          <button title="A checkpoint, now" onClick={() => tell({ do: 'save' })}>
            Keep now
          </button>
        </>
      )}
      {job.kind !== 'set_up' && (
        <button
          className="stop"
          onBlur={() => setSure(false)}
          title={training ? 'It keeps a checkpoint first' : undefined}
          onClick={() => {
            if (job.ending && !sure) return setSure(true);
            setSure(false);
            void run(() => api.studioDo({ do: 'stop', now: job.ending }));
          }}
        >
          {sure ? 'End it without keeping?' : job.ending ? 'End it now' : 'Stop'}
        </button>
      )}
    </section>
  );
}

/** Asks once more before it removes. */
export function Drop({ what, about, disabled, onDrop }: { what: string; about?: string; disabled?: boolean; onDrop: () => void }) {
  const [sure, setSure] = useState(false);
  return (
    <button disabled={disabled} title={about} onBlur={() => setSure(false)} onClick={() => (sure ? onDrop() : setSure(true))}>
      {sure ? `Remove ${what} for good?` : 'Remove'}
    </button>
  );
}
