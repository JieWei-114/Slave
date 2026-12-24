import { useEffect, useState } from 'react';
import { hush, read } from '../voice/aloud';
import { api, desktop } from '../core/bridge';
import { Field, SaveBar, Setting, Text } from '../ui/Fields';
import type { Config, VoiceState } from '../core/types';
import { type Run, useDraft } from '../ui/useDraft';

type Voice = Config['voice'];
type Reader = Awaited<ReturnType<typeof api.readers>>[number];

const KEYS = {
  'Alt+Space': '⌥ Space',
  'Alt+Shift+Space': '⌥ ⇧ Space',
  'Control+Shift+Space': '⌃ ⇧ Space',
  'Control+Alt+KeyS': '⌃ ⌥ S',
  'Control+Alt+KeyR': '⌃ ⌥ R',
  'Control+Alt+KeyA': '⌃ ⌥ A',
};
const ANYWHERE: { id: 'keys_speak' | 'keys_read' | 'keys_ask'; name: string; about: string }[] = [
  { id: 'keys_speak', name: 'Speak', about: 'Press, speak, press again: the words are typed where the cursor is, and not sent' },
  { id: 'keys_read', name: 'Read what is selected', about: 'Press again, or Esc, to stop' },
  { id: 'keys_ask', name: 'Ask about what is selected', about: 'Opens a new chat with the text in the message box. You add your question and send it' },
];
const PACES = { 160: 'Slow', 200: 'Normal', 260: 'Fast', 330: 'Very fast' };
const LANGUAGES = new Intl.DisplayNames('en', { type: 'language' });
const language = (code: string) => LANGUAGES.of(code.replace('_', '-')) ?? code;
/** Those the user speaks come first. */
const FIRST = ['zh', 'en', 'ms'];
const place = (r: Reader) => (FIRST.indexOf(r.language.slice(0, 2)) + FIRST.length + 1) % (FIRST.length + 1);

function Form({ config, readers, onSave }: { config: Config; readers: Reader[]; onSave: (config: Config) => void }) {
  const { draft, setDraft, changed, undo } = useDraft(config);
  const [may, setMay] = useState(true);
  useEffect(() => {
    // the user gives the right in System Settings and comes back
    const look = () => void desktop.mayType(false).then(setMay);
    look();
    window.addEventListener('focus', look);
    return () => window.removeEventListener('focus', look);
  }, []);
  const { voice } = draft;
  const set = (change: Partial<Voice>) => setDraft({ ...draft, voice: { ...voice, ...change } });
  const languages = [...new Set([...readers].sort((a, b) => place(a) - place(b)).map((r) => r.language))];
  return (
    <>
      <h2>Reading aloud</h2>
      <section className="card">
        <Setting name="Voice" about="One of this Mac's. More are in System Settings, Accessibility, Spoken Content">
          <select value={voice.reader} onChange={(e) => set({ reader: e.target.value })}>
            {languages.map((code) => (
              <optgroup key={code} label={language(code)}>
                {readers
                  .filter((r) => r.language === code)
                  .map((r) => (
                    <option key={r.name}>{r.name}</option>
                  ))}
              </optgroup>
            ))}
          </select>
        </Setting>
        <Setting name="Speed">
          <select value={voice.pace} onChange={(e) => set({ pace: Number(e.target.value) })}>
            {Object.entries(PACES).map(([pace, name]) => (
              <option key={pace} value={pace}>
                {name}
              </option>
            ))}
          </select>
        </Setting>
        <Setting name="Tell me by itself" about="When an agent is done, its first sentences; and when one waits for your yes">
          <select value={String(voice.aloud)} onChange={(e) => set({ aloud: e.target.value === 'true' })}>
            <option value="false">No</option>
            <option value="true">Yes</option>
          </select>
        </Setting>
      </section>
      <h2>In any app</h2>
      <section className="card">
        {ANYWHERE.map(({ id, name, about }) => (
          <Setting key={id} name={name} about={about}>
            <select value={voice[id]} onChange={(e) => set({ [id]: e.target.value })}>
              <option value="">Off</option>
              {Object.entries(KEYS).map(([keys, label]) => (
                <option key={keys} value={keys}>
                  {label}
                </option>
              ))}
            </select>
          </Setting>
        ))}
        {desktop.here && !may && (
          <div className="setting">
            <span>
              <b>macOS does not let Slave do this yet</b>
              <small>Needed to type and to see what is selected. Without it, your words go to the clipboard</small>
            </span>
            <button onClick={() => void desktop.mayType(true).then(setMay)}>Allow</button>
          </div>
        )}
      </section>
      <h2>Hearing you</h2>
      <section className="card form">
        <Field label="Names it should know, such as your projects and tools" wide>
          <Text value={voice.words} placeholder="None" onChange={(words) => set({ words })} />
        </Field>
        <Field label="Model (its name on Hugging Face, or a folder)" wide>
          <input value={voice.model} onChange={(e) => set({ model: e.target.value })} />
        </Field>
      </section>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

export function VoicePage({ run, beat }: { run: Run; beat: number }) {
  const [state, setState] = useState<VoiceState | null>(null);
  const [config, setConfig] = useState<Config | null>(null);
  const [readers, setReaders] = useState<Reader[]>([]);
  const [trying, setTrying] = useState(false);
  useEffect(() => {
    void run(async () => setState(await api.voice()));
  }, [beat, run]);
  useEffect(() => {
    void run(async () => {
      setReaders(await api.readers());
      setConfig(await api.config());
    });
  }, [run]);
  if (!state || !config) return null;

  const listen = async () => {
    if (trying) return void hush();
    setTrying(true);
    await run(() => read('改好了，login page 现在是 dark mode，测试全过，还没 push。'));
    setTrying(false);
  };

  return (
    <div className="page">
      <header>
        <h1>Voice</h1>
        <p>
          Press the microphone in the message box, speak, and press it again. The words go into the box, where you
          can correct them before you send. It all happens on this Mac, and the sound is not kept.
        </p>
      </header>
      <section className="card">
        <div className="setting">
          <span>
            <b>Hearing you: {state.step ? `${state.step.toLowerCase()}…` : state.ready ? 'ready' : 'not set up'}</b>
            <small>
              {state.step
                ? 'This can take some minutes. You can go on working.'
                : state.ready
                  ? 'Takes about 3 GB of memory while you use it, and leaves it after five minutes.'
                  : 'Downloads up to 3 GB, once. Needs no account.'}
            </small>
          </span>
          {!state.ready && (
            <button className="primary" disabled={state.step !== null} onClick={() => run(async () => setState(await api.setUpVoice()))}>
              Set up
            </button>
          )}
        </div>
        <div className="setting">
          <span>
            <b>Reading aloud: ready</b>
            <small>With the voice saved below</small>
          </span>
          <button onClick={() => void listen()}>{trying ? 'Stop' : 'Listen'}</button>
        </div>
        {state.error && <p className="wrong">{state.error}</p>}
      </section>
      <Form
        config={config}
        readers={readers}
        onSave={(next) =>
          run(async () => {
            setConfig(await api.setConfig(next));
            setState(await api.voice());
          })
        }
      />
    </div>
  );
}
