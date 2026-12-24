import { useEffect, useState } from 'react';
import { api } from './core/bridge';
import type { Page } from './Sidebar';
import { sum, tightest, tokens, until, usedNow } from './core/state';
import { size } from './core/size';
import type { Agent, Machine, Overview, Spent } from './core/types';

const all = (spent: Spent) => spent.fresh + spent.cached + spent.written;
const gb = (bytes: number) => `${Math.round(bytes / 2 ** 30)} GB`;

function local(agents: Agent[], usage: Overview) {
  const ids = agents.filter((a) => a.offline).map((a) => a.id);
  const rows = usage.spending.filter((s) => ids.includes(s.agent));
  return { week: sum(rows), today: sum(rows.filter((s) => s.day === usage.today)) };
}

/** What the models of this machine did. They have no limit; what they cost is memory. */
export function LocalUse({ agents, usage }: { agents: Agent[]; usage: Overview }) {
  const { today } = local(agents, usage);
  return (
    <p>
      {usage.local === null ? 'No model in memory' : `A model is in memory: ${gb(usage.local)}`}. Today:{' '}
      {tokens(today.fresh)} new, {tokens(today.cached)} again, {tokens(today.written)} written. No limit, and
      nothing to pay.
    </p>
  );
}

const trouble = (problem: string) =>
  /401|expired|sign|log ?in|auth/i.test(problem) ? 'sign in again' : /^(not |this account)/.test(problem) ? problem.replace('this account has ', '') : 'no answer';

/** Always in sight: how much of each plan is left, and what runs on this machine. */
export function UsagePanel({ agents, busy, beat, onPage, onError }: {
  agents: Agent[];
  /** Agents at work: when one ends, there is something new. */
  busy: number;
  /** Moves on when the plans were asked. */
  beat: number;
  onPage: (page: Page) => void;
  onError: (error: string) => void;
}) {
  const [usage, setUsage] = useState<Overview | null>(null);
  const [memory, setMemory] = useState<Machine['memory'] | null>(null);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const look = () => {
      setNow(Date.now());
      api.usage(7).then(setUsage, (e) => onError(String(e)));
      api.memory().then(setMemory, (e) => onError(String(e)));
    };
    look();
    const every = setInterval(look, 30_000);
    return () => clearInterval(every);
  }, [busy, beat, onError]);
  if (!usage) return null;

  const { today, week } = local(agents, usage);
  return (
    <div className="panel" role="group" aria-label="Usage of all agents">
      {['Claude', 'Codex'].map((name) => {
        const plan = usage.plans.find((p) => p.name === name);
        const limit = plan && tightest(plan.limits, now);
        const percent = limit ? usedNow(limit, now) : 0;
        const problem = usage.problems[name];
        const title = plan
          ? `${plan.limits.map((l) => `${l.label}: ${usedNow(l, now)}%`).join(', ')}. Heard ${new Date(plan.at).toLocaleString()}`
          : problem
            ? `${name} says: ${problem}`
            : `Asking ${name}`;
        return (
          <button key={name} title={title} onClick={() => onPage('usage')}>
            <span className="name">{name}</span>
            {limit ? (
              <>
                {percent > 0 && limit.resets_at && <small>{until(limit.resets_at, now)}</small>}
                <meter min={0} max={100} high={80} optimum={0} value={percent} aria-label={`${name} used`} />
                <b className={percent >= 80 ? 'high' : ''}>{percent}%</b>
              </>
            ) : (
              <small>{problem ? trouble(problem) : 'asking…'}</small>
            )}
          </button>
        );
      })}
      {agents.some((a) => a.offline) && (
        <button
          title={`Tokens on this machine. Today ${tokens(all(today))}, 7 days ${tokens(all(week))}. No limit.`}
          onClick={() => onPage('usage')}
        >
          <span className="name">Local</span>
          <small>{usage.local === null ? 'not loaded' : `${gb(usage.local)} in memory`}</small>
          <b>{tokens(all(today))}</b>
        </button>
      )}
      {memory && (
        <button
          title={`Memory: ${size(memory.used)} of ${size(memory.total)}, and ${size(memory.swap)} moved out to the disk. Press to see what uses it`}
          onClick={() => onPage('resources')}
        >
          <span className="name">This Mac</span>
          <small>{size(memory.used)}</small>
          <meter min={0} max={memory.total} high={memory.total * 0.8} optimum={0} value={memory.used} aria-label="Memory used" />
          <b className={memory.used / memory.total >= 0.8 ? 'high' : ''}>{Math.round((memory.used / memory.total) * 100)}%</b>
        </button>
      )}
    </div>
  );
}
