/** What the model studio works with, as the backend tells it. */

export interface Shape {
  layers: number;
  hidden: number;
  ffn: number;
  heads: number;
  kv_heads: number;
  head_dim: number;
  vocab: number;
  tied: boolean;
  /** Of a model with experts: how many in each layer, how wide, and how many a word asks. */
  experts?: number;
  expert_ffn?: number;
  asked?: number;
}

export interface About {
  type: string;
  /** Its layers and widths can be changed. */
  grows: boolean;
  /** Bits a number, when it was made smaller. */
  quantized: number | null;
  bytes: number;
  numbers: number;
  parts: Record<string, number>;
  layers: Record<string, number>[];
  shape: Shape;
  extra: Added[];
  new?: number[];
  licence: string | null;
}

export interface Added {
  layer: number;
  place: 'attn' | 'mlp';
  kind: 'adapter' | 'scale';
  size: number;
}

interface Same {
  most: number;
  same_word: number;
  words: number;
  kl: number;
  /** Loss at what was held back: as it was trained, and as a model of its own. */
  before?: number | null;
  after?: number | null;
  lost?: boolean;
}

export interface Model {
  id: string;
  name: string;
  source: string;
  at: number;
  how: 'given' | 'grown' | 'shrunk' | 'trained';
  from?: string;
  run?: string;
  step?: number;
  plan?: GrowPlan | ShrinkPlan;
  same?: { exact: Same; saved: Same } | Same;
  about: About;
  weighed?: Weighed;
}

/** What a set of examples loses (in loss) without each layer, and how many experts do the work. */
export interface Weighed {
  set: string;
  loss: number;
  rows: number;
  without?: number[];
  experts?: Record<'90' | '95' | '99', number>;
}

/** A layer, or one head of it, turned up or down: 1 is as it is, 0 is off. */
export interface Change {
  layer: number;
  head?: number;
  by: number;
}

type Word = [word: string, share: number];
/** What went on in a model while it read a text. */
export interface Inside {
  model: string;
  words: string[];
  /** What it holds likeliest to come next. */
  next: Word[];
  /** The word it says unchanged: how sure it was of that, and is with the changes. */
  own: [word: string, before: number, now: number];
  /** Before the first layer and after each: the word it leans to, at each of the last places. */
  leans: Word[][];
  /** How sure of the word it says in the end, before the first layer and after each. */
  rises: number[];
  /** By layer and head: how the last word shares its attention among all. */
  looked: number[][][];
  /** How sure it is of that word without the layer, and what it says then. */
  without: [share: number, word: string][];
  /** The same without each head, by layer. */
  heads: number[][];
  plain: string;
  changed: string;
}

export interface ShrinkPlan {
  drop: string;
  ffn?: number;
  kv_heads?: number;
  experts?: number;
}

export interface ExampleSet {
  id: string;
  name: string;
  kind: 'questions' | 'examples';
  at: number;
  count: number;
  held: number;
  about: string;
}

export type Does = 'freeze' | 'train' | 'lora' | 'dora';

export interface TrainRule {
  /** "all", "new", "old", "last 4", "0-3, 7". */
  layers: string;
  parts: string[];
  do: Does;
  /** Of the learning rate. */
  lr_factor: number;
  rank: number;
  scale: number;
  dropout: number;
}

export interface Teacher {
  /** A model's id. */
  model: string;
  /** Its share of what counts; the rest are the examples. */
  soft: number;
  heat: number;
  way: 'forward' | 'reverse' | 'both';
  layers: { student: number; teacher: number }[];
  layer_share: number;
}

export interface Spec {
  steps: number;
  batch: number;
  gather: number;
  longest: number;
  lr: number;
  lr_end: number;
  schedule: 'cosine' | 'linear' | 'constant';
  warmup: number;
  weight_decay: number;
  clip: number;
  beta1: number;
  beta2: number;
  seed: number;
  only_answers: boolean;
  save_memory: boolean;
  check_every: number;
  save_every: number;
  tell_every: number;
  keep: number;
  /** GB; 0: what is free. */
  limit: number;
  rules: TrainRule[];
  teacher?: Teacher | null;
}

export interface Begin {
  run: string;
  step: number;
}

export interface TrainRun {
  id: string;
  name: string;
  model: string;
  set: string;
  at: number;
  spec: Spec;
  begin: Begin | null;
  state: 'running' | 'stopped' | 'done' | 'failed';
  problem: string;
  step: number;
  best: { step: number; loss: number } | null;
  saved: number[];
}

export interface ModelExam {
  id: string;
  model: string;
  set: string;
  prompt: string;
  with_facts: boolean;
  at: number;
  right: number;
  wrong: number;
  unknown: number;
  doubtful: number;
  /** Questions it learned from: they are not counted. */
  seen?: number;
  marks: string;
}

/** A line the program said while it worked. */
export interface Said {
  kind: string;
  step?: number;
  steps?: number;
  state?: string;
  text?: string;
  done?: number;
  total?: number;
  hard?: number | null;
  soft?: number | null;
  layers?: number | null;
  lr?: number;
  /** What the learning rate is multiplied with since the user changed it. */
  rate?: number;
  slope?: number;
  norms?: Record<string, number>;
  by?: Record<string, number> | null;
  seconds?: number;
  words?: number;
  memory?: number;
  trains?: number;
  whole?: number;
  examples?: number;
}

export interface StudioState {
  ready: boolean;
  step: string | null;
  problem: string;
  found: { inside?: Inside; memory?: number; trains?: number; plan?: { cut: number; examples: number; held: number; whole: number } } | null;
  job: { kind: string; about: string; progress: Said | null; ending: boolean } | null;
  models: Model[];
  sets: ExampleSet[];
  runs: TrainRun[];
  exams: ModelExam[];
  verdicts: Record<string, { compared: { with: string; asked: number; gain: number; sure: boolean } | null; why: string | null }>;
  used: string[];
  free: number | null;
}

export interface GrowPlan {
  layers: { at: number; count: number; like: 'before' | 'after' | 'random' }[];
  ffn?: number;
  hidden?: number;
  kv_heads?: number;
  begin: 'random' | 'copy';
  seed: number;
  parts: { layers: string; place: 'attn' | 'mlp'; kind: 'adapter' | 'scale'; size: number }[];
}

export interface Answer {
  question: string;
  right: string;
  told: string;
  mark: 'r' | 'w' | 'u' | 's';
}

/** What a model on Hugging Face is. */
export interface Offered {
  model: string;
  revision: string;
  bytes: number;
  licence: string | null;
  gated: boolean;
}
