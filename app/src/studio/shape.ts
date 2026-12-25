import type { About, Does, GrowPlan, Shape, ShrinkPlan, Spec, TrainRule } from './types';

/** The parts of a layer, in the order what is read goes through them. */
export const IN_LAYER = ['q_proj', 'k_proj', 'v_proj', 'o_proj', 'gate_proj', 'up_proj', 'down_proj', 'norm', 'adapter', 'scale'];
export const OUTSIDE = ['embed', 'final_norm', 'head'];
export const PARTS: Record<string, { name: string; about: string }> = {
  q_proj: { name: 'Query', about: 'Attention: what each word looks for' },
  k_proj: { name: 'Key', about: 'Attention: what each word offers to be found by' },
  v_proj: { name: 'Value', about: 'Attention: what is taken from a word that was found' },
  o_proj: { name: 'Output', about: 'Attention: puts what was found back into the stream' },
  gate_proj: { name: 'Gate', about: 'Feed-forward: decides which of the features count' },
  up_proj: { name: 'Up', about: 'Feed-forward: looks for features. Much of what a model knows is here' },
  down_proj: { name: 'Down', about: 'Feed-forward: puts what was recalled back into the stream' },
  norm: { name: 'Norm', about: 'Keeps the numbers in range' },
  adapter: { name: 'Adapter', about: 'A small module that was added' },
  scale: { name: 'Scale', about: 'A factor for each number, that was added' },
  embed: { name: 'Embedding', about: 'Words into numbers' },
  final_norm: { name: 'Last norm', about: 'Keeps what leaves the last layer in range' },
  head: { name: 'Head', about: 'Numbers into words' },
};
const LORA = ['q_proj', 'k_proj', 'v_proj', 'o_proj', 'gate_proj', 'up_proj', 'down_proj'];
export const canLora = (part: string) => LORA.includes(part);

/** The layers that "all", "new", "old", "last 4" or "0-3, 7" name; a text says what is wrong. */
export function layersOf(text: string, count: number, fresh: number[]): number[] | string {
  const all = Array.from({ length: count }, (_, n) => n);
  const chosen = new Set<number>();
  for (const raw of text.toLowerCase().split(',')) {
    const piece = raw.trim();
    const some = piece.match(/^(first|last)\s+(\d+)$/);
    const range = piece.match(/^(\d+)(?:\s*-\s*(\d+))?$/);
    let found: number[];
    if (piece === 'all') found = all;
    else if (piece === 'new') found = fresh;
    else if (piece === 'old') found = all.filter((n) => !fresh.includes(n));
    else if (some) found = some[1] === 'first' ? all.slice(0, Number(some[2])) : all.slice(Math.max(count - Number(some[2]), 0));
    else if (range) {
      const [from, to] = [Number(range[1]), Number(range[2] ?? range[1])];
      if (to >= count) return `Layers go from 0 to ${count - 1}`;
      found = all.slice(from, to + 1);
    } else return 'Write all, new, old, last 4, or 0-3, 7';
    found.forEach((n) => chosen.add(n));
  }
  return [...chosen].sort((a, b) => a - b);
}

/** What becomes of each part of each layer: the last rule that names it decides. */
export function planned(about: About, rules: TrainRule[]): Map<string, TrainRule> {
  const found = new Map<string, TrainRule>();
  for (const rule of rules) {
    const layers = layersOf(rule.layers, about.shape.layers, about.new ?? []);
    if (typeof layers === 'string') continue;
    for (const part of rule.parts) {
      if (OUTSIDE.includes(part)) {
        if (about.parts[part]) found.set(part, rule);
        continue;
      }
      for (const n of layers) if (about.layers[n]?.[part]) found.set(`${n}:${part}`, rule);
    }
  }
  return found;
}

/** What goes into a part, and what comes out. */
function sides(part: string, s: Shape): [number, number] {
  const sides: Record<string, [number, number]> = {
    q_proj: [s.hidden, s.heads * s.head_dim],
    k_proj: [s.hidden, s.kv_heads * s.head_dim],
    v_proj: [s.hidden, s.kv_heads * s.head_dim],
    o_proj: [s.heads * s.head_dim, s.hidden],
    down_proj: [s.ffn, s.hidden],
  };
  return sides[part] ?? [s.hidden, s.ffn];
}

/** How many numbers learn. */
export function learning(about: About, plan: Map<string, TrainRule>): number {
  let sum = 0;
  for (const [key, rule] of plan) {
    const [layer, part] = key.includes(':') ? key.split(':') : [null, key];
    const whole = layer === null ? (about.parts[part!] ?? 0) : (about.layers[Number(layer)]?.[part!] ?? 0);
    if (rule.do === 'train') sum += whole;
    else if (rule.do !== 'freeze' && canLora(part!)) {
      const [into, out] = sides(part!, about.shape);
      sum += rule.rank * (into + out) + (rule.do === 'dora' ? out : 0);
    }
  }
  return sum;
}

/** The shape after growing, and how many numbers it has. */
export function grown(about: About, plan: GrowPlan): { shape: Shape; numbers: number; wrong: string } {
  const s = about.shape;
  const more = plan.layers.reduce((n, l) => n + l.count, 0);
  const kv = plan.kv_heads ?? s.kv_heads;
  const shape = {
    ...s,
    layers: s.layers + more,
    hidden: plan.hidden ?? s.hidden,
    ffn: plan.ffn ?? s.ffn,
    kv_heads: kv,
    heads: kv * (s.heads / s.kv_heads),
  };
  const wrong =
    plan.layers.some((l) => l.at < 0 || l.at > s.layers || l.count < 1 || l.count > 64)
      ? `New layers go before layer 0 to ${s.layers}, 1 to 64 at a time`
      : shape.hidden < s.hidden || shape.ffn < s.ffn || shape.kv_heads < s.kv_heads
        ? 'It can only become larger'
        : about.type === 'qwen2' && shape.hidden !== shape.heads * s.head_dim
          ? `In a Qwen 2 model the hidden size is ${s.head_dim} for each head: ${(shape.heads * s.head_dim).toLocaleString()} with ${shape.heads} heads`
          : '';
  const { hidden: h, ffn, head_dim: d } = shape;
  const layer = 2 * h * shape.heads * d + 2 * h * shape.kv_heads * d + 3 * h * ffn + 2 * h;
  let numbers = shape.layers * layer + s.vocab * h * (s.tied ? 1 : 2) + h;
  for (const part of plan.parts) {
    const layers = layersOf(part.layers, shape.layers, newLayers(plan));
    if (typeof layers === 'string') return { shape, numbers, wrong: wrong || layers };
    numbers += layers.length * (part.kind === 'adapter' ? 2 * h * part.size : h);
  }
  return { shape, numbers, wrong };
}

/** The shape after making it smaller, and how many numbers it has. */
export function shrunk(about: About, plan: ShrinkPlan): { layers: number; numbers: number; wrong: string } {
  const s = about.shape;
  const gone = plan.drop.trim() ? layersOf(plan.drop, s.layers, about.new ?? []) : [];
  if (typeof gone === 'string') return { layers: s.layers, numbers: about.numbers, wrong: gone };
  const layers = s.layers - gone.length;
  const stay = (what: string, now: number, wanted: number | undefined, least = 1) =>
    wanted !== undefined && (wanted < least || wanted >= now) ? `There are ${now.toLocaleString()} ${what}: ${least} to ${(now - 1).toLocaleString()} can stay` : '';
  const wrong =
    (layers < 1 && 'At least one layer has to stay') ||
    stay('features', s.ffn, plan.ffn) ||
    stay('groups of heads', s.kv_heads, plan.kv_heads) ||
    stay('experts', s.experts ?? 0, plan.experts, s.asked) ||
    '';
  let numbers = about.numbers - gone.reduce((sum, n) => sum + Object.values(about.layers[n]!).reduce((a, b) => a + b, 0), 0);
  numbers -= layers * 3 * s.hidden * (s.ffn - (plan.ffn ?? s.ffn));
  const heads = s.kv_heads - (plan.kv_heads ?? s.kv_heads);
  numbers -= layers * heads * 2 * s.hidden * s.head_dim * (1 + s.heads / s.kv_heads);
  numbers -= layers * ((s.experts ?? 0) - (plan.experts ?? s.experts ?? 0)) * s.hidden * (3 * (s.expert_ffn ?? 0) + 1);
  return { layers, numbers, wrong };
}

/** Which numbers the new layers get. */
export function newLayers(plan: GrowPlan): number[] {
  const found: number[] = [];
  let before = 0;
  for (const one of [...plan.layers].sort((a, b) => a.at - b.at)) {
    for (let n = 0; n < one.count; n++) found.push(one.at + before + n);
    before += one.count;
  }
  return found;
}

export const rule = (layers: string, parts: string[], does: Does): TrainRule => ({
  layers,
  parts,
  do: does,
  lr_factor: 1,
  rank: 8,
  scale: 2,
  dropout: 0,
});

/** Ready ways to train, to begin from. */
export const WAYS: Record<string, { name: string; about: string; rules: TrainRule[]; lr: number; fits: (about: About) => boolean }> = {
  small: {
    name: 'A small change (LoRA)',
    about: 'Small modules beside the weights learn; the weights stay. Little memory, hard to spoil',
    rules: [rule('all', ['q_proj', 'v_proj', 'up_proj', 'down_proj'], 'lora')],
    lr: 1e-4,
    fits: () => true,
  },
  fresh: {
    name: 'The new layers only',
    about: 'What was there stays to the last digit; only layers you added learn',
    rules: [rule('new', IN_LAYER, 'train')],
    lr: 2e-4,
    fits: (about) => !!about.new?.length && !about.quantized,
  },
  modules: {
    name: 'The added modules only',
    about: 'Only the adapters and scales you added learn',
    rules: [rule('all', ['adapter', 'scale'], 'train')],
    lr: 1e-3,
    fits: (about) => about.extra.length > 0,
  },
  whole: {
    name: 'Everything',
    about: 'All weights learn. The most can change, and be forgotten; takes the most memory',
    rules: [rule('all', [...IN_LAYER, ...OUTSIDE], 'train')],
    lr: 2e-5,
    fits: (about) => !about.quantized,
  },
};

export const SPEC: Spec = {
  steps: 200,
  batch: 2,
  gather: 1,
  longest: 512,
  lr: 1e-4,
  lr_end: 0,
  schedule: 'cosine',
  warmup: 10,
  weight_decay: 0.01,
  clip: 1,
  beta1: 0.9,
  beta2: 0.999,
  seed: 0,
  only_answers: true,
  save_memory: true,
  check_every: 50,
  save_every: 50,
  tell_every: 5,
  keep: 3,
  limit: 0,
  rules: WAYS.small!.rules,
  teacher: null,
};

export const count = (n: number) =>
  n >= 1e9 ? `${(n / 1e9).toFixed(2)} B` : n >= 1e6 ? `${(n / 1e6).toFixed(n < 1e7 ? 1 : 0)} M` : n >= 1e3 ? `${Math.round(n / 1e3)} K` : String(n);

/** Short, whatever its size. */
export const short = (n: number) => (n !== 0 && (Math.abs(n) < 0.001 || Math.abs(n) >= 1e5) ? n.toExponential(1) : String(Number(n.toPrecision(3))));
