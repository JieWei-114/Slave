import { useEffect, useState } from 'react';
import { api, pickFolder } from '../core/bridge';
import { ACCESS, home } from '../core/state';
import type { Access, Folder } from '../core/types';
import { type Run, quietly } from '../ui/useDraft';

/** Who may see which folder: one place for all of them. */
export function FoldersPage({ run }: { run: Run }) {
  const [folders, setFolders] = useState<Folder[] | null>(null);
  useEffect(() => {
    void quietly(run, async () => setFolders(await api.folders()));
  }, [run]);
  if (!folders) return null;
  const set = (path: string, access: Access) => run(async () => setFolders(await api.setFolder(path, access)));

  return (
    <div className="page">
      <header>
        <h1>Folders</h1>
        <p>
          Who may see what is in a folder. It holds wherever an agent works: a closed folder inside an open one stays
          closed. macOS and Codex enforce it, not a request to the agent. If it was
          committed to git, the repository around it still has its history: close that too.
        </p>
      </header>
      <section className="card folders">
        {folders.map(({ path, access, by }) => (
          <div key={path} className="line">
            <span>
              <b>{path.split('/').pop()}</b>
              <small>{home(path)}</small>
            </span>
            {by ? (
              <small>
                {ACCESS[access].name}, as {home(by)}
              </small>
            ) : (
              <select
                aria-label={`Who may see ${path}`}
                value={access}
                className={access}
                onChange={(e) => void set(path, e.target.value as Access)}
              >
                {(Object.keys(ACCESS) as Access[]).map((id) => (
                  <option key={id} value={id}>
                    {ACCESS[id].name}
                  </option>
                ))}
              </select>
            )}
          </div>
        ))}
        {!folders.length && <p>No folder yet.</p>}
      </section>
      <button
        onClick={async () => {
          const folder = await pickFolder();
          if (folder) await set(folder, 'none');
        }}
      >
        Close a folder
      </button>
      <section className="card">
        {(Object.keys(ACCESS) as Access[]).map((id) => (
          <p key={id}>
            <b>{ACCESS[id].name}:</b> {ACCESS[id].about}
          </p>
        ))}
      </section>
    </div>
  );
}
