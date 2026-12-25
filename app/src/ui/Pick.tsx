import { pickFolder } from '../core/bridge';
import { folderName } from '../core/state';
import type { Agent, Team } from '../core/types';
import { Field } from './Fields';

/** Not a folder yet: the user is asked for one. */
const OTHER = 'other';
const TEAM = 'team:';

/** Who does the work: one agent, or a team with the agent in charge of it. */
export function PickWho({ label = 'Who', agent, team, agents, teams, none, onChange }: {
  label?: string;
  agent: string;
  team: string;
  agents: Agent[];
  teams: Team[];
  /** What it says when there may be nobody. */
  none?: string;
  onChange: (agent: string, team: string) => void;
}) {
  return (
    <Field label={label}>
      <select
        value={team ? TEAM + team : agent}
        onChange={(e) => {
          const id = e.target.value;
          if (!id.startsWith(TEAM)) return onChange(id, '');
          const picked = teams.find((t) => TEAM + t.id === id);
          if (picked) onChange(picked.lead, picked.id);
        }}
      >
        {none !== undefined && <option value="">{none}</option>}
        <optgroup label="Agents">
          {agents.map((a) => (
            <option key={a.id} value={a.id} disabled={!a.installed}>
              {a.name}
            </option>
          ))}
        </optgroup>
        {teams.length > 0 && (
          <optgroup label="Teams">
            {teams.map((t) => (
              <option key={t.id} value={TEAM + t.id}>
                {t.name}
              </option>
            ))}
          </optgroup>
        )}
      </select>
    </Field>
  );
}

export function PickFolder({ project, folders, onChange }: {
  project: string;
  folders: string[];
  onChange: (project: string) => void;
}) {
  const all = folders.includes(project) || !project ? folders : [project, ...folders];
  return (
    <Field label="Folder">
      <select
        value={project}
        title={project}
        onChange={async (e) => {
          const next = e.target.value === OTHER ? await pickFolder() : e.target.value;
          if (next) onChange(next);
        }}
      >
        {!project && <option value="">Pick…</option>}
        {all.map((f) => (
          <option key={f} value={f}>
            {folderName(f)}
          </option>
        ))}
        <option value={OTHER}>{all.length ? 'Another…' : 'Choose a folder…'}</option>
      </select>
    </Field>
  );
}

/** Some of these, by pressing them. */
export function Toggles({ label, all, chosen, onChange }: {
  label: string;
  all: { id: string; name: string; title?: string }[];
  chosen: string[];
  onChange: (chosen: string[]) => void;
}) {
  return (
    <div className="field wide">
      <span>{label}</span>
      <div className="toggles pick" role="group" aria-label={label}>
        {all.map(({ id, name, title }) => (
          <button
            key={id}
            title={title}
            aria-pressed={chosen.includes(id)}
            onClick={() => onChange(chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id])}
          >
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}
