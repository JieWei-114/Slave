import { type ReactNode, useEffect, useState } from 'react';
import { api, desktop } from '../core/bridge';
import { ANYWHERE, HERE, KEYS } from '../core/keys';
import type { Config } from '../core/types';
import type { Page } from '../Sidebar';
import { type Run, quietly } from '../ui/useDraft';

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
    void quietly(run, async () => {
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

      <h2>Add another AI</h2>
      <section className="card guide">
        <ol>
          <li>Under Team, Agents, press Add an agent and choose “Any other AI, by its address”.</li>
          <li>Press Gemini, OpenRouter, Ollama or another, or write its address. Write the model’s name as the service writes it. Save.</li>
          <li>Open it again and give its key. A key is like a password with a bill: you make it on the service’s own site. Slave keeps it and shows it to no agent.</li>
          <li>It reads and changes files as the others do, and asks you first. It sees pictures if you say under Agents that its model can. It cannot be in charge of a team, but it can help in one.</li>
        </ol>
      </section>

      <h2>Several agents on one task</h2>
      <section className="card">
        <ol>
          <li>Under the message box, pick who may help. Then ask for parts to be done at the same time.</li>
          <li>In a folder with git, each one that changes files works alone in its own copy, without network.</li>
          <li>When one is done you see what it changed. Bring in puts it into your folder; Leave out drops it.</li>
          <li>Undo takes it out again, for 14 days. It never writes over what was changed since.</li>
          <li>When a chat waits for you and Slave is not in front, your Mac tells you.</li>
        </ol>
      </section>

      <h2>Agents that work together</h2>
      <section className="card">
        <ol>
          <li>Under Agents, write each one&apos;s role. Under Teams, put them together and say who is in charge.</li>
          <li>While they work they ask each other. Open a helper&apos;s card and press &quot;All it was told&quot; to see what it was given.</li>
          <li>In the message box, type @ to ask another of your chats. It answers with all it knows from there, and this one goes on with the answer.</li>
          <li>Under Improve, change what one is told: it is tested against itself, and the change is kept only if it does better. The model stays the same.</li>
        </ol>
        <Row name="Teams" about="Put them together once, use them in chats, Schedule and Watch">
          <button onClick={() => onPage('teams')}>Open</button>
        </Row>
      </section>

      <h2>What happens by itself</h2>
      <section className="card">
        <Row name="Schedule" about="Work at a set time, once a day or again and again">
          <button onClick={() => onPage('schedule')}>Open</button>
        </Row>
        <Row name="Watch" about="Follows feeds, numbers and pages without tokens; tells you or calls an agent when something counts">
          <button onClick={() => onPage('watch')}>Open</button>
        </Row>
        <Row name="Connections" about="Services outside. Practice first: nothing is sent. When real, each one waits for your yes">
          <button onClick={() => onPage('connections')}>Open</button>
        </Row>
      </section>

      <h2>Models of your own</h2>
      <section className="card">
        <ol>
          <li>Under My models, download an open model. Add layers, width or modules to it if you like: it answers as before until it is trained.</li>
          <li>Or take away from it: whole layers, features, heads or experts. Your own examples decide what stays. What is not in them gets worse, other languages first, so give examples of all you want to keep.</li>
          <li>A model made smaller is a little worse at first. Open it under My models and press Let it learn back: the model it came from teaches it. If the loss goes up, stop and lower the learning rate.</li>
          <li>Under Training data, add questions with their answers. A model can make examples of them: of what it knows, and of saying so when it does not.</li>
          <li>Under Train, press Try two steps to see the memory it takes, then Start. All settings are there, down to one part of one layer.</li>
          <li>Under Compare, give the new and the old model the same questions. One that did better can become an agent; one made smaller also when it lost next to nothing.</li>
          <li>Under Look inside, write a sentence to see how the answer takes shape from layer to layer. Turn a part off and see what changes: that is the surest sign of what it does. What the first layers seem to say is only a hint.</li>
        </ol>
        <Row name="Models" about="Everything happens on this Mac; only downloads use the internet">
          <button onClick={() => onPage('models')}>Open</button>
        </Row>
      </section>

      <h2>Give an agent pictures and files</h2>
      <section className="card">
        <ol>
          <li>Paste a screenshot into the message box, drop a picture on it, or press the paper clip. Up to 20.</li>
          <li>A model on this Mac can look at them too: under Agents, open it and press Let it see pictures. It takes a few at a time, as its conversations are shorter.</li>
          <li>Claude and Codex can see them, the local model cannot. Where and when a photo was taken is removed.</li>
          <li>Add a PDF, a scan, Word, Excel or text the same way. Conduit keeps it and reads it on this Mac; the agent gets the pages that bear on your question.</li>
          <li>Only this chat has the file, and it goes with the chat. &quot;Add to knowledge&quot; keeps it in Conduit for every question.</li>
        </ol>
      </section>

      <h2>Ask what the web says</h2>
      <section className="card">
        <ol>
          <li>Just ask. The agent thinks of its own key words, searches several places, opens the pages, and answers with a number after each fact.</li>
          <li>The local model does it too. Slave looks up every quote on its page: the last line says how many stand there. Press it to see them.</li>
          <li>Only the search words and the addresses leave this Mac: to the search engines chosen in Conduit (Exa and Firecrawl at first), and to the pages opened. In an offline folder nothing does.</li>
        </ol>
        <Row name="Connect Conduit first" about="It does the searching. It needs a token that Conduit makes for free: the page shows each step">
          <button onClick={() => onPage('conduit')}>Open</button>
        </Row>
      </section>

      <h2>Make pictures, and collect from the web</h2>
      <section className="card">
        <ol>
          <li>These tools live in Conduit, so that every agent can use the same ones. Turn Conduit on for the agent first.</li>
          <li>Pictures and video: ask an agent for one. It writes the request; in Conduit, under AI, Pictures, you see the price and press the button. It needs your own OpenAI or Google key there.</li>
          <li>A page or a small site: in Conduit, under AI, Web, Keep a site, paste its first address and choose up to 50 pages. Agents can then search it.</li>
          <li>Look something up yourself: press the globe under the message box, search, and press Put in the chat at what is useful.</li>
          <li>Choose the search engines, and whether they are asked one after the other or all together: in Conduit, under AI, Web, How it searches. Each search says who was asked, what they found, and why one failed.</li>
          <li>Read whole pages, and see all that the agents looked up: in Conduit, under AI, Web.</li>
          <li>A page that changes: follow it here under Watch.</li>
        </ol>
        <Row name="Watch" about="Looks again and again by itself, without tokens">
          <button onClick={() => onPage('watch')}>Open</button>
        </Row>
      </section>

      <h2>More tools for Claude and Codex</h2>
      <section className="card">
        <ol>
          <li>Each tool has a switch. One that is off takes no room in any conversation; one that is on says about how much it takes.</li>
          <li>Ready to turn on: Context7, the current documentation of libraries, and a browser that can open sites, click and fill in.</li>
          <li>Looking is done at once. Before a click, or anything else that may change something, you are asked in the chat.</li>
          <li>A switch counts from the next message on. Folders that are offline, and the local model, never get these tools.</li>
        </ol>
        <Row name="Tools" about="All are off until you turn them on">
          <button onClick={() => onPage('tools')}>Open</button>
        </Row>
      </section>

      <h2>Conduit</h2>
      <section className="card">
        <ol>
          <li>Your other app: it holds your notes, tasks and skills, and searches the web. Open it below and follow the four steps, once.</li>
          <li>The agents then read your notes and tasks before they begin, and keep them current.</li>
          <li>Say &quot;go on with T61&quot;, or &quot;what do we know about this?&quot;. Knowledge and lessons they add wait for your yes in Conduit.</li>
        </ol>
        <Row name="Conduit" about="Off until you turn it on">
          <button onClick={() => onPage('conduit')}>Open</button>
        </Row>
      </section>

      <h2>What uses this Mac</h2>
      <section className="card">
        <Row name="Resources" about="Memory and processor of every program, the AI ones apart. Under Disk, press Look to see what all the room went to, and what can be made again">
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
