import { type PointerEvent, useState } from 'react';
import { short } from './shape';

export interface Line {
  name: string;
  color: 'one' | 'two' | 'three';
  points: { x: number; y: number }[];
}

const [W, H, LEFT, BOTTOM, TOP] = [720, 220, 52, 24, 10];

/** Four or five round numbers from the least to the most. */
function ticks(least: number, most: number): number[] {
  const raw = (most - least || 1) / 4;
  const ten = 10 ** Math.floor(Math.log10(raw));
  const by = [1, 2, 5, 10].map((n) => n * ten).find((n) => n >= raw)!;
  const found = [];
  for (let n = Math.ceil(least / by); n * by <= most + by * 1e-9; n++) found.push(n * by);
  return found;
}

/** Lines over the steps of a run, with what they are at where the pointer is. */
export function Chart({ title, lines, mark }: { title: string; lines: Line[]; mark?: number }) {
  const [at, setAt] = useState<number | null>(null);
  const shown = lines.filter((l) => l.points.length);
  const all = shown.flatMap((l) => l.points);
  if (all.length < 2) return null;
  const xs = all.map((p) => p.x);
  const ys = all.map((p) => p.y);
  const [x0, x1] = [Math.min(...xs), Math.max(...xs)];
  const [y0, y1] = [Math.min(0, ...ys), Math.max(...ys) * 1.05 || 1];
  const x = (v: number) => LEFT + ((v - x0) / (x1 - x0 || 1)) * (W - LEFT - 12);
  const y = (v: number) => TOP + (1 - (v - y0) / (y1 - y0)) * (H - TOP - BOTTOM);
  const move = (e: PointerEvent<SVGSVGElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    const v = x0 + ((((e.clientX - box.left) / box.width) * W - LEFT) / (W - LEFT - 12)) * (x1 - x0);
    setAt(xs.reduce((best, one) => (Math.abs(one - v) < Math.abs(best - v) ? one : best)));
  };
  const near = (l: Line) => l.points.findLast((p) => p.x <= at!);
  return (
    <figure className="chart">
      <figcaption>
        <b>{title}</b>
        {shown.map((l) => (
          <span key={l.name}>
            <i className={l.color} />
            {l.name}
            {at !== null && near(l) && <b>{short(near(l)!.y)}</b>}
          </span>
        ))}
        {at !== null && <span>at step {at}</span>}
      </figcaption>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={title} onPointerMove={move} onPointerLeave={() => setAt(null)}>
        {ticks(y0, y1).map((v) => (
          <g key={v}>
            <line className="grid" x1={LEFT} x2={W - 12} y1={y(v)} y2={y(v)} />
            <text x={LEFT - 8} y={y(v) + 4} textAnchor="end">
              {short(v)}
            </text>
          </g>
        ))}
        {ticks(x0, x1)
          .filter(Number.isInteger)
          .map((v) => (
            <text key={v} x={x(v)} y={H - 6} textAnchor="middle">
              {v}
            </text>
          ))}
        {mark !== undefined && mark >= x0 && (
          <g>
            <line className="best" x1={x(mark)} x2={x(mark)} y1={TOP} y2={H - BOTTOM} />
            <text x={x(mark) + (x(mark) > W - 60 ? -5 : 5)} y={TOP + 10} textAnchor={x(mark) > W - 60 ? 'end' : 'start'}>
              best
            </text>
          </g>
        )}
        {shown.map((l) => (
          <polyline key={l.name} className={l.color} points={l.points.map((p) => `${x(p.x)},${y(p.y)}`).join(' ')} />
        ))}
        {at !== null && (
          <g>
            <line className="cross" x1={x(at)} x2={x(at)} y1={TOP} y2={H - BOTTOM} />
            {shown.map((l) => near(l) && <circle key={l.name} className={l.color} cx={x(near(l)!.x)} cy={y(near(l)!.y)} r={4} />)}
          </g>
        )}
      </svg>
    </figure>
  );
}
