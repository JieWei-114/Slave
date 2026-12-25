import { Field, NumberBox, Remove } from '../ui/Fields';
import { Toggles } from '../ui/Pick';
import { LayerMap } from './Map';
import { canLora, IN_LAYER, layersOf, OUTSIDE, PARTS, planned, rule } from './shape';
import type { About, Does, Model, Spec, Teacher, TrainRule } from './types';

const DOES: Record<Does, string> = { lora: 'Learns through LoRA', dora: 'Learns through DoRA', train: 'Learns whole', freeze: 'Stays as it is' };

function Rule({ one, about, onChange, onRemove }: { one: TrainRule; about: About; onChange: (one: TrainRule) => void; onRemove: () => void }) {
  const set = (change: Partial<TrainRule>) => onChange({ ...one, ...change });
  const there = [...IN_LAYER, ...OUTSIDE].filter((part) => about.parts[part] || about.layers.some((l) => l[part]));
  const small = one.do === 'lora' || one.do === 'dora';
  const layers = layersOf(one.layers, about.shape.layers, about.new ?? []);
  const cannot = one.parts.filter((p) => (small && !canLora(p)) || (one.do === 'train' && about.quantized && canLora(p)));
  return (
    <div className="rule wide">
      <div className="rule-head">
        <Field label="In layers">
          <input
            value={one.layers}
            aria-invalid={typeof layers === 'string'}
            title="all, new, old, first 4, last 4, or 0-3, 7"
            onChange={(e) => set({ layers: e.target.value })}
          />
        </Field>
        <Field label="These parts">
          <select value={one.do} onChange={(e) => set({ do: e.target.value as Does })}>
            {(Object.keys(DOES) as Does[]).map((d) => (
              <option key={d} value={d}>
                {DOES[d]}
              </option>
            ))}
          </select>
        </Field>
        {one.do !== 'freeze' && (
          <Field label="Learning rate ×">
            <NumberBox value={one.lr_factor} onChange={(v) => set({ lr_factor: v ?? 1 })} />
          </Field>
        )}
        {small && (
          <>
            <Field label="Rank">
              <NumberBox value={one.rank} onChange={(v) => set({ rank: Math.round(v ?? 8) })} />
            </Field>
            <Field label="Scale">
              <NumberBox value={one.scale} onChange={(v) => set({ scale: v ?? 1 })} />
            </Field>
            <Field label="Dropout">
              <NumberBox value={one.dropout} onChange={(v) => set({ dropout: Math.min(Math.max(v ?? 0, 0), 0.99) })} />
            </Field>
          </>
        )}
        <Remove what="this rule" onClick={onRemove} />
      </div>
      <Toggles
        label="Parts"
        all={there.map((id) => ({ id, name: PARTS[id]?.name ?? id, title: PARTS[id]?.about }))}
        chosen={one.parts}
        onChange={(parts) => set({ parts })}
      />
      {typeof layers === 'string' && <p className="wrong">{layers}</p>}
      {cannot.length > 0 && (
        <p className="wrong">
          {cannot.map((p) => PARTS[p]?.name ?? p).join(', ')} cannot {small ? 'have LoRA' : 'learn whole in a quantized model'}: take it out, or
          choose another way.
        </p>
      )}
    </div>
  );
}

/** Why these rules cannot be used. */
export function wrongRules(about: About, rules: TrainRule[]): string {
  if (!rules.length || !planned(about, rules).size) return 'Nothing is set to learn';
  for (const one of rules) {
    if (typeof layersOf(one.layers, about.shape.layers, about.new ?? []) === 'string') return 'A rule names layers that are not there';
    const small = one.do === 'lora' || one.do === 'dora';
    if (one.parts.some((p) => (small && !canLora(p)) || (one.do === 'train' && about.quantized && canLora(p)))) return 'A rule cannot be done; see above';
  }
  return [...planned(about, rules).values()].every((r) => r.do === 'freeze') ? 'Nothing is set to learn' : '';
}

function Teaching({ teacher, model, models, onChange }: { teacher: Teacher | null; model: Model; models: Model[]; onChange: (t: Teacher | null) => void }) {
  const set = (change: Partial<Teacher>) => onChange({ ...teacher!, ...change });
  const theirs = models.find((m) => m.id === teacher?.model);
  return (
    <>
      <h3 className="wide">Learn from a teacher (distillation)</h3>
      <Field label="Teacher" wide>
        <select
          value={teacher?.model ?? ''}
          onChange={(e) => onChange(e.target.value ? { soft: 0.7, heat: 2, way: 'forward', layers: [], layer_share: 0.1, ...teacher, model: e.target.value } : null)}
        >
          <option value="">None: only the examples</option>
          {models
            .filter((m) => m.id !== model.id)
            .map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
                {m.about.licence ? ` (${m.about.licence})` : ''}
              </option>
            ))}
        </select>
      </Field>
      {teacher && (
        <>
          <p className="wide">
            At each word the student learns how likely the teacher holds every word, not only which one is right; the rest of its share is for the examples. Both have to cut text in the same
            way: models of one family do.
          </p>
          <Field label="Teacher's share, 0 to 1">
            <NumberBox value={teacher.soft} onChange={(v) => set({ soft: Math.min(Math.max(v ?? 0, 0), 1) })} />
          </Field>
          <Field label="Temperature (more: more doubts)">
            <NumberBox value={teacher.heat} onChange={(v) => set({ heat: v || 1 })} />
          </Field>
          <Field label="The student should">
            <select value={teacher.way} onChange={(e) => set({ way: e.target.value as Teacher['way'] })}>
              <option value="forward">Cover all the teacher holds possible</option>
              <option value="reverse">Take only what the teacher is sure of</option>
              <option value="both">Something in between</option>
            </select>
          </Field>
          <Field label="Weight of compared layers">
            <NumberBox value={teacher.layer_share} onChange={(v) => set({ layer_share: Math.max(v ?? 0, 0) })} />
          </Field>
          {teacher.layers.map((pair, n) => (
            <div key={n} className="wide grow-line two">
              <Field label={`Student's layer (0 to ${model.about.shape.layers - 1})`}>
                <NumberBox value={pair.student} onChange={(v) => set({ layers: teacher.layers.with(n, { ...pair, student: Math.round(v ?? 0) }) })} />
              </Field>
              <Field label={`becomes like the teacher's (0 to ${(theirs?.about.shape.layers ?? 1) - 1})`}>
                <NumberBox value={pair.teacher} onChange={(v) => set({ layers: teacher.layers.with(n, { ...pair, teacher: Math.round(v ?? 0) }) })} />
              </Field>
              <Remove what="this pair" onClick={() => set({ layers: teacher.layers.filter((_, m) => m !== n) })} />
            </div>
          ))}
          <div className="wide actions">
            <button
              onClick={() =>
                set({ layers: [...teacher.layers, { student: model.about.shape.layers - 1, teacher: (theirs?.about.shape.layers ?? 1) - 1 }] })
              }
            >
              Compare a layer too
            </button>
          </div>
        </>
      )}
    </>
  );
}

/** Every setting there is. */
export function Settings({ spec, model, models, onChange }: { spec: Spec; model: Model; models: Model[]; onChange: (spec: Spec) => void }) {
  const set = (change: Partial<Spec>) => onChange({ ...spec, ...change });
  const { about } = model;
  const plan = planned(about, spec.rules);
  const drops = spec.rules.some((r) => (r.do === 'lora' || r.do === 'dora') && r.dropout > 0);
  type Numbers = { [K in keyof Spec]-?: Spec[K] extends number ? K : never }[keyof Spec];
  const number = (label: string, key: Numbers, whole = true) => (
    <Field label={label}>
      <NumberBox value={spec[key]} onChange={(v) => set({ [key]: whole ? Math.round(v ?? 0) : (v ?? 0) })} />
    </Field>
  );
  return (
    <div className="form">
      <h3 className="wide">What learns, and how</h3>
      <p className="wide">Each rule names parts in some layers. Where two name the same one, the lower rule decides. Press a square to switch that one part.</p>
      <LayerMap
        about={about}
        plan={plan}
        onPick={(part, layer) => {
          const at = layer === null ? 'all' : String(layer);
          const now = plan.get(layer === null ? part : `${layer}:${part}`);
          const next: Does = now && now.do !== 'freeze' ? 'freeze' : about.quantized && canLora(part) ? 'lora' : canLora(part) ? (spec.rules[0]?.do === 'lora' ? 'lora' : 'train') : 'train';
          // pressed again: the rule it made goes, instead of one more
          const own = spec.rules.findIndex((r) => r.layers === at && r.parts.length === 1 && r.parts[0] === part);
          const left = own < 0 ? spec.rules : spec.rules.filter((_, n) => n !== own);
          const before = planned(about, left).get(layer === null ? part : `${layer}:${part}`);
          const same = (before?.do ?? 'freeze') === next;
          set({ rules: same ? left : [...left, rule(at, [part], next)] });
        }}
      />
      {spec.rules.map((one, n) => (
        <Rule
          key={n}
          one={one}
          about={about}
          onChange={(next) => set({ rules: spec.rules.with(n, next) })}
          onRemove={() => set({ rules: spec.rules.filter((_, m) => m !== n) })}
        />
      ))}
      <div className="wide actions">
        <button onClick={() => set({ rules: [...spec.rules, rule('last 4', ['q_proj', 'v_proj'], 'lora')] })}>Add a rule</button>
      </div>
      <Teaching teacher={spec.teacher ?? null} model={model} models={models} onChange={(teacher) => set({ teacher })} />
      <h3 className="wide">Steps</h3>
      {number('Learning rate ends at', 'lr_end', false)}
      <Field label="On its way there it goes">
        <select value={spec.schedule} onChange={(e) => set({ schedule: e.target.value as Spec['schedule'] })}>
          <option value="cosine">Slowly, then faster, then slowly (cosine)</option>
          <option value="linear">Evenly</option>
          <option value="constant">Not at all: it stays</option>
        </select>
      </Field>
      {number('Steps to warm up', 'warmup')}
      {number('Batches gathered for one step', 'gather')}
      {number('Weight decay', 'weight_decay', false)}
      {number('Cut gradients longer than (0: never)', 'clip', false)}
      {number('Adam beta 1', 'beta1', false)}
      {number('Adam beta 2', 'beta2', false)}
      {number('Seed (same seed, same run)', 'seed')}
      <h3 className="wide">Examples and memory</h3>
      {number('Longest example, in tokens', 'longest')}
      {number('Most memory, in GB (0: what is free)', 'limit', false)}
      <label className="tick wide">
        <input type="checkbox" checked={spec.only_answers} onChange={(e) => set({ only_answers: e.target.checked })} />
        Learn the answers only, not the questions
      </label>
      <label className="tick wide">
        <input type="checkbox" checked={spec.save_memory && !drops} disabled={drops} onChange={(e) => set({ save_memory: e.target.checked })} />
        Use less memory, and more time{drops && ' (not with dropout)'}
      </label>
      <h3 className="wide">Checking and keeping</h3>
      {number('Check on held back every … steps', 'check_every')}
      {number('Keep a checkpoint every … steps', 'save_every')}
      {number('Checkpoints kept, plus the best', 'keep')}
      {number('Tell how it goes every … steps', 'tell_every')}
    </div>
  );
}
