import { useEffect, useState } from 'react';
import { api, pickFolder } from '../core/bridge';
import type { Agent, Team } from '../core/types';
import { Field, Fold, SaveBar, Text } from '../ui/Fields';
import { Toggles } from '../ui/Pick';
import { type Run, saved, useDraft, quietly } from '../ui/useDraft';

function Form({ teams, agents, onSave, onBegin }: {
  teams: Team[];
  agents: Agent[];
  onSave: (teams: Team[]) => void;
  onBegin: (team: string) => void;
}) {
  const { draft, setDraft, changed, undo } = useDraft('teams', teams);
  const [open, setOpen] = useState(-1);
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  return (
    <>
      {draft.length > 0 && (
        <section className="card folds">
          {draft.map((team, at) => {
            const set = (next: Partial<Team>) => setDraft(draft.with(at, { ...team, ...next }));
            return (
              <Fold
                key={team.id || `new ${at}`}
                name={team.name || 'New team'}
                about={`${name(team.lead)} with ${team.members.map(name).join(', ') || 'nobody yet'}${team.about && ` · ${team.about}`}`}
                open={open === at}
                onToggle={() => setOpen(open === at ? -1 : at)}
              >
                <Field label="Name">
                  <input value={team.name} placeholder="Research" onChange={(e) => set({ name: e.target.value })} />
                </Field>
                <Field label="In charge (you talk to this one)">
                  <select
                    value={team.lead}
                    onChange={(e) => set({ lead: e.target.value, members: team.members.filter((m) => m !== e.target.value) })}
                  >
                    {agents.map((a) => (
                      <option key={a.id} value={a.id} disabled={!a.installed || !a.leads}>
                        {a.name}
                      </option>
                    ))}
                  </select>
                </Field>
                <Toggles
                  label="Works with"
                  all={agents.filter((a) => a.id !== team.lead)}
                  chosen={team.members}
                  onChange={(members) => set({ members })}
                />
                <Field label="What it is for" wide>
                  <Text value={team.about} onChange={(about) => set({ about })} />
                </Field>
                <div className="wide actions">
                  <button disabled={!team.id || changed} title={changed ? 'Save first' : ''} onClick={() => onBegin(team.id)}>
                    Start a chat…
                  </button>
                  <button
                    onClick={() => {
                      setDraft(draft.filter((_, n) => n !== at));
                      setOpen(-1);
                    }}
                  >
                    Remove this team
                  </button>
                </div>
              </Fold>
            );
          })}
        </section>
      )}
      <button
        onClick={() => {
          const lead = agents.find((a) => a.installed && a.leads) ?? agents[0];
          setDraft([...draft, { id: '', name: '', about: '', lead: lead?.id ?? '', members: [] }]);
          setOpen(draft.length);
        }}
      >
        Add a team
      </button>
      <SaveBar changed={changed} onUndo={undo} onSave={() => onSave(draft)} />
    </>
  );
}

export function TeamsPage({ agents, run, onOpen }: { agents: Agent[]; run: Run; onOpen: (chat: string) => void }) {
  const [teams, setTeams] = useState<Team[] | null>(null);
  useEffect(() => {
    void quietly(run, async () => setTeams(await api.teams()));
  }, [run]);
  return (
    <div className="page">
      <header>
        <h1>Teams</h1>
        <p>
          Agents that work together. The one in charge gives parts of the work to the others; they can ask each other
          while they work. Each brings its own role, which you write under Agents.
        </p>
      </header>
      {teams && (
        <Form
          teams={teams}
          agents={agents}
          onSave={(next) => run(async () => setTeams(saved(await api.setTeams(next))))}
          onBegin={(team) =>
            run(async () => {
              const folder = await pickFolder();
              if (folder) onOpen((await api.createWith(folder, team)).id);
            })
          }
        />
      )}
    </div>
  );
}
