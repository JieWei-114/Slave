import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import { sum, tokens, usedNow } from '../core/state';
import { LocalUse } from '../UsagePanel';
import type { Agent, Overview, Spent } from '../core/types';
import { type Run, quietly } from '../ui/useDraft';

const RANGES = { 1: 'Today', 7: '7 days', 30: '30 days' };

function Row({ name, spent, head }: { name: string; spent: Spent; head?: boolean }) {
  const Name = head ? 'th' : 'td';
  return (
    <tr>
      <Name>{name}</Name>
      <td>{tokens(spent.fresh)}</td>
      <td>{tokens(spent.cached)}</td>
      <td>{tokens(spent.written)}</td>
    </tr>
  );
}

export function UsagePage({ agents, run, beat }: { agents: Agent[]; run: Run; beat: number }) {
  const [days, setDays] = useState(7);
  const [usage, setUsage] = useState<Overview | null>(null);
  useEffect(() => {
    void quietly(run, async () => setUsage(await api.usage(days)));
  }, [days, run, beat]);
  if (!usage) return null;

  const { spending, plans } = usage;
  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  const used = [...new Set(spending.map((s) => s.agent))]
    .map((id) => ({ id, spent: sum(spending.filter((s) => s.agent === id)) }))
    .sort((a, b) => b.spent.written - a.spent.written);
  const dates = [...new Set(spending.map((s) => s.day))];

  return (
    <div className="page">
      <header>
        <h1>Usage</h1>
        <p>How much of each plan is used, as its agent last said.</p>
      </header>
      {Object.entries(usage.problems).map(([plan, why]) => (
        <p key={plan} className="wrong">
          {plan} could not be asked: {why}
        </p>
      ))}
      {plans.map((plan) => (
        <section key={plan.name} className="card">
          <h2>
            {plan.name} <small>heard {new Date(plan.at).toLocaleString()}</small>
          </h2>
          {plan.limits.map((l) => {
            const over = l.resets_at !== null && l.resets_at * 1000 < Date.now();
            const percent = usedNow(l, Date.now());
            return (
              <div key={l.label} className="limit">
                <span>{l.label}</span>
                <meter min={0} max={100} high={80} optimum={0} value={percent} aria-label={`${plan.name} ${l.label}`} />
                <b>{percent}%</b>
                <small>
                  {over
                    ? 'has started again since'
                    : l.resets_at && `starts again ${new Date(l.resets_at * 1000).toLocaleString()}`}
                </small>
              </div>
            );
          })}
        </section>
      ))}
      <section className="card">
        <h2>On this machine</h2>
        <LocalUse agents={agents} usage={usage} />
      </section>
      <section className="card">
        <h2>
          Tokens
          <span className="tabs">
            {Object.entries(RANGES).map(([n, label]) => (
              <button key={n} aria-pressed={days === Number(n)} onClick={() => setDays(Number(n))}>
                {label}
              </button>
            ))}
          </span>
        </h2>
        <p>
          New is read for the first time. Again is sent once more with every step, at a small part of the
          price. Written costs the most. Helpers and exercises are counted.
        </p>
        {used.length === 0 ? (
          <p>Nothing used.</p>
        ) : (
          <div className="wide">
            <table>
              <thead>
                <tr>
                  <th>Agent</th>
                  <th>New</th>
                  <th>Again</th>
                  <th>Written</th>
                </tr>
              </thead>
              <tbody>
                {used.map((a) => (
                  <Row key={a.id} name={name(a.id)} spent={a.spent} />
                ))}
                <Row name="All" spent={sum(spending)} head />
              </tbody>
              {dates.length > 1 && (
                <tbody>
                  {dates.map((day) => (
                    <Row key={day} name={day} spent={sum(spending.filter((s) => s.day === day))} />
                  ))}
                </tbody>
              )}
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
