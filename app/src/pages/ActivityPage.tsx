import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { folderName } from '../core/state';
import type { Did } from '../core/types';
import { type Run, quietly } from '../ui/useDraft';

/** What was changed and run, by whom, and who allowed it. */
export function ActivityPage({ run, beat, onOpen }: { run: Run; beat: number; onOpen: (chat: string) => void }) {
  const [words, setWords] = useState('');
  const [list, setList] = useState<Did[] | null>(null);
  useEffect(() => {
    let old = false;
    const wait = setTimeout(
      () =>
        void quietly(run, async () => {
          const next = await api.activity(words);
          if (!old) setList(next);
        }),
      150,
    );
    return () => {
      old = true;
      clearTimeout(wait);
    };
  }, [words, beat, run]);

  const dayOf = (did: Did) => new Date(did.at).toLocaleDateString();
  const days = [...new Set(list?.map(dayOf))];
  return (
    <div className="page">
      <header>
        <h1>Activity</h1>
        <p>
          Every file changed, command run and thing sent, and who allowed it, here or from a phone. It stays when a chat is
          deleted. Reading is not listed.
        </p>
      </header>
      <input
        type="search"
        aria-label="Filter"
        placeholder="Filter: an agent, a folder, a command, failed…"
        value={words}
        onChange={(e) => setWords(e.target.value)}
      />
      {days.map((day) => (
        <section key={day} className="card log">
          <h2>{day}</h2>
          {list?.filter((did) => dayOf(did) === day).map((did) => (
            <div key={did.id}>
              <span>{new Date(did.at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</span>
              <b>{did.who}</b>
              <span>{did.what}</span>
              <small className={did.result.replace(' ', '-')}>{did.result}</small>
              {did.chat ? (
                <button className="ghost" title={did.folder} onClick={() => onOpen(did.chat)}>
                  {folderName(did.folder)}
                </button>
              ) : (
                <small title={did.folder}>{folderName(did.folder)}</small>
              )}
            </div>
          ))}
        </section>
      ))}
      {list && !list.length && <p>{words ? 'Nothing found.' : 'Nothing yet.'}</p>}
    </div>
  );
}
