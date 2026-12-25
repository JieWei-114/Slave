import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { size } from '../core/size';
import type { Disk, DiskShare, Place } from '../core/types';
import { type Run, quietly } from '../ui/useDraft';

/** What each is, and what happens if it goes. */
const WHAT: Record<DiskShare['what'], { name: string; about: string; again?: true }> = {
  built: { name: 'Built from your code', about: 'Rust target, node_modules. Building or installing makes it again.', again: true },
  caches: { name: 'Caches and downloads', about: 'Kept to save time. Programs fetch it again when they need it.', again: true },
  files: { name: 'Your own files', about: 'Your folders, without what was built in them.' },
  docker: { name: 'Docker', about: 'Images, containers and their data, all in one file. Clean it up in Docker, not in Finder: databases are in it.' },
  models: { name: 'AI models', about: 'Downloaded models. They can be downloaded again.' },
  apps: { name: 'Apps and tools', about: 'Applications, Homebrew, Rust, Node.' },
  app_data: { name: 'What apps keep', about: 'Settings, chats and records of your apps. Clean up inside each app.' },
  shared: { name: 'System files', about: 'What macOS and apps keep for all users.' },
  swap: { name: 'Memory that did not fit', about: 'Swap. It shrinks when apps close or after a restart.' },
  macos: { name: 'macOS', about: 'The system, its updates and what it starts from.' },
  unseen: { name: 'Not visible to Slave', about: 'Folders macOS keeps closed, and snapshots.' },
};

const FIRST = 12;

const home = (path: string) => path.replace(/^\/Users\/[^/]+/, '~');

function Rows({ places, of, depth, run }: { places: Place[]; of: number; depth: number; run: Run }) {
  const [open, setOpen] = useState<string | null>(null);
  const [all, setAll] = useState(false);
  const shown = all ? places : places.slice(0, FIRST);
  const rest = of - places.reduce((sum, p) => sum + p.size, 0);
  const pad = { paddingLeft: 28 + depth * 20 };
  return (
    <>
      {shown.map((p) => (
        <div key={p.path} className="place">
          <div className="row">
            <button className="ghost" style={pad} disabled={!p.parts.length} aria-expanded={p.parts.length ? open === p.path : undefined}
              title={home(p.path)} onClick={() => setOpen(open === p.path ? null : p.path)}>
              <span className="turn">{p.parts.length ? (open === p.path ? '▾' : '▸') : ''}</span>
              <span className="path">{home(p.name)}</span>
            </button>
            <button className="ghost show" title={`Show ${home(p.path)} in Finder`} onClick={() => run(() => api.showPlace(p.path))}>
              Show
            </button>
            <span>{size(p.size)}</span>
          </div>
          {open === p.path && <Rows places={p.parts} of={p.size} depth={depth + 1} run={run} />}
        </div>
      ))}
      {shown.length < places.length && (
        <div className="row">
          <button className="ghost" style={pad} onClick={() => setAll(true)}>
            <span className="turn" /> {places.length - shown.length} more
          </button>
          <span>{size(places.slice(FIRST).reduce((sum, p) => sum + p.size, 0))}</span>
        </div>
      )}
      {places.length > 0 && rest >= 1024 ** 2 && (
        <div className="row rest">
          <span style={pad}>
            <span className="turn" /> Smaller things together
          </span>
          <span>{size(rest)}</span>
        </div>
      )}
    </>
  );
}

function Shares({ shares, copies, run }: { shares: DiskShare[]; copies: number; run: Run }) {
  const [open, setOpen] = useState<DiskShare['what'] | null>(null);
  const most = Math.max(...shares.map((s) => s.size));
  const again = shares.filter((s) => WHAT[s.what].again).reduce((sum, s) => sum + s.size, 0);
  return (
    <>
      <p>
        <b>{size(again)}</b> of it can be made or fetched again. Slave only shows; it deletes nothing.
        {copies >= 1024 ** 3 && ` ${size(copies)} is counted twice: copies of files that macOS keeps only once.`}
      </p>
      {shares.map((s) => {
        const { name, about, again } = WHAT[s.what];
        const more = s.places.length > 0;
        return (
          <div key={s.what} className="share">
            <button className="ghost" disabled={!more} aria-expanded={more ? open === s.what : undefined}
              onClick={() => setOpen(open === s.what ? null : s.what)}>
              <span className="turn">{more ? (open === s.what ? '▾' : '▸') : ''}</span>
              <span className="about">
                <b>{name}</b>
                {again && <em>can be made again</em>}
                <small>{about}</small>
                <i style={{ width: `${(s.size / most) * 100}%` }} />
              </span>
              <span>{size(s.size)}</span>
            </button>
            {open === s.what && <Rows places={s.places} of={s.size} depth={0} run={run} />}
          </div>
        );
      })}
    </>
  );
}

/** Where all the room on the disk went. */
export function DiskCard({ run }: { run: Run }) {
  const [disk, setDisk] = useState<Disk | null>(null);
  const looking = disk?.looking ?? null;
  useEffect(() => {
    void quietly(run, async () => setDisk(await api.disk()));
  }, [run]);
  useEffect(() => {
    if (looking === null) return;
    const later = setTimeout(() => void quietly(run, async () => setDisk(await api.disk())), 700);
    return () => clearTimeout(later);
  }, [disk, looking, run]);
  if (!disk) return null;
  const { looked, total, free, failed } = disk;
  const used = total - free;
  return (
    <section className="card disk">
      <h2>
        Disk
        <span className="tabs">
          <b>{size(free)}</b> free of {size(total)}
        </span>
      </h2>
      <div className="shares" role="img" aria-label={`${size(used)} of ${size(total)} in use`}>
        <i className="ai" style={{ width: `${(used / total) * 100}%` }} />
      </div>
      <div className="line">
        <span>
          {looking !== null
            ? `Looking… ${size(looking)} of ${size(used)}`
            : looked
              ? `Looked ${new Date(looked.at * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' })}`
              : `${size(used)} is in use. See what it is: this takes about a minute, and macOS may ask you to allow some folders. Only names and sizes are read.`}
        </span>
        <button
          disabled={looking !== null}
          onClick={() =>
            run(async () => {
              await api.lookAtDisk();
              setDisk(await api.disk());
            })
          }
        >
          {looked ? 'Look again' : 'Look through the disk'}
        </button>
      </div>
      {failed && <p className="wrong">{failed}</p>}
      {looked && <Shares shares={looked.shares} copies={looked.copies} run={run} />}
    </section>
  );
}
