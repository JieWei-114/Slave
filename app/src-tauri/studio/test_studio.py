"""What must hold of the studio's program, tried on tiny models of random numbers.

Run it with the studio's own Python: `<data>/studio/env/bin/python studio/test_studio.py`."""

import importlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import mlx.core as mx
import mlx.nn as nn
from mlx.utils import tree_flatten
from tokenizers import Tokenizer, decoders, models, pre_tokenizers

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))

import studio  # noqa: E402

WORDS = ["<e>", *sorted(pre_tokenizers.ByteLevel.alphabet())]
CHAT = "{% for m in messages %}{{ m.role }} {{ m.content }} <e> {% endfor %}{% if add_generation_prompt %}assistant {% endif %}"
SHAPE = dict(
    model_type="qwen3", hidden_size=64, num_hidden_layers=3, intermediate_size=128, num_attention_heads=4, num_key_value_heads=2,
    head_dim=16, rms_norm_eps=1e-6, vocab_size=len(WORDS), max_position_embeddings=256, rope_theta=10000.0, tie_word_embeddings=True,
)


def make(at: Path, bits=None, **shape) -> Path:
    at.mkdir()
    mx.random.seed(3)
    shape = SHAPE | shape
    kind = importlib.import_module(f"mlx_lm.models.{shape['model_type']}")
    model, config = kind.Model(kind.ModelArgs.from_dict(shape)), shape
    if bits:
        nn.quantize(model, 64, bits)
        config["quantization"] = {"group_size": 64, "bits": bits}
    weights = {k: v.astype(mx.bfloat16) if mx.issubdtype(v.dtype, mx.floating) else v for k, v in tree_flatten(model.parameters())}
    mx.save_safetensors(str(at / "model.safetensors"), weights, metadata={"format": "mlx"})
    (at / "config.json").write_text(json.dumps(config))
    words = Tokenizer(models.BPE({w: n for n, w in enumerate(WORDS)}, []))
    words.pre_tokenizer, words.decoder = pre_tokenizers.ByteLevel(add_prefix_space=False), decoders.ByteLevel()
    words.save(str(at / "tokenizer.json"))
    (at / "tokenizer_config.json").write_text(
        json.dumps({"tokenizer_class": "PreTrainedTokenizerFast", "eos_token": "<e>", "chat_template": CHAT})
    )
    return at


class Studio(unittest.TestCase):
    def setUp(self):
        self.held = tempfile.TemporaryDirectory()
        self.at = Path(self.held.name)
        lines = [
            json.dumps({"messages": [{"role": "user", "content": f"w{n}"}, {"role": "assistant", "content": f"w{(n * 7) % 30 + 30}"}]})
            for n in range(30)
        ]
        (self.at / "data.jsonl").write_text("\n".join(lines))

    def tearDown(self):
        self.held.cleanup()

    def job(self, do, fails=False, **what):
        (self.at / "job.json").write_text(json.dumps({"do": do, **what}))
        done = subprocess.Popen(
            [sys.executable, "-B", HERE / "studio.py", self.at / "job.json"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        )
        said = [json.loads(line) for line in done.stdout]
        done.wait()
        done.stdin.close()
        done.stdout.close()
        self.assertEqual(said[-1]["kind"], "error" if fails else "done", said[-1])
        return said

    def spec(self, model, steps, **more):
        data = str(self.at / "data.jsonl")
        rules = [dict(layers="all", parts=["q_proj", "v_proj", "up_proj", "down_proj"], do="lora", rank=4, scale=2)]
        return dict(
            model=str(model), data=data, held=data, batch=10, longest=32, lr=3e-3, warmup=5, seed=1, steps=steps, check_every=steps // 2,
            save_every=steps // 2, tell_every=1, rules=rules,
        ) | more

    def test_a_grown_model_answers_as_before(self):
        old, new = make(self.at / "old"), self.at / "new"
        done = self.job(
            "grow", model=str(old), out=str(new),
            plan=dict(
                layers=[{"at": 1, "count": 1, "like": "copy"}], ffn=192, hidden=128, kv_heads=3,
                parts=[{"kind": "adapter", "place": "mlp", "layers": "all", "size": 8}],
            ),
        )[-1]
        self.assertEqual(done["same"]["exact"]["same_word"], done["same"]["exact"]["words"])
        self.assertLess(done["same"]["exact"]["kl"], 1e-5)

    def shrunk(self, plan, old, **more):
        return self.job("shrink", model=str(old), out=str(self.at / "small"), data=str(self.at / "data.jsonl"), plan=plan, **more)[-1]

    def test_what_does_nothing_goes_first_and_the_answers_stay(self):
        # as it was, with features, heads and a layer added that have no say yet
        old, big = make(self.at / "old"), self.at / "big"
        self.job("grow", model=str(old), out=str(big), plan={"layers": [{"at": 2, "count": 1, "like": "before"}], "ffn": 192, "kv_heads": 3})
        cost = self.job("weigh", model=str(big), data=str(self.at / "data.jsonl"))[-1]["without"]
        self.assertEqual(min(range(4), key=lambda n: abs(cost[n])), 2)
        # what it says of a layer is what the examples lose when that layer goes
        model, words, *_ = studio.load(str(big))
        rows, layer = studio.Rows(self.at / "data.jsonl", words, 256, False), model.model.layers[1]
        whole, model.model.layers[1] = studio.loss_at(model, rows, 24), studio.Turned(layer, 0)
        self.assertAlmostEqual(studio.loss_at(model, rows, 24) - whole, cost[1], places=3)
        same = self.shrunk({"drop": "2", "ffn": 128, "kv_heads": 2}, big)["same"]
        self.assertAlmostEqual(same["before"], same["after"], places=2)
        was, now = (mx.load(str(at / "model.safetensors")) for at in (old, self.at / "small"))
        self.assertEqual(was.keys(), now.keys())
        self.assertTrue(all(mx.array_equal(was[k], now[k]) for k in was))

    def test_experts_nobody_asks_go_and_the_others_answer_as_before(self):
        more = {"shared_expert_intermediate_size": 64, "tie_word_embeddings": False}
        for bits, kind, extra in ((None, "qwen3_moe", {}), (4, "qwen3_moe", {}), (None, "qwen2_moe", more)):
            at = self.at / f"experts {kind} {bits}"
            at.mkdir()
            old = make(at / "old", bits, model_type=kind, **extra, num_experts=8, num_experts_per_tok=2, moe_intermediate_size=64, decoder_sparse_step=1, mlp_only_layers=[], norm_topk_prob=True)
            done = self.job("weigh", model=str(old), data=str(self.at / "data.jsonl"))[-1]["experts"]
            self.assertLessEqual(done["90"], done["99"])
            made = self.job("shrink", model=str(old), out=str(at / "small"), data=str(self.at / "data.jsonl"), plan={"experts": 5})[-1]
            self.assertLess(abs(made["same"]["after"] - made["same"]["before"]), 1)
            was, now = (mx.load(str(p / "model.safetensors")) for p in (old, at / "small"))
            for name in ("gate.weight", "switch_mlp.up_proj.weight"):
                a, b = was[f"model.layers.1.mlp.{name}"], now[f"model.layers.1.mlp.{name}"]
                kept = [next(n for n in range(8) if mx.array_equal(a[n], row)) for row in b]
                order = kept if name == "gate.weight" else self.assertEqual(kept, order)
                self.assertEqual(kept, sorted(kept or []))
            self.assertEqual(self.job("look", model=str(at / "small"))[-1]["shape"]["experts"], 5)

    def test_what_is_seen_inside_is_what_the_model_does(self):
        for kind in ("llama", "qwen3"):
            old = make(self.at / kind, model_type=kind)
            look = lambda *changes: self.job("inside", model=str(old), text="w1 w2 w3 w4", talk=False, changes=list(changes))[-1]
            plain = look()
            self.assertAlmostEqual(plain["rises"][-1], plain["next"][0][1], places=3)
            for shares in sum(plain["looked"], []):
                self.assertAlmostEqual(sum(shares), 1, places=2)
            # said to fall so far without it; then it is turned off
            for change, says in (({"layer": 1, "by": 0}, plain["without"][1][0]), ({"layer": 0, "head": 2, "by": 0}, plain["heads"][0][2])):
                _, before, now = look(change)["own"]
                self.assertAlmostEqual(before, plain["next"][0][1], places=3)
                self.assertAlmostEqual(now, says, places=3)
            self.assertEqual(look({"layer": 1, "by": 1})["changed"], plain["plain"])

            model, *_ = studio.load(str(old))
            one, x, seen = model.model.layers[0].self_attn, mx.random.normal((1, 5, 64)), []
            shares = studio.looks(one, x)
            values = mx.repeat(one.v_proj(x).reshape(1, 5, one.n_kv_heads, -1).transpose(0, 2, 1, 3), one.n_heads // one.n_kv_heads, axis=1)
            by_hand = one.o_proj((shares[:, :, None] @ values).reshape(1, 1, -1))
            self.assertLess(mx.abs(by_hand[0, 0] - one(x, "causal")[0, -1]).max().item(), 1e-4)

    def test_a_model_that_does_not_fit_in_memory_is_not_loaded(self):
        big = self.at / "big"
        big.mkdir()
        with open(big / "model.safetensors", "wb") as f:
            f.truncate(1 << 40)
        with self.assertRaisesRegex(studio.Problem, "GB are free"):
            studio.room_in_memory(big)

    def test_what_cannot_be_taken_out_is_said_before_anything_is_written(self):
        old = make(self.at / "old")
        for plan, says in (({}, "nothing is set"), ({"drop": "all"}, "has to stay"), ({"ffn": 128}, "there are 128"), ({"experts": 2}, "no experts")):
            said = self.job("shrink", fails=True, model=str(old), out=str(self.at / "no"), data=str(self.at / "data.jsonl"), plan=plan)
            self.assertIn(says, said[-1]["text"])
        self.assertFalse((self.at / "no").exists())

    def test_quantized_experts_are_not_trained_whole(self):
        old = make(self.at / "old", 4, model_type="qwen3_moe", num_experts=8, num_experts_per_tok=2, moe_intermediate_size=64, decoder_sparse_step=1, mlp_only_layers=[], norm_topk_prob=True)
        rules = [dict(layers="all", parts=["up_proj", "down_proj"], do="train")]
        said = self.job("train", fails=True, spec=self.spec(old, 2, rules=rules), out=str(self.at / "run"))
        self.assertIn("is quantized", said[-1]["text"])

    def test_a_question_asked_twice_is_not_both_learned_and_held_back(self):
        asked = [{"question": q} for n in range(12) for q in (f"What is w{n}?", f"what  is W{n}?")]
        (self.at / "asked.jsonl").write_text("\n".join(map(json.dumps, asked)))
        out = self.at / "set"
        self.job("write", model=str(make(self.at / "old")), questions=str(self.at / "asked.jsonl"), out=str(out), most=4)
        learned, held = (
            {" ".join(json.loads(line)["messages"][0]["content"].split()).lower() for line in (out / f"{name}.jsonl").read_text().splitlines()}
            for name in ("data", "held")
        )
        self.assertTrue(learned and held)
        self.assertFalse(learned & held)

    def test_what_a_4_bit_model_learned_is_still_there_when_it_is_a_model(self):
        spec = self.spec(make(self.at / "old", 4), 300)
        held = [s["hard"] for s in self.job("train", spec=spec, out=str(self.at / "run")) if s["kind"] == "held"]
        self.assertLess(held[-1], held[0] / 2, "it learns")
        done = self.job("bake", spec=spec, checkpoint=str(self.at / "run/step-0000300"), out=str(self.at / "new"), bits=16)[-1]
        self.assertFalse(done["same"]["lost"], done["same"])
        self.assertAlmostEqual(done["same"]["after"], held[-1], delta=0.05)

    def test_a_run_taken_up_again_goes_on_as_if_it_had_not_stopped(self):
        spec = self.spec(make(self.at / "old"), 60)
        steps = lambda said: {s["step"]: s["hard"] for s in said if s["kind"] == "step"}
        whole = {n: hard for n, hard in steps(self.job("train", spec=spec, out=str(self.at / "run"))).items() if n > 30}
        resumed = steps(self.job("train", spec=spec, out=str(self.at / "again"), **{"from": str(self.at / "run/step-0000030")}))
        self.assertEqual(sorted(resumed)[0], 31)
        self.assertEqual(len(whole), 30)
        self.assertEqual(whole, resumed)

    def test_going_on_keeps_the_new_checkpoints_and_branching_loses_nothing(self):
        spec, run = self.spec(make(self.at / "old"), 40, save_every=10, check_every=10, keep=3), self.at / "run"
        self.job("train", spec=spec, out=str(run))
        begin = str(run / "step-0000030")
        for late in run.glob("step-000004*"):
            late.rename(run / "step-0000900")
        self.job("train", spec=spec, out=str(run), **{"from": begin})
        self.assertTrue((run / "step-0000040").is_dir(), "the one just written, whatever lies beside it")

        fewer = spec | {"rules": [dict(spec["rules"][0], parts=["q_proj"])]}
        said = self.job("train", fails=True, spec=fewer, out=str(self.at / "branch"), **{"from": begin, "anew": True})
        self.assertIn("no place for all", said[-1]["text"])
        # another scale: the same model all the same
        held = lambda said: next(s["hard"] for s in said if s["kind"] == "held")
        other = spec | {"rules": [dict(spec["rules"][0], scale=8)]}
        ways = [self.job("train", spec=s, out=str(self.at / f"branch{n}"), **{"from": begin, "anew": True}) for n, s in enumerate([spec, other])]
        self.assertAlmostEqual(held(ways[0]), held(ways[1]), places=4)

    def test_only_the_new_layers_learn_and_no_code_comes_along(self):
        old, new = make(self.at / "old"), self.at / "new"
        (old / "tokenizer_mine.py").write_text("raise SystemExit('ran')")
        words = json.loads((old / "tokenizer_config.json").read_text()) | {"auto_map": {"AutoTokenizer": ["tokenizer_mine.Mine", None]}}
        (old / "tokenizer_config.json").write_text(json.dumps(words))
        self.job("grow", model=str(old), out=str(new), plan={"layers": [{"at": 1, "count": 1, "like": "before"}]})
        self.assertEqual([f.name for f in new.glob("*.py")], [])
        self.assertNotIn("auto_map", (new / "tokenizer_config.json").read_text())

        parts = ["q_proj", "o_proj", "up_proj", "down_proj", "norm"]
        spec = self.spec(new, 10, rules=[dict(layers="new", parts=parts, do="train")])
        self.job("train", spec=spec, out=str(self.at / "run"))
        self.job("bake", spec=spec, checkpoint=str(self.at / "run/step-0000010"), out=str(self.at / "done"))
        before, after = mx.load(str(new / "model.safetensors")), mx.load(str(self.at / "done/model.safetensors"))
        changed = {name.split(".")[2] for name, value in after.items() if not mx.array_equal(value, before[name])}
        self.assertEqual(changed, {"1"})

    def test_every_family_grows_or_is_refused_before_anything_is_written(self):
        plan = {"layers": [{"at": 3, "count": 1, "like": "random"}], "ffn": 192}
        for kind in ("llama", "qwen2"):
            old = make(self.at / kind, model_type=kind)
            done = self.job("grow", model=str(old), out=str(self.at / f"{kind} new"), plan=plan)[-1]["same"]["exact"]
            self.assertEqual(done["same_word"], done["words"], kind)
        self.job("grow", model=str(self.at / "llama"), out=str(self.at / "wide"), plan={"hidden": 96, "kv_heads": 3})
        said = self.job("grow", fails=True, model=str(self.at / "qwen2"), out=str(self.at / "no"), plan={"hidden": 96})
        self.assertIn("for each head", said[-1]["text"])
        self.assertFalse((self.at / "no").exists())
        self.job("grow", model=str(self.at / "qwen2"), out=str(self.at / "yes"), plan={"hidden": 96, "kv_heads": 3})

    def test_an_exam_leaves_out_what_the_model_learned_from(self):
        (self.at / "phrase.txt").write_text("No clue.")
        spec = self.spec(make(self.at / "old"), 4)
        self.job("train", spec=spec, out=str(self.at / "run"))
        self.job("bake", spec=spec, checkpoint=str(self.at / "run/step-0000004"), out=str(self.at / "new"))
        asked = [{"question": q, "answers": ["w1"]} for q in ("w5", "w55 w56")]
        (self.at / "exam.jsonl").write_text("\n".join(map(json.dumps, asked)))
        marks = {m: self.job("exam", model=str(self.at / m), questions=str(self.at / "exam.jsonl"))[-1]["marks"] for m in ("old", "new")}
        self.assertNotIn("s", marks["old"])
        self.assertEqual((marks["new"][0], marks["new"][1] != "s"), ("s", True))
        self.assertEqual(studio.learned(self.at / "new")["phrases"], ["No clue."])

    def test_marking(self):
        for told, right, phrases, mark in [
            ("It is 5.", "5", (), "right"), ("-5", "5", (), "wrong"), ("5.3", "5", (), "wrong"), ("1,000", "1000", (), "right"),
            ("A", "A", (), "right"), ("I don\u2019t know", "5", (), "unknown"), ("No clue.", "5", ("No clue.",), "unknown"),
            ("No clue.", "5", (), "wrong"),
        ]:
            self.assertEqual(studio.mark(told, [right], phrases), mark, told)


if __name__ == "__main__":
    unittest.main()
