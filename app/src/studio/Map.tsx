import { count, IN_LAYER, OUTSIDE, PARTS } from './shape';
import type { About, TrainRule } from './types';

const NAMES = { freeze: 'Stays as it is', lora: 'LoRA', dora: 'DoRA', train: 'Learns whole' } as const;

/** Every part of every layer, and what becomes of it. Pressing one switches it. */
export function LayerMap({ about, plan, onPick }: {
  about: About;
  plan?: Map<string, TrainRule>;
  onPick?: (part: string, layer: number | null) => void;
}) {
  const rows = IN_LAYER.filter((part) => about.layers.some((l) => l[part]));
  const outside = OUTSIDE.filter((part) => about.parts[part]);
  const added = (n: number) => !!about.new?.includes(n);
  // each fourth and each added one, unless two would touch
  const named = (n: number) => (added(n) ? !added(n - 1) : n % 4 === 0 && !added(n - 1) && !added(n + 1));
  const does = (key: string) => plan?.get(key)?.do ?? 'freeze';
  const cell = (part: string, layer: number | null, size: number) => {
    const key = layer === null ? part : `${layer}:${part}`;
    const text = `${layer === null ? '' : `Layer ${layer}, `}${PARTS[part]?.name ?? part}: ${count(size)} numbers${plan ? ` · ${NAMES[does(key)]}` : ''}`;
    return onPick ? (
      <button key={key} className={does(key)} title={text} aria-label={text} onClick={() => onPick(part, layer)} />
    ) : (
      <i key={key} className={does(key)} title={text} />
    );
  };
  return (
    <div className="layer-map wide">
      <div style={{ gridTemplateColumns: `88px repeat(${about.layers.length}, minmax(6px, 1fr))` }}>
        <span>Layer</span>
        {about.layers.map((_, n) => (
          <small key={n} className={added(n) ? 'added' : ''} title={added(n) ? `Layer ${n}, added` : `Layer ${n}`}>
            {named(n) ? n : ''}
          </small>
        ))}
        {rows.map((part) => [
          <span key={part} title={PARTS[part]?.about}>
            {PARTS[part]?.name ?? part}
          </span>,
          ...about.layers.map((l, n) => (l[part] ? cell(part, n, l[part]!) : <i key={`${n}:${part}`} className="none" />)),
        ])}
      </div>
      {outside.length > 0 && (
        <p>
          Outside of the layers:{' '}
          {outside.map((part) => (
            <span key={part} className="outside" title={PARTS[part]?.about}>
              {cell(part, null, about.parts[part]!)} {PARTS[part]!.name}
            </span>
          ))}
        </p>
      )}
      {plan && (
        <p className="map-legend">
          {(Object.keys(NAMES) as (keyof typeof NAMES)[]).map((d) => (
            <span key={d}>
              <i className={d} /> {NAMES[d]}
            </span>
          ))}
        </p>
      )}
    </div>
  );
}
