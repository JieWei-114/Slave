import { useEffect, useRef, useState } from 'react';
import { api, desktop } from '../core/bridge';
import type { WebHit, WebStep } from '../core/types';
import type { Page } from '../Sidebar';
import { keep, words } from './keep';

interface Search {
  q: string;
  /** What was searched for; empty before the first search. */
  asked: string;
  busy: boolean;
  hits: WebHit[];
  steps: WebStep[];
  error: string;
}
/** By chat, as the message is: it is still there after another page was open. */
const searches = keep<Search>({ q: '', asked: '', busy: false, hits: [], steps: [], error: '' });
export const webOpen = keep(false);

const siteOf = (url: string) => {
  try {
    return new URL(url).hostname.replace(/^www\./, '');
  } catch {
    return url;
  }
};

/** A page as it is put into the message, for the agent to go on from. */
export const asText = (hit: WebHit) => ['Web result:', hit.title, hit.about, hit.url].filter(Boolean).join('\n');

const went = (s: WebStep) =>
  s.state === 'answered' ? (s.found ? `found ${s.found}` : 'found nothing') : s.state === 'spare' ? 'was not needed' : s.state === 'resting' ? `is left alone: ${s.why}` : `failed: ${s.why}`;

async function search(chat: string) {
  const asked = searches.get(chat).q.trim();
  if (!asked) return;
  searches.set(chat, (s) => ({ ...s, asked, busy: true, error: '' }));
  let end: Partial<Search>;
  try {
    const { hits, steps = [] } = await api.searchWeb(asked);
    end = { hits, steps };
  } catch (e) {
    end = { hits: [], steps: [], error: String(e) };
  }
  // another was begun meanwhile
  if (searches.get(chat).asked === asked) searches.set(chat, (s) => ({ ...s, ...end, busy: false }));
}

const GlobeIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" aria-hidden>
    <circle cx="8" cy="8" r="6" />
    <path d="M2 8h12M8 2c2 1.8 2.6 3.8 2.6 6S10 12.2 8 14C6 12.2 5.4 10.2 5.4 8S6 3.8 8 2" />
  </svg>
);

export function WebButton({ chat }: { chat: string }) {
  const open = webOpen.use(chat);
  return (
    <button type="button" className={`mic${open ? ' open' : ''}`} title="Search the web beside this chat" aria-label="Search the web" aria-pressed={open} onClick={() => webOpen.set(chat, (o) => !o)}>
      <GlobeIcon />
    </button>
  );
}

/** Beside the chat: search, and put what is useful into the message. */
export function WebPanel({ chat, onPage }: { chat: string; onPage: (page: Page) => void }) {
  const { q, asked, busy, hits, steps, error } = searches.use(chat);
  const [put, setPut] = useState<string[]>([]);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => box.current?.focus(), []);
  const open = (url: string) => (desktop.here ? void api.openPage(url).catch(() => {}) : window.open(url, '_blank', 'noopener'));
  const insert = (hit: WebHit) => {
    words.set(chat, (old) => (old.trim() ? `${old.trimEnd()}\n\n${asText(hit)}` : asText(hit)));
    setPut((all) => [...all, hit.url]);
  };
  return (
    <aside className="web" aria-label="Web">
      <header>
        <b>Web</b>
        <button className="ghost" aria-label="Close the web search" onClick={() => webOpen.set(chat, () => false)}>
          ×
        </button>
      </header>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setPut([]);
          void search(chat);
        }}
      >
        <input ref={box} type="search" aria-label="What to search for" placeholder="Search the web…" value={q} spellCheck={false} onChange={(e) => searches.set(chat, (s) => ({ ...s, q: e.target.value }))} />
        <button className="primary" disabled={!q.trim() || busy}>
          Search
        </button>
      </form>
      <div className="results">
        {!busy && steps.length > 0 && (
          <details className="steps">
            <summary>{steps.filter((s) => s.found).map((s) => `${s.name} ${s.found}`).join(' + ') || 'No engine found anything'}</summary>
            <ul>
              {steps.map((s) => (
                <li key={s.name}>
                  <b>{s.name}</b> {went(s)}
                </li>
              ))}
            </ul>
            <small>Choose the engines, and whether they are asked in turn or all together, in Conduit: AI, Web, How it searches.</small>
          </details>
        )}
        {busy ? (
          <div role="status" aria-label="Searching the web">
            {[0, 1, 2].map((n) => (
              <div key={n} className="coming" />
            ))}
          </div>
        ) : error ? (
          <div className="none" role="alert">
            <b>The search did not work</b>
            <p>{error}</p>
            {/conduit/i.test(error) && <button onClick={() => onPage('conduit')}>Set up Conduit</button>}
          </div>
        ) : hits.length ? (
          hits.map((hit) => (
            <article key={hit.url}>
              <button className="ghost" title={hit.url} onClick={() => open(hit.url)}>
                {hit.title || siteOf(hit.url)}
              </button>
              <small>{[siteOf(hit.url), hit.date].filter(Boolean).join(' · ')}</small>
              {hit.about && <p>{hit.about}</p>}
              <button onClick={() => insert(hit)}>{put.includes(hit.url) ? 'In the message ✓' : 'Put in the chat'}</button>
            </article>
          ))
        ) : (
          <div className="none">
            <b>{asked ? `Nothing was found for “${asked}”` : 'Search the web'}</b>
            <p>{asked ? 'Try other words.' : 'Look something up, and put what is useful into the chat.'}</p>
          </div>
        )}
      </div>
    </aside>
  );
}
