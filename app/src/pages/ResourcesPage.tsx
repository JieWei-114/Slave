import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { type By, KINDS, percent, shares, size, sorted } from '../core/size';
import type { Disk, Group, Machine } from '../core/types';
import type { Run } from '../ui/useDraft';

const COLUMNS: Record<By, string> = { name: 'Name', cpu: 'CPU', memory: 'Memory' };
const EVERY = 3000;

/** What uses this Mac: every program, the AI ones apart. */
export function ResourcesPage({ run }: { run: Run }) {
  const [machine, setMachine] = useState<Machine | null>(null);
  const [disk, setDisk] = useState<Disk | null>(null);
  const [by, setBy] = useState<By>('memory');
  const [turned, setTurned] = useState(false);
  const [kind, setKind] = useState<Group['kind'] | ''>('');
  const [open, setOpen] = useState<Set<string>>(new Set(['ai Claude Code', "ai Slave's agents"]));
  const [freed, setFreed] = useState<number | null>(null);

  // one look after the other, and none while nobody sees it
  useEffect(() => {
    let later: ReturnType<typeof setTimeout> | undefined;
    let gone = false;
    const look = async () => {
      if (!document.hidden) await run(async () => setMachine(await api.machine()));
      if (!gone) later = setTimeout(look, EVERY);
    };
    void look();
    void run(async () => setDisk(await api.disk()));
    return () => {
      gone = true;
      clearTimeout(later);
    };
  }, [run]);
  if (!machine) return <div className="page" />;

  const { memory, cores, groups } = machine;
  const shown = sorted(kind ? groups.filter((g) => g.kind === kind) : groups, by, turned);
  const toggle = (id: string) =>
    setOpen((old) => {
      const next = new Set(old);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  return (
    <div className="page resources">
      <header>
        <h1>Resources</h1>
      </header>
      <section className="card">
        <h2>
          Memory
          <span className="tabs">
            <b>{size(memory.used)}</b> of {size(memory.total)}
          </span>
        </h2>
        <div className="shares" role="img" aria-label={`${size(memory.used)} of ${size(memory.total)} in use`}>
          {shares(machine).map((s) => (
            <i key={s.kind} className={s.kind} style={{ width: `${s.percent}%` }} />
          ))}
        </div>
        <div className="legend">
          {shares(machine).map((s) => (
            <span key={s.kind}>
              <i className={s.kind} />
              {KINDS[s.kind]} <b>{size(s.sum)}</b>
            </span>
          ))}
        </div>
        <p className={memory.swap > memory.total / 4 ? 'wrong' : ''}>
          Another {size(memory.swap)} did not fit and lies on the disk (swap).
          {memory.swap > memory.total / 4 && ' That makes everything slow: close what you do not need.'}
        </p>
        <div className="line">
          <span>{freed === null ? 'Agents and models of Slave that rest now' : freed ? `Ended ${freed}` : 'Nothing was resting'}</span>
          <button
            title="Their chats stay, and go on with your next message"
            onClick={() =>
              run(async () => {
                setFreed(await api.freeMemory());
                setMachine(await api.machine());
              })
            }
          >
            Free their memory
          </button>
        </div>
      </section>

      <section className="card">
        <h2>
          What uses it
          <span className="tabs">
            {(['', 'ai', 'app', 'system'] as const).map((id) => (
              <button key={id} aria-pressed={kind === id} onClick={() => setKind(id)}>
                {id ? KINDS[id] : 'All'}
              </button>
            ))}
          </span>
        </h2>
        <table>
          <thead>
            <tr>
              {(Object.keys(COLUMNS) as By[]).map((id) => (
                <th key={id} aria-sort={by !== id ? undefined : (id === 'name') !== turned ? 'ascending' : 'descending'}>
                  <button
                    className="ghost"
                    title={id === 'cpu' ? `100% is one of ${cores} cores` : undefined}
                    onClick={() => {
                      setTurned(by === id && !turned);
                      setBy(id);
                    }}
                  >
                    {COLUMNS[id]} {by === id && ((id === 'name') !== turned ? '↑' : '↓')}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          {shown.map((g) => {
            const id = `${g.kind} ${g.name}`;
            // one part of the same name says nothing more
            const more = g.parts.length > 1 || (g.kind === 'ai' && g.parts[0]?.name !== g.name);
            const isOpen = more && open.has(id);
            return (
              <tbody key={id}>
                <tr>
                  <td>
                    <button className="ghost" disabled={!more} aria-expanded={more ? isOpen : undefined} onClick={() => toggle(id)}>
                      <span className="turn">{more ? (isOpen ? '▾' : '▸') : ''}</span>
                      <i className={g.kind} title={KINDS[g.kind]} />
                      <b>{g.name}</b>
                    </button>
                  </td>
                  <td>{percent(g.cpu)}</td>
                  <td>{size(g.memory)}</td>
                </tr>
                {isOpen &&
                  sorted(g.parts, by, turned).map((p) => (
                    <tr key={p.name} className="part">
                      <td>
                        {p.name}
                        {p.processes > 1 && <small> {p.processes} processes</small>}
                      </td>
                      <td>{percent(p.cpu)}</td>
                      <td>{size(p.memory)}</td>
                    </tr>
                  ))}
              </tbody>
            );
          })}
        </table>
      </section>

      {disk && (
        <section className="card">
          <h2>
            Disk
            <span className="tabs">
              <b>{size(disk.free)}</b> free of {size(disk.total)}
            </span>
          </h2>
          <p>What AI keeps on it.</p>
          <table>
            <tbody>
              {disk.stored.map((s) => (
                <tr key={s.name}>
                  <td>{s.name}</td>
                  <td>{size(s.size)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      )}
    </div>
  );
}
