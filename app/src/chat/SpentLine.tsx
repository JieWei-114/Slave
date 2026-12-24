import { tokens } from '../core/state';
import type { Spent } from '../core/types';

const WHAT =
  'Tokens really used. New: read for the first time. Again: sent again with each step, much cheaper. Written: the most expensive.';

export function SpentLine({ spent, label }: { spent?: Spent; label?: string }) {
  if (!spent || spent.fresh + spent.cached + spent.written === 0) return null;
  return (
    <span className="count" title={WHAT}>
      {label && `${label} `}
      {tokens(spent.fresh)} new · {tokens(spent.cached)} again · {tokens(spent.written)} written
    </span>
  );
}
