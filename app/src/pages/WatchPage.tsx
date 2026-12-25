import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { every, spell, when } from '../core/state';
import type { Agent, Chat, Connection, Offer, Saw, Team, Watch, Watched } from '../core/types';
import { Field, Fold, NumberBox, SaveBar, Text, WordsBox } from '../ui/Fields';
import { PickFolder, PickWho } from '../ui/Pick';
import { type Run, saved, useDraft, quietly } from '../ui/useDraft';

const EVERY = [5, 15, 30, 60, 180, 360, 720, 1440];
const GAPS = [5, 15, 30, 60, 180, 360, 720, 1440];

const KINDS = { list: 'New entries of a list or feed', number: 'One number', page: 'The text of a page' };

function Minutes({ label, of, value, onChange }: { label: string; of: number[]; value: number; onChange: (n: number) => void }) {
  return (
    <Field label={label}>
      <select value={value} onChange={(e) => onChange(Number(e.target.value))}>
        {[...new Set([...of, value])].sort((a, b) => a - b).map((n) => (
          <option key={n} value={n}>
            {spell(n)}
          </option>
        ))}
      </select>
    </Field>
  );
}

function Condition({ watch, set }: { watch: Watch; set: (next: Partial<Watch>) => void }) {
  const { when: it } = watch;
  const choices: [Watch['when']['kind'], string][] =
    watch.read.kind === 'number'
      ? [['above', 'it goes above'], ['below', 'it goes below'], ['moves', 'it moves by percent'], ['new', 'it changes at all']]
      : [['new', 'anything is new'], ['words', 'something new holds a word']];
  const begin: Record<Watch['when']['kind'], Watch['when']> = {
    new: { kind: 'new' },
    words: { kind: 'words', words: [] },
    above: { kind: 'above', limit: 0 },
    below: { kind: 'below', limit: 0 },
    moves: { kind: 'moves', percent: 1 },
  };
  return (
    <>
      <Field label="It counts when">
        <select value={it.kind} onChange={(e) => set({ when: begin[e.target.value as Watch['when']['kind']] })}>
          {choices.map(([kind, name]) => (
            <option key={kind} value={kind}>
              {name}
            </option>
          ))}
        </select>
      </Field>
      {it.kind === 'words' ? (
        <Field label="Any of these words, with commas">
          <WordsBox value={it.words} onChange={(words) => set({ when: { kind: 'words', words } })} />
        </Field>
      ) : it.kind === 'above' || it.kind === 'below' ? (
        <Field label="This number">
          <NumberBox value={it.limit} onChange={(limit) => set({ when: { kind: it.kind, limit: limit ?? 0 } })} />
        </Field>
      ) : it.kind === 'moves' ? (
        <Field label="Percent, up or down">
          <NumberBox value={it.percent} onChange={(percent) => set({ when: { kind: 'moves', percent: percent ?? 0 } })} />
        </Field>
      ) : (
        <span />
      )}
    </>
  );
}

function Fields({ watch, agents, teams, connections, folders, run, onChange }: {
  watch: Watch;
  agents: Agent[];
  teams: Team[];
  connections: Connection[];
  folders: string[];
  run: Run;
  onChange: (watch: Watch) => void;
}) {
  const [offers, setOffers] = useState<Offer[] | null>(null);
  const [trying, setTrying] = useState(false);
  const set = (next: Partial<Watch>) => onChange({ ...watch, ...next });
  const { read, work } = watch;
  const same = (offer: Offer) => JSON.stringify(offer.read) === JSON.stringify(read);
  const reads = (next: Watch['read']) =>
    set({ read: next, when: next.kind === 'number' ? { kind: 'moves', percent: 1 } : { kind: 'new' } });
  return (
    <>
      <Field label="Name">
        <input value={watch.name} placeholder="Company news" onChange={(e) => set({ name: e.target.value })} />
      </Field>
      <Field label="From">
        <select value={watch.connection} onChange={(e) => set({ connection: e.target.value })}>
          <option value="">Any address</option>
          {connections.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name} (with its key)
            </option>
          ))}
        </select>
      </Field>
      <div className="field wide">
        <span>{watch.connection ? 'Path, after the address of the connection' : 'Address of a feed, a page, or data in JSON'}</span>
        <div className="with">
          <input
            aria-label="Address"
            value={watch.url}
            placeholder={watch.connection ? 'prices/latest' : 'https://'}
            onChange={(e) => {
              set({ url: e.target.value });
              setOffers(null);
            }}
          />
          <button
            disabled={!watch.url.trim() || trying}
            onClick={() => {
              setTrying(true);
              void run(async () => setOffers(await api.tryWatch(watch.url, watch.connection))).finally(() => setTrying(false));
            }}
          >
            {trying ? 'Looking…' : 'See what is there'}
          </button>
        </div>
      </div>
      {offers && (
        <div className="field wide offers" role="radiogroup" aria-label="What to follow">
          <span>What to follow</span>
          {offers.map((offer) => (
            <label key={JSON.stringify(offer.read)}>
              <input type="radio" checked={same(offer)} onChange={() => reads(offer.read)} />
              <span>
                <b>{KINDS[offer.read.kind]}</b>
                {'at' in offer.read && offer.read.at && <code> {offer.read.at}</code>}
                <small>{offer.shows.join(' · ')}</small>
              </span>
            </label>
          ))}
        </div>
      )}
      {!offers && (
        <p className="wide">
          Follows: {KINDS[read.kind].toLowerCase()}
          {'at' in read && read.at && <code> {read.at}</code>}
        </p>
      )}
      <Minutes label="Look every" of={EVERY} value={watch.every} onChange={(every) => set({ every })} />
      <Field label="Notify me">
        <select value={String(watch.tell)} onChange={(e) => set({ tell: e.target.value === 'true' })}>
          <option value="true">Yes, on this Mac and my phone</option>
          <option value="false">No, only keep it</option>
        </select>
      </Field>
      <Condition watch={watch} set={set} />
      <PickWho
        label="Then give it to"
        none="Nobody"
        agent={work?.agent ?? ''}
        team={work?.team ?? ''}
        agents={agents}
        teams={teams}
        onChange={(agent, team) =>
          set({ work: agent ? { ...(work ?? { project: folders[0] ?? '', text: '', gap: 60 }), agent, team } : null })
        }
      />
      {work && (
        <>
          <PickFolder project={work.project} folders={folders} onChange={(project) => set({ work: { ...work, project } })} />
          <Field label="What to do with it" wide>
            <Text
              value={work.text}
              placeholder="Say what matters in this, and what you would do about it."
              onChange={(text) => set({ work: { ...work, text } })}
            />
          </Field>
          <Minutes label="At most once in" of={GAPS} value={work.gap} onChange={(gap) => set({ work: { ...work, gap } })} />
        </>
      )}
    </>
  );
}

function Finds({ id, beat, run }: { id: string; beat: number; run: Run }) {
  const [words, setWords] = useState('');
  const [found, setFound] = useState<Saw[] | null>(null);
  useEffect(() => {
    let old = false;
    const wait = setTimeout(
      () =>
        void quietly(run, async () => {
          const next = await api.found(id, words);
          if (!old) setFound(next);
        }),
      150,
    );
    return () => {
      old = true;
      clearTimeout(wait);
    };
  }, [id, words, beat, run]);
  return (
    <div className="wide found-list">
      <input type="search" aria-label="Search what was found" placeholder="Search what was found" value={words} onChange={(e) => setWords(e.target.value)} />
      {found?.map((saw) => (
        <details key={saw.id}>
          <summary>
            <small>{when(saw.at)}</small> {saw.title || 'Without a title'}
          </summary>
          {saw.body && <p className="pre">{saw.body}</p>}
          {saw.link && <code>{saw.link}</code>}
        </details>
      ))}
      {found && !found.length && <p>{words ? 'Nothing found.' : 'Nothing yet.'}</p>}
    </div>
  );
}

const NEW: Watch = {
  id: '',
  name: '',
  on: true,
  url: '',
  connection: '',
  every: 60,
  read: { kind: 'list', at: '' },
  when: { kind: 'new' },
  tell: true,
  work: null,
};

function Form({ watches, all, agents, teams, connections, folders, beat, run, onSave, onOpen }: {
  watches: Watch[];
  /** The same, with how each goes. */
  all: Watched[];
  agents: Agent[];
  teams: Team[];
  connections: Connection[];
  folders: string[];
  beat: number;
  run: Run;
  onSave: (watches: Watch[]) => void;
  onOpen: (chat: string) => void;
}) {
  const { draft, setDraft, changed, undo } = useDraft('watch', watches);
  const [open, setOpen] = useState(-1);
  return (
    <>
      {draft.length > 0 && (
        <section className="card folds">
          {draft.map((watch, at) => {
            const state = all.find((w) => w.watch.id === watch.id && watch.id);
            const wrong = state?.error || state?.problem;
            return (
              <Fold
                key={watch.id || `new ${at}`}
                before={
                  <input
                    type="checkbox"
                    aria-label={`${watch.name || 'This'} is on`}
                    title="On or off"
                    checked={watch.on}
                    onChange={(e) => setDraft(draft.with(at, { ...watch, on: e.target.checked }))}
                  />
                }
                name={watch.name || 'New watch'}
                about={
                  <>
                    {wrong && <em>{wrong} · </em>}
                    {state?.last != null && `${state.last} · `}
                    {every(watch.every)}
                    {state && ` · ${state.looked ? `looked ${when(state.looked)}` : 'not looked yet'}`}
                    {!!state?.waiting && ` · ${state.waiting} waiting for the agent`}
                  </>
                }
                open={open === at}
                onToggle={() => setOpen(open === at ? -1 : at)}
              >
                <Fields
                  watch={watch}
                  agents={agents}
                  teams={teams}
                  connections={connections}
                  folders={folders}
                  run={run}
                  onChange={(next) => setDraft(draft.with(at, next))}
                />
                <div className="wide actions">
                  {watch.id && (
                    <button disabled={changed} title={changed ? 'Save first' : ''} onClick={() => run(() => api.lookNow(watch.id))}>
                      Look now
                    </button>
                  )}
                  {state?.chat && <button onClick={() => onOpen(state.chat)}>Open the agent's chat</button>}
                  <button
                    onClick={() => {
                      setDraft(draft.filter((_, n) => n !== at));
                      setOpen(-1);
                    }}
                  >
                    Remove this watch
                  </button>
                </div>
                {watch.id && <Finds id={watch.id} beat={beat} run={run} />}
              </Fold>
            );
          })}
        </section>
      )}
      <button
        onClick={() => {
          setDraft([...draft, NEW]);
          setOpen(draft.length);
        }}
      >
        Add a watch
      </button>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

export function WatchPage({ agents, chats, beat, run, onOpen }: {
  agents: Agent[];
  chats: Chat[];
  beat: number;
  run: Run;
  onOpen: (chat: string) => void;
}) {
  const [all, setAll] = useState<{ states: Watched[]; watches: Watch[] } | null>(null);
  const [teams, setTeams] = useState<Team[]>([]);
  const [connections, setConnections] = useState<Connection[]>([]);
  useEffect(() => {
    void quietly(run, async () => {
      const states = await api.watches();
      setAll({ states, watches: states.map((w) => w.watch) });
    });
  }, [beat, run]);
  useEffect(() => {
    void quietly(run, async () => {
      setTeams(await api.teams());
      setConnections((await api.connections()).connections);
    });
  }, [run]);
  const folders = [...new Set(chats.filter((c) => !c.parent).map((c) => c.project))];
  return (
    <div className="page">
      <header>
        <h1>Watch</h1>
        <p>
          Slave looks at feeds, numbers and pages by itself and keeps what is new. That uses no tokens: an agent is only
          called when something counts. The first look learns what is there already. Slave has to be open.
        </p>
      </header>
      {all && (
        <Form
          watches={all.watches}
          all={all.states}
          agents={agents}
          teams={teams}
          connections={connections}
          folders={folders}
          beat={beat}
          run={run}
          onOpen={onOpen}
          onSave={(next) =>
            run(async () => {
              const states = await api.setWatches(next);
              setAll({ states, watches: saved(states.map((w) => w.watch)) });
            })
          }
        />
      )}
    </div>
  );
}
