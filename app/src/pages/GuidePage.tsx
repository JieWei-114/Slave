import { type ReactNode, useEffect, useState } from 'react';
import { api, desktop } from '../core/bridge';
import { ANYWHERE, HERE, KEYS } from '../core/keys';
import type { Config } from '../core/types';
import type { Page } from '../Sidebar';
import type { Run } from '../ui/useDraft';

const Keys = ({ keys }: { keys: string }) => (
  <span className="keys">
    {keys.split(' ').map((key) => (
      <kbd key={key}>{key}</kbd>
    ))}
  </span>
);

const Row = ({ name, about, children }: { name: string; about?: string; children: ReactNode }) => (
  <div className="setting">
    <span>
      <b>{name}</b>
      {about && <small>{about}</small>}
    </span>
    {children}
  </div>
);

/** How to use it, with the keys the user really has. */
export function GuidePage({ run, onPage }: { run: Run; onPage: (page: Page) => void }) {
  const [voice, setVoice] = useState<Config['voice'] | null>(null);
  const [ready, setReady] = useState(true);
  const [may, setMay] = useState(true);
  useEffect(() => {
    void run(async () => {
      setVoice((await api.config()).voice);
      setReady((await api.voice()).ready);
    });
    const look = () => void desktop.mayType(false).then(setMay);
    look();
    window.addEventListener('focus', look);
    return () => window.removeEventListener('focus', look);
  }, [run]);
  if (!voice) return null;
  const chosen = ANYWHERE.some(({ id }) => voice[id]);
  const toVoice = (label: string) => <button onClick={() => onPage('voice')}>{label}</button>;

  return (
    <div className="page guide">
      <header>
        <h1>Guide</h1>
      </header>

      <h2>Talk with Slave</h2>
      <section className="card">
        <ol>
          <li>Press the microphone in the message box, and speak. Chinese and English may be mixed.</li>
          <li>Press Done. The words come into the box; correct them if needed, then send.</li>
          <li>Press the speaker under an answer to hear it. Code and tables are left out.</li>
        </ol>
        {!ready && <Row name="Hearing you is not set up yet" about="Once, up to 3 GB to download">{toVoice('Set up')}</Row>}
        <Row
          name={voice.aloud ? 'Slave tells you by itself when an agent is done' : 'Slave can tell you when an agent is done'}
          about="Also when one waits for your yes"
        >
          {toVoice(voice.aloud ? 'Change' : 'Turn on')}
        </Row>
      </section>

      <h2>Use it in any app</h2>
      <section className="card">
        <ol>
          <li>{chosen ? 'The keys you chose are below.' : 'Choose keys for what you want to use. All are off at first.'}</li>
          <li>Let macOS allow it: System Settings, Privacy &amp; Security, Accessibility, Slave.</li>
          <li>To speak, put the cursor where the words should go. For the other two, select text first.</li>
        </ol>
        {ANYWHERE.map(({ id, name, about }) => (
          <Row key={id} name={name} about={about}>
            {voice[id] ? <Keys keys={KEYS[voice[id]] ?? voice[id]} /> : toVoice('Choose keys')}
          </Row>
        ))}
        {desktop.here && !may && (
          <Row name="macOS does not allow it yet" about="It may ask again after Slave was updated">
            <button onClick={() => void desktop.mayType(true).then(setMay)}>Allow</button>
          </Row>
        )}
      </section>

      <h2>Several agents on one task</h2>
      <section className="card">
        <ol>
          <li>Under the message box, pick who may help. Then ask for parts to be done at the same time.</li>
          <li>In a folder with git, each one that changes files works alone in its own copy, without network.</li>
          <li>When one is done you see what it changed. Bring in puts it into your folder; Leave out drops it.</li>
        </ol>
      </section>

      <h2>Pictures</h2>
      <section className="card">
        <ol>
          <li>Paste a screenshot into the message box, drop a picture on it, or press the picture button. Up to 20.</li>
          <li>Claude and Codex can see them, the local model cannot. Where and when a photo was taken is removed.</li>
        </ol>
      </section>

      <h2>Conduit</h2>
      <section className="card">
        <ol>
          <li>Give the agents your notes, tasks and skills: they read them before they begin, and keep them current.</li>
          <li>Say &quot;go on with T61&quot;, or &quot;what do we know about this?&quot;. Knowledge and lessons they add wait for your yes in Conduit.</li>
        </ol>
        <Row name="Conduit" about="Off until you turn it on">
          <button onClick={() => onPage('conduit')}>Open</button>
        </Row>
      </section>

      <h2>What uses this Mac</h2>
      <section className="card">
        <Row name="Resources" about="Memory, processor and disk of every program, the AI ones apart. Press a column to sort">
          <button onClick={() => onPage('resources')}>Open</button>
        </Row>
      </section>

      <h2>On your phone</h2>
      <section className="card">
        <ol>
          <li>See what your agents do, allow or refuse what waits, and write to them. It goes through Tailscale.</li>
          <li>Turn on notifications there: you are told when an agent waits or is done while you are away.</li>
        </ol>
        <Row name="Phone" about="Turning it on, and pairing">
          <button onClick={() => onPage('phone')}>Open</button>
        </Row>
      </section>

      <h2>Shortcuts in Slave</h2>
      <section className="card">
        {HERE.map(([name, keys]) => (
          <Row key={name} name={name}>
            <Keys keys={keys} />
          </Row>
        ))}
      </section>
    </div>
  );
}
