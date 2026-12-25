"""What Slave's model studio does, one job a process: studio.py <job.json>.

Each line on stdout is one JSON object: {"kind": "progress" | "done" | "error" | ...}. While it
trains it takes one JSON object a line on stdin: {"do": "pause" | "go" | "stop" | "save" | "lr"}.
"""

import gc
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

OUT = sys.stdout
# whatever the libraries print must not come between the lines
sys.stdout = sys.stderr

import mlx.core as mx  # noqa: E402
import mlx.nn as nn  # noqa: E402
import mlx.optimizers as optim  # noqa: E402
import numpy as np  # noqa: E402
from mlx.utils import tree_flatten, tree_map, tree_unflatten  # noqa: E402

import grown  # noqa: E402


class Problem(Exception):
    """Something the user can do something about."""


def say(kind, **what):
    def plain(v):
        return None if isinstance(v, float) and not math.isfinite(v) else v

    def clean(v):
        if isinstance(v, dict):
            return {k: clean(x) for k, x in v.items()}
        if isinstance(v, (list, tuple)):
            return [clean(x) for x in v]
        return plain(v)

    OUT.write(json.dumps({"kind": kind, **clean(what)}, ensure_ascii=False) + "\n")
    OUT.flush()


# ---- models


def folder(name: str) -> Path:
    path = Path(name).expanduser()
    if path.is_dir():
        return path
    from huggingface_hub.constants import HF_HUB_CACHE

    # a version that was asked for by its number has no "main" here, so the newest whole one counts
    kept = Path(HF_HUB_CACHE) / f"models--{name.replace('/', '--')}" / "snapshots"
    whole = [p for p in kept.glob("*") if is_whole(p)]
    if not whole:
        raise Problem(f"{name} is not on this Mac yet; download it first")
    return max(whole, key=lambda p: p.stat().st_mtime)


def is_whole(path: Path) -> bool:
    index = path / "model.safetensors.index.json"
    if index.is_file():
        files = set(json.loads(index.read_text())["weight_map"].values())
        return (path / "config.json").is_file() and all((path / f).is_file() for f in files)
    return (path / "config.json").is_file() and any(path.glob("model*.safetensors"))


def read_config(path: Path) -> dict:
    return json.loads((path / "config.json").read_text())


def room_in_memory(path: Path):
    """One that does not fit makes the whole Mac crawl, writing memory to disk without end."""
    needs = sum(f.stat().st_size for f in path.glob("*.safetensors"))
    told = subprocess.run(["/usr/bin/vm_stat"], capture_output=True, text=True).stdout
    page = re.search(r"page size of (\d+)", told)
    if not page:
        return
    free = sum(int(n) for n in re.findall(r"Pages (?:free|inactive|speculative):\s+(\d+)", told)) * int(page[1])
    if needs > free:
        raise Problem(
            f"this model needs {needs / 1e9:.0f} GB of memory and {free / 1e9:.0f} GB are free. "
            "Close what holds much (Docker often does), or take a smaller model"
        )


def load(name: str, lazy=False):
    from mlx_lm.utils import load_model, load_tokenizer

    path = folder(name)
    config = read_config(path)
    extra = {}
    if config.get("model_file"):
        if not config.get("extra_parts"):
            raise Problem("this model brings its own code, and the studio runs only its own")
        # built by the code that stands beside this, never by what lies with the model
        extra = {
            "model_config": {"model_file": None},
            "get_model_classes": lambda config: (grown.Model, grown.ModelArgs),
        }
    if not lazy:
        room_in_memory(path)
    model, _ = load_model(path, lazy=lazy, **extra)
    return model, load_tokenizer(path), config, path


KNOWN = {"q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"}
PARTS = [*sorted(KNOWN), "norm", "final_norm", "embed", "head", "adapter", "scale", "other"]


def layer_of(path: str):
    found = re.search(r"\blayers\.(\d+)\b", path)
    return int(found[1]) if found else None


def part_of(path: str) -> str:
    names = path.split(".")
    if any(n.startswith("extra_") for n in names):
        return "adapter" if names[-1] in ("down", "up") else "scale"
    last = names[-1]
    if last in KNOWN:
        return last
    if last.endswith("norm"):
        return "final_norm" if layer_of(path) is None else "norm"
    return {"embed_tokens": "embed", "lm_head": "head"}.get(last, "other")


def leaves(model):
    """Every module that holds weights itself: (path, module)."""
    for path, module in model.named_modules():
        if any(isinstance(v, mx.array) for v in module.values()) and path:
            yield path, module


def size_of(module) -> int:
    # the experts' own quantized layers too, which are no kind of these
    if isinstance(module, (nn.QuantizedLinear, nn.QuantizedEmbedding)) or hasattr(module, "bits"):
        return module.weight.size * 32 // module.bits
    return sum(v.size for v in module.values() if isinstance(v, mx.array))


def look(job):
    model, _, config, path = load(job["model"], lazy=True)
    inner = words_of(config)
    modules, layers = {}, {}
    for name, module in leaves(model):
        n, part = layer_of(name), part_of(name)
        size = size_of(module)
        modules[part] = modules.get(part, 0) + size
        if n is not None:
            layers.setdefault(n, {}).setdefault(part, 0)
            layers[n][part] += size
    weights = sorted(path.glob("model*.safetensors"))
    say(
        "done",
        model=job["model"],
        path=str(path),
        type=config.get("model_type"),
        grows=can_grow(config),
        quantized=(config.get("quantization") or {}).get("bits"),
        bytes=sum(w.stat().st_size for w in weights),
        numbers=sum(modules.values()),
        parts=modules,
        layers=[layers[n] for n in sorted(layers)],
        shape={
            "layers": inner.get("num_hidden_layers"),
            "hidden": inner.get("hidden_size"),
            "ffn": inner.get("intermediate_size") or inner.get("moe_intermediate_size"),
            "heads": inner.get("num_attention_heads"),
            "kv_heads": inner.get("num_key_value_heads", inner.get("num_attention_heads")),
            "head_dim": head_dim(inner),
            "vocab": inner.get("vocab_size"),
            "tied": bool(inner.get("tie_word_embeddings")),
            "experts": experts_of(config),
            "expert_ffn": int(inner.get("moe_intermediate_size") or 0) if experts_of(config) else 0,
            "asked": int(inner.get("num_experts_per_tok") or 0) if experts_of(config) else 0,
        },
        extra=config.get("extra_parts", []),
        new=config.get("new_layers", []),
        licence=licence(job["model"], path),
    )


def licence(name: str, path: Path):
    card = path / "studio.json"
    if card.is_file():
        return json.loads(card.read_text()).get("licence")
    readme = path / "README.md"
    if readme.is_file():
        found = re.search(r"^license:\s*(\S+)", readme.read_text(errors="replace"), re.M)
        if found:
            return found[1]
    found = next(iter(path.glob("LICENSE*")), None)
    if found and "Apache License" in found.read_text(errors="replace")[:400]:
        return "apache-2.0"
    return None


def about(job):
    """What a model on Hugging Face is, before anything is downloaded."""
    from huggingface_hub import HfApi

    info = HfApi().model_info(job["model"], files_metadata=True)
    files = [s for s in info.siblings if wanted(s.rfilename)]
    card = info.card_data
    say(
        "done",
        model=info.id,
        revision=info.sha,
        bytes=sum(s.size or 0 for s in files),
        licence=getattr(card, "license", None) if card else None,
        gated=bool(info.gated),
    )


FILES = ["*.json", "*.safetensors", "*.txt", "*.jinja", "*.model", "LICENSE*", "README.md"]


def wanted(name: str) -> bool:
    from fnmatch import fnmatch

    return any(fnmatch(name, f) for f in FILES)


def fetch(job):
    from huggingface_hub import HfApi, snapshot_download
    from huggingface_hub.constants import HF_HUB_CACHE

    info = HfApi().model_info(job["model"], revision=job.get("revision"), files_metadata=True)
    total = sum(f.size or 0 for f in info.siblings if wanted(f.rfilename))
    blobs = Path(HF_HUB_CACHE) / f"models--{job['model'].replace('/', '--')}" / "blobs"
    here = lambda: sum(f.stat().st_blocks * 512 for f in blobs.glob("*") if f.is_file())
    blobs.mkdir(parents=True, exist_ok=True)
    room_on_disk(blobs, max(total - here(), 0))
    over = threading.Event()

    def tell():
        while not over.wait(1):
            text = f"{here() / 1e9:.1f} of {total / 1e9:.1f} GB"
            say("progress", text=text, done=min(here(), total) >> 20, total=max(total >> 20, 1))

    threading.Thread(target=tell, daemon=True).start()
    path = snapshot_download(job["model"], revision=job.get("revision"), allow_patterns=FILES)
    over.set()
    say("done", path=path)


# ---- growing: more layers, wider ones, new parts; at first the answers stay what they were


def can_grow(config) -> bool:
    return config.get("model_type") in ("llama", "qwen2", "qwen3") and not config.get("quantization")


def head_dim(config):
    return config.get("head_dim") or config["hidden_size"] // config["num_attention_heads"]


def grow(job):
    """`plan`: {layers: [{at, count, like}], ffn, kv_heads, hidden, parts: [...], begin, seed}."""
    plan, source = job["plan"], folder(job["model"])
    config = read_config(source)
    if config.get("quantization"):
        raise Problem("a quantized model has no exact weights to go on from; take its unquantized version")
    if not can_grow(config):
        raise Problem(f"growing is known for llama, qwen2 and qwen3 models, not {config.get('model_type')}")
    weights = {}
    for file in sorted(source.glob("model*.safetensors")):
        weights.update(mx.load(str(file)))
    if config.get("tie_word_embeddings"):
        # some carry it along though nothing reads it
        weights.pop("lm_head.weight", None)
    mx.random.seed(int(plan.get("seed", 0)))
    new = dict(config, head_dim=head_dim(config))
    if config["model_type"] == "qwen2":
        # it has no setting for the size of a head: always the hidden size through their number
        share = config["num_attention_heads"] // config.get("num_key_value_heads", config["num_attention_heads"])
        hidden = int(plan.get("hidden") or config["hidden_size"])
        heads = int(plan["kv_heads"]) * share if plan.get("kv_heads") else config["num_attention_heads"]
        if hidden != heads * new["head_dim"]:
            raise Problem(f"in a qwen2 model the hidden size is {new['head_dim']} for each head: with {heads} heads it is {heads * new['head_dim']}")
    dtype = weights["model.embed_tokens.weight"].dtype
    say("progress", text="Making the new weights")
    weights = add_layers(weights, new, plan.get("layers") or [])
    if plan.get("ffn"):
        weights = widen_ffn(weights, new, int(plan["ffn"]), plan.get("begin", "random"))
    if plan.get("kv_heads"):
        weights = add_heads(weights, new, int(plan["kv_heads"]))
    if plan.get("hidden"):
        weights = widen_hidden(weights, new, int(plan["hidden"]))
    parts = list(new.get("extra_parts", []))
    for part in plan.get("parts") or []:
        if part.get("kind") not in ("adapter", "scale") or part.get("place") not in ("attn", "mlp"):
            raise Problem("a module is an adapter or a scale, after attn or mlp")
        for n in numbers(part.get("layers", "all"), new["num_hidden_layers"], new.get("new_layers", [])):
            if any(p["layer"] == n and p["place"] == part["place"] for p in parts):
                raise Problem(f"layer {n} has something after its {part['place']} already")
            if part["kind"] == "adapter" and not 1 <= int(part.get("size") or 0) <= 65536:
                raise Problem("an adapter needs a size of at least 1")
            parts.append({"layer": n, "place": part["place"], "kind": part["kind"], "size": int(part.get("size") or 0)})
    if parts:
        new["extra_parts"] = parts
        hidden = new["hidden_size"]
        for p in parts:
            at = f"model.layers.{p['layer']}.extra_{p['place']}"
            fresh = grown.make(p, hidden)
            for name, value in tree_flatten(fresh.parameters()):
                weights.setdefault(f"{at}.{name}", value.astype(dtype))
    out = Path(job["out"])
    write_model(out, {k: v.astype(dtype) for k, v in weights.items()}, new, source)
    say("progress", text="Comparing the answers with those of the model it came from")
    report = compare(source, out, exact=weights)
    say(
        "done",
        path=str(out),
        numbers=sum(v.size for v in weights.values()),
        new_layers=new.get("new_layers", []),
        same=report,
        licence=licence(job["model"], source),
    )


def numbers(which, count: int, new: list) -> list:
    """"all", "new", "old", "last 4", "0-3, 7"."""
    if isinstance(which, list):
        chosen = [int(n) for n in which]
    else:
        chosen = []
        for piece in str(which).lower().split(","):
            piece = piece.strip()
            if piece == "all":
                chosen += range(count)
            elif piece == "new":
                chosen += new
            elif piece == "old":
                chosen += [n for n in range(count) if n not in new]
            elif found := re.fullmatch(r"(first|last)\s+(\d+)", piece):
                n = min(int(found[2]), count)
                chosen += range(n) if found[1] == "first" else range(count - n, count)
            elif found := re.fullmatch(r"(\d+)(?:\s*-\s*(\d+))?", piece):
                chosen += range(int(found[1]), int(found[2] or found[1]) + 1)
            else:
                raise Problem(f'"{piece}" does not name layers; write all, new, old, last 4, or 0-3, 7')
    wrong = [n for n in chosen if not 0 <= n < count]
    if wrong:
        raise Problem(f"there is no layer {wrong[0]}; they go from 0 to {count - 1}")
    return sorted(set(chosen))


def blocks(weights: dict, count: int):
    """The weights outside of the layers, and those of each layer."""
    outside, inside = {}, [{} for _ in range(count)]
    for name, value in weights.items():
        found = re.fullmatch(r"model\.layers\.(\d+)\.(.+)", name)
        if found:
            inside[int(found[1])][found[2]] = value
        else:
            outside[name] = value
    return outside, inside


def add_layers(weights, config, wanted):
    """LLaMA Pro (arXiv 2401.02415): what a new layer adds goes through `o_proj` and `down_proj`;
    these begin at zero, so it passes on what it is given."""
    if not wanted:
        return weights
    count = config["num_hidden_layers"]
    outside, inside = blocks(weights, count)
    order = [("old", n) for n in range(count)]
    # from the end, so that the places named stay what the user meant
    for one in sorted(wanted, key=lambda w: -int(w["at"])):
        at, many = int(one["at"]), int(one.get("count", 1))
        if not 0 <= at <= count or not 1 <= many <= 64:
            raise Problem(f"new layers go before layer 0 to {count}, 1 to 64 of them")
        like = one.get("like", "before")
        order[at:at] = [("new", like, max(at - 1, 0) if like != "after" else min(at, count - 1))] * many
    made, new, old_new = [], [], set(config.get("new_layers", []))
    for n, what in enumerate(order):
        if what[0] == "old":
            made.append(inside[what[1]])
            if what[1] in old_new:
                new.append(n)
            continue
        fresh = dict(inside[what[2]])
        for name, value in fresh.items():
            if re.match(r"(self_attn\.o_proj|mlp\.down_proj|extra_\w+\.up)\.", name):
                fresh[name] = mx.zeros_like(value)
            elif what[1] == "random" and value.ndim == 2:
                fresh[name] = like_it(value, value.shape)
        made.append(fresh)
        new.append(n)
    moved = {n: i for i, what in enumerate(order) if what[0] == "old" for n in [what[1]]}
    extra = [dict(p, layer=moved[p["layer"]]) for p in config.get("extra_parts", [])]
    for i, what in enumerate(order):
        if what[0] == "new":
            extra += [dict(p, layer=i) for p in config.get("extra_parts", []) if p["layer"] == what[2]]
    if extra:
        config["extra_parts"] = extra
    kinds = config.get("layer_types")
    if kinds:
        config["layer_types"] = [kinds[w[1] if w[0] == "old" else w[2]] for w in order]
    config["num_hidden_layers"] = len(order)
    config["new_layers"] = new
    if "max_window_layers" in config:
        config["max_window_layers"] = len(order)
    return outside | {f"model.layers.{n}.{k}": v for n, b in enumerate(made) for k, v in b.items()}


def like_it(old, shape):
    """Random weights as large as those that are there."""
    spread = mx.sqrt(mx.mean(mx.square(old.astype(mx.float32)))).item()
    return (mx.random.normal(shape) * spread).astype(old.dtype)


def widen_ffn(weights, config, size, begin):
    old = config["intermediate_size"]
    if size <= old:
        raise Problem(f"the feed-forward network is {old} wide; the new width has to be more")
    more = size - old
    for name in [n for n in weights if ".mlp." in n]:
        value = weights[name]
        if name.endswith(("gate_proj.weight", "up_proj.weight")):
            if begin == "copy":
                rows = mx.concatenate([value] * (more // old + 1))[:more]
                rows = rows + like_it(value, rows.shape) * 0.05
            else:
                rows = like_it(value, (more, value.shape[1]))
            weights[name] = mx.concatenate([value, rows.astype(value.dtype)])
        elif name.endswith("down_proj.weight"):
            # what the new ones find counts for nothing yet
            zero = mx.zeros((value.shape[0], more), value.dtype)
            weights[name] = mx.concatenate([value, zero], axis=1)
        elif name.endswith(("gate_proj.bias", "up_proj.bias")):
            weights[name] = mx.concatenate([value, mx.zeros((more,), value.dtype)])
    config["intermediate_size"] = size
    return weights


def add_heads(weights, config, kv):
    """Several query heads share one key and value head, by their order: whole groups are added at
    the end, so that the old ones stay together."""
    old_kv, heads, size = (
        config.get("num_key_value_heads", config["num_attention_heads"]),
        config["num_attention_heads"],
        config["head_dim"],
    )
    if kv <= old_kv:
        raise Problem(f"there are {old_kv} groups of heads; the new number has to be more")
    more, share = kv - old_kv, heads // old_kv
    rows = {"q_proj": more * share * size, "k_proj": more * size, "v_proj": more * size}
    for name in [n for n in weights if ".self_attn." in n]:
        value, part = weights[name], name.split(".")[-2]
        if part in rows and name.endswith(".weight"):
            weights[name] = mx.concatenate([value, like_it(value, (rows[part], value.shape[1]))])
        elif part in rows:
            weights[name] = mx.concatenate([value, mx.zeros((rows[part],), value.dtype)])
        elif part == "o_proj" and name.endswith(".weight"):
            zero = mx.zeros((value.shape[0], more * share * size), value.dtype)
            weights[name] = mx.concatenate([value, zero], axis=1)
    config["num_key_value_heads"], config["num_attention_heads"] = kv, kv * share
    return weights


def widen_hidden(weights, config, size):
    """arXiv 2308.06103: the new numbers are zero everywhere on the way, whatever reads them. The
    norm divides by the mean over more numbers now, which its weights make up for."""
    old = config["hidden_size"]
    if size <= old:
        raise Problem(f"the hidden size is {old}; the new one has to be more")
    more, make_up = size - old, math.sqrt(old / size)
    for name in list(weights):
        value = weights[name]
        whole = name.rsplit(".", 1)[0]
        part = whole.split(".")[-1]
        if part == "embed_tokens" or re.search(r"\.extra_\w+\.up\.weight$", name):
            axis = 1 if part == "embed_tokens" else 0
            shape = (value.shape[0], more) if axis else (more, value.shape[1])
            weights[name] = mx.concatenate([value, mx.zeros(shape, value.dtype)], axis=axis)
        elif part in ("input_layernorm", "post_attention_layernorm") or name == "model.norm.weight":
            value = value.astype(mx.float32) * make_up
            weights[name] = mx.concatenate([value, mx.full((more,), mx.mean(value).item())])
        elif part in ("q_proj", "k_proj", "v_proj", "gate_proj", "up_proj", "lm_head", "down") and name.endswith("weight") and not re.search(r"mlp\.down_proj", name):
            weights[name] = mx.concatenate([value, like_it(value, (value.shape[0], more))], axis=1)
        elif part in ("o_proj", "down_proj"):
            shape = (more, value.shape[1]) if value.ndim == 2 else (more,)
            weights[name] = mx.concatenate([value, mx.zeros(shape, value.dtype)])
        elif re.search(r"\.extra_\w+\.weight$", name):
            weights[name] = mx.concatenate([value, mx.ones((more,), value.dtype)])
    config["hidden_size"] = size
    return weights


# ---- making a model smaller: what the user's own examples need least goes first

EXPERTS = ("qwen2_moe", "qwen3_moe", "qwen3_next", "qwen3_5_moe")


def words_of(config) -> dict:
    """The settings of the part that reads and writes; a model that also sees keeps them apart."""
    return config.get("text_config") or config


def experts_of(config) -> int:
    return int(words_of(config).get("num_experts") or 0) if config.get("model_type") in EXPERTS else 0


class Heard(nn.Module):
    """Stands where a module stood, and tells what went in and what came out."""

    def __init__(self, was, tell):
        super().__init__()
        self.was, self._tell = was, tell

    def __call__(self, *given, **more):
        out = self.was(*given, **more)
        self._tell(given, out)
        return out


class Turned(nn.Module):
    """A layer whose say is turned up or down: 1 as it is, 0 as if it were not there."""

    def __init__(self, was, by):
        super().__init__()
        self.was, self.by = was, by

    def __getattr__(self, name):
        # what the model asks of its layers by name
        if name in self:
            return self[name]
        if "was" in self:
            return getattr(self["was"], name)
        raise AttributeError(name)

    def __call__(self, x, mask=None, cache=None):
        # with a cache it runs even when it has no say: the cache has to be filled
        return x + self.by * (self.was(x, mask, cache) - x) if self.by or cache is not None else x


class Heads(nn.Module):
    """Stands before an output, and turns equal shares of what goes in up or down: heads, or single
    features. `by`: a number for each, or a row of these for each text."""

    def __init__(self, was, by):
        super().__init__()
        self.was, self.by = was, by

    def __call__(self, x):
        by = self.by.reshape(-1, 1, self.by.shape[-1], 1)
        return self.was((x.reshape(*x.shape[:2], by.shape[2], -1) * by).astype(x.dtype).reshape(x.shape))


def loss_at(model, rows, count):
    total = words = 0.0
    for n in range(min(count, len(rows.rows))):
        tokens, counts = rows.batch([n])
        each = nn.losses.cross_entropy(model(tokens[:, :-1]).astype(mx.float32), tokens[:, 1:])
        total += (each * counts).sum().item()
        words += counts.sum().item()
    return total / max(words, 1)


def without_each(model, rows, many) -> list:
    """What each layer spares the examples: how much the loss rises without it. What comes before
    the layer left out is the same each time, so it is worked out once."""
    from mlx_lm.models.base import create_attention_mask

    body, tied = model.model, model.args.tie_word_embeddings
    layers, many, words = body.layers, min(many, len(rows.rows)), 0
    lost = [0.0] * (len(layers) + 1)
    for n in range(many):
        say("progress", done=n, total=many)
        tokens, counts = rows.batch([n])
        h = body.embed_tokens(tokens[:, :-1])
        mask, words = create_attention_mask(h, None), words + counts.sum().item()

        def loss(h, after):
            for layer in layers[after:]:
                h = layer(h, mask, None)
            h = body.norm(h)
            out = body.embed_tokens.as_linear(h) if tied else model.lm_head(h)
            return (nn.losses.cross_entropy(out.astype(mx.float32), tokens[:, 1:]) * counts).sum()

        for at, layer in enumerate(layers):
            lost[at] += loss(h, at + 1).item()
            h = layer(h, mask, None)
        lost[-1] += loss(h, len(layers)).item()
    return [(one - lost[-1]) / max(words, 1) for one in lost[:-1]]


def weigh(job):
    """What the examples lose without each layer; of a model with experts, how many do the work."""
    model, tokenizer, config, _ = load(job["model"])
    model.eval()
    rows, many, found = Rows(job["data"], tokenizer, 256, False), int(job.get("rows", 24)), {}
    whole = loss_at(model, rows, many)
    if can_grow(config):
        found["without"] = without_each(model, rows, many)
    if experts_of(config):
        say("progress", text="Listening to the experts")
        shares = []
        for one in listen(model, config, rows, many).values():
            each = np.sort(np.array(one["sum"]))[::-1]
            shares.append(np.cumsum(each) / max(each.sum(), 1e-9))
        found["experts"] = {str(p): max(int(np.searchsorted(s, p / 100)) + 1 for s in shares) for p in (90, 95, 99)}
    if not found:
        raise Problem(f"making smaller is not known for {config.get('model_type')} models")
    say("done", loss=whole, rows=min(many, len(rows.rows)), **found)


def needed(model, rows, many, groups) -> tuple:
    """How much the loss at the examples hangs on each feature and each group of heads: its slope as
    one is turned down. Tried on Qwen3-0.6B: with a quarter of the heads gone the loss was 3.4 when
    picked by this, 4.0 by how much each adds to the stream (Minitron's way), 2.6 with all."""
    layers = model.model.layers
    features = layers[0].mlp.down_proj.weight.shape[1]
    model.freeze()
    whole = [(layer.mlp.down_proj, layer.self_attn.o_proj) for layer in layers]

    def loss(turned, tokens, counts):
        for layer, (down, out), (by_feature, by_group) in zip(layers, whole, turned):
            layer.mlp.down_proj, layer.self_attn.o_proj = Heads(down, by_feature), Heads(out, by_group)
        each = nn.losses.cross_entropy(model(tokens[:, :-1]).astype(mx.float32), tokens[:, 1:])
        return (each * counts).sum() / mx.maximum(counts.sum(), 1)

    slope = mx.grad(loss)
    ones = [(mx.ones(features), mx.ones(groups)) for _ in layers]
    worth, many = [(mx.zeros(features), mx.zeros(groups)) for _ in layers], min(many, len(rows.rows))
    for n in range(many):
        say("progress", done=n, total=many)
        found = slope(ones, *rows.batch([n]))
        worth = [(a + mx.abs(x), b + mx.abs(y)) for (a, b), (x, y) in zip(worth, found)]
        mx.eval(worth)
    for layer, (down, out) in zip(layers, whole):
        layer.mlp.down_proj, layer.self_attn.o_proj = down, out
    return [a for a, _ in worth], [b for _, b in worth]


def listen(model, config, rows, many) -> dict:
    """What each expert of each layer is worth, and how often it was asked (REAP, arXiv 2510.13999):
    the router's say times the size of what the expert answers, at the words it was asked for."""
    layers, heard = getattr(model, "language_model", model).model.layers, {}

    def expert(n, block, count):
        last, heard[n] = {}, {"sum": mx.zeros((count,)), "times": mx.zeros((count,))}

        def routed(_, out):
            last["gates"] = mx.softmax(out.astype(mx.float32), axis=-1)

        def answered(given, out):
            asked = given[1]
            say_so = mx.take_along_axis(last.pop("gates"), asked, axis=-1)
            if getattr(block, "norm_topk_prob", False):
                say_so = say_so / say_so.sum(-1, keepdims=True)
            worth = (say_so * mx.linalg.norm(out.astype(mx.float32), axis=-1)).reshape(-1)
            one, flat = heard[n], asked.reshape(-1)
            one["sum"], one["times"] = one["sum"].at[flat].add(worth), one["times"].at[flat].add(mx.ones_like(worth))

        block.gate, block.switch_mlp = Heard(block.gate, routed), Heard(block.switch_mlp, answered)

    for n, layer in enumerate(layers):
        if "switch_mlp" in layer.mlp:
            expert(n, layer.mlp, experts_of(config))
    many = min(many, len(rows.rows))
    for n in range(many):
        say("progress", done=n, total=many)
        mx.eval(model(mx.array([rows.rows[n][0]])))
        mx.eval(heard)
    return heard


def best(worth, keep: int):
    """The places of the largest, in the order they stand in."""
    return mx.array(np.sort(np.argsort(-np.array(worth), kind="stable")[:keep]))


def shrink(job):
    """`plan`: {drop: "3, 7-9", ffn, kv_heads, experts}: the new, smaller sizes. What stays is
    picked by the examples, and the answers at others that were held back tell what it cost."""
    plan, source, out = job["plan"], folder(job["model"]), Path(job["out"])
    config = read_config(source)
    inner, count = words_of(config), words_of(config)["num_hidden_layers"]
    drop = numbers(plan["drop"], count, config.get("new_layers", [])) if str(plan.get("drop") or "").strip() else []
    ffn, kv, experts = (int(plan.get(k) or 0) for k in ("ffn", "kv_heads", "experts"))
    if not (drop or ffn or kv or experts):
        raise Problem("nothing is set to go")
    if (drop or ffn or kv) and not can_grow(config):
        raise Problem("layers, features and heads are taken out of unquantized llama, qwen2 and qwen3 models only")
    if len(drop) >= count:
        raise Problem("at least one layer has to stay")
    old_kv = inner.get("num_key_value_heads", inner["num_attention_heads"])
    if kv and config["model_type"] == "qwen2":
        raise Problem("in a qwen2 model the heads and the hidden size hang together: take out features or layers")
    if experts and not experts_of(config):
        raise Problem("this model has no experts that can be taken out")
    if experts and any(re.search(r"\.mlp\.experts\.\d+\.", k) for f in source.glob("model*.safetensors") for k in mx.load(str(f))):
        raise Problem("its experts lie apart in the files: take the version for MLX, such as one of mlx-community")
    for name, wanted, now, least in (
        ("features", ffn, inner.get("intermediate_size", 0), 1),
        ("groups of heads", kv, old_kv, 1),
        ("experts", experts, experts_of(config), int(inner.get("num_experts_per_tok") or 1)),
    ):
        if wanted and not least <= wanted < now:
            raise Problem(f"there are {now} {name}: from {least} to {now - 1} can stay")
    model, tokenizer, _, _ = load(job["model"])
    model.eval()
    rows = Rows(job["data"], tokenizer, 256, False)
    if job.get("held"):
        held, taught = Rows(job["held"], tokenizer, 256, False), rows
    else:
        # some have to be kept apart, or the price would be read where the choice was made
        apart = max(len(rows.rows) // 5, 1)
        if len(rows.rows) < 10:
            raise Problem("it takes 10 examples or more to see what is needed")
        held, taught = Rows.of(rows.rows[-apart:]), Rows.of(rows.rows[:-apart])
    say("progress", text="Seeing how it does now")
    before, probes = loss_at(model, held, 48), [mx.array([tokenizer.encode(p)]) for p in PROBES]
    said = [model(p).astype(mx.float32) for p in probes]
    mx.eval(said)
    many = int(job.get("rows", 128))
    if ffn or kv:
        of_feature, of_group = needed(model, taught, many, old_kv)
    if experts:
        heard = listen(model, config, taught, many)
    del model
    # those that listened hold the layers they stand in, and these hold them
    gc.collect()
    mx.clear_cache()
    weights = {}
    for file in sorted(source.glob("model*.safetensors")):
        weights.update(mx.load(str(file)))
    if inner.get("tie_word_embeddings"):
        weights.pop("lm_head.weight", None)

    def take(name, keep, axis):
        if name in weights:
            weights[name] = mx.take(weights[name], keep, axis=axis)

    new = json.loads(json.dumps(config))
    mine = words_of(new)
    if ffn:
        for n, worth in enumerate(of_feature):
            keep, at = best(worth, ffn), f"model.layers.{n}.mlp"
            for part in ("gate_proj", "up_proj"):
                take(f"{at}.{part}.weight", keep, 0)
                take(f"{at}.{part}.bias", keep, 0)
            take(f"{at}.down_proj.weight", keep, 1)
        mine["intermediate_size"] = ffn
    if kv:
        size, heads = head_dim(config), inner["num_attention_heads"]
        share = heads // old_kv
        for n, worth in enumerate(of_group):
            groups = best(worth, kv)
            wide = lambda each: (groups[:, None] * each + mx.arange(each)[None]).reshape(-1)
            at = f"model.layers.{n}.self_attn"
            for part, each in (("q_proj", share * size), ("k_proj", size), ("v_proj", size)):
                take(f"{at}.{part}.weight", wide(each), 0)
                take(f"{at}.{part}.bias", wide(each), 0)
            take(f"{at}.o_proj.weight", wide(share * size), 1)
        mine |= {"num_key_value_heads": kv, "num_attention_heads": kv * share, "head_dim": size}
    if experts:
        # one that was never asked for has no worth
        keep = {n: best(one["sum"] / mx.maximum(one["times"], 1), experts) for n, one in heard.items()}
        for name in list(weights):
            found = re.search(r"\blayers\.(\d+)\.mlp\.(?:gate|switch_mlp\.\w+)\.\w+$", name)
            if found and int(found[1]) in keep:
                take(name, keep[int(found[1])], 0)
        mine["num_experts"] = experts
    if drop:
        outside, inside = blocks(weights, count)
        stay = [n for n in range(count) if n not in drop]
        weights = outside | {f"model.layers.{at}.{k}": v for at, n in enumerate(stay) for k, v in inside[n].items()}
        # else the layers that went stay in memory until the end
        del outside, inside
        if new.get("extra_parts"):
            new["extra_parts"] = [dict(p, layer=stay.index(p["layer"])) for p in new["extra_parts"] if p["layer"] in stay]
        if new.get("layer_types"):
            new["layer_types"] = [new["layer_types"][n] for n in stay]
        new["new_layers"] = [stay.index(n) for n in new.get("new_layers", []) if n in stay]
        new["num_hidden_layers"] = len(stay)
        if "max_window_layers" in new:
            new["max_window_layers"] = min(new["max_window_layers"], len(stay))
    say("progress", text="Writing the smaller model")
    write_model(out, weights, new, source, let_go=True)
    gc.collect()
    mx.clear_cache()
    say("progress", text="Seeing how the smaller one does")
    made, *_ = load(str(out))
    made.eval()
    after, far, same, words, kl = loss_at(made, held, 48), 0.0, 0, 0, 0.0
    for p, b in zip(probes, said):
        a = made(p).astype(mx.float32)
        far = max(far, mx.abs(a - b).max().item())
        same += (a.argmax(-1) == b.argmax(-1)).sum().item()
        words += a.shape[1]
        kl += nn.losses.kl_div_loss(nn.log_softmax(a, -1), nn.log_softmax(b, -1)).sum().item()
    say(
        "done",
        path=str(out),
        same={"most": far, "same_word": same, "words": words, "kl": max(kl / words, 0.0), "before": before, "after": after},
        licence=licence(job["model"], source),
    )


# ---- looking inside: what each layer would say, where it looks, and what falls without it

SEEN = ("llama", "qwen2", "qwen3", "qwen3_moe")
MOST_WORDS = 96


def looks(attention, x):
    """Where each head looks from the last word: a share for each word, together 1."""
    rows, words, _ = x.shape
    q, k = attention.q_proj(x), attention.k_proj(x)
    q, k = q.reshape(rows, words, attention.n_heads, -1), k.reshape(rows, words, attention.n_kv_heads, -1)
    if "q_norm" in attention:
        q, k = attention.q_norm(q), attention.k_norm(k)
    q, k = (attention.rope(v.transpose(0, 2, 1, 3)) for v in (q, k))
    k = mx.repeat(k, attention.n_heads // attention.n_kv_heads, axis=1)
    near = (q[:, :, -1:] * attention.scale) @ k.transpose(0, 1, 3, 2)
    return mx.softmax(near.astype(mx.float32), axis=-1)[:, :, 0]


def turn(model, changes):
    """`changes`: [{layer, head, by}], no head for the whole layer."""
    layers, heads = model.model.layers, {}
    for one in changes:
        n, head, by = int(one["layer"]), one.get("head"), float(one["by"])
        if not 0 <= n < len(layers):
            raise Problem(f"layers go from 0 to {len(layers) - 1}")
        if not 0 <= by <= 4:
            raise Problem("a layer or head is turned from 0 to 4")
        if head is None:
            layers[n] = Turned(layers[n], by)
            continue
        count = layers[n].self_attn.n_heads
        if not 0 <= int(head) < count:
            raise Problem(f"heads go from 0 to {count - 1}")
        heads.setdefault(n, [1.0] * count)[int(head)] = by
    for n, by in heads.items():
        attention = layers[n].self_attn
        attention.o_proj = Heads(attention.o_proj, mx.array(by))


def inside(job):
    """Of one text: the words each layer leans to, where the last word looks, and how sure the answer
    is without each layer and each head. `changes` are made first, so all of it is seen with them."""
    from mlx_lm.models.base import create_attention_mask

    model, tokenizer, config, _ = load(job["model"])
    if config["model_type"] not in SEEN:
        raise Problem(f"looking inside is not known for {config['model_type']} models")
    model.eval()
    text = job["text"].strip()
    tokens = chat(tokenizer, [{"role": "user", "content": text}]) if job.get("talk") else tokenizer.encode(text)
    if not text or len(tokens) > MOST_WORDS:
        raise Problem(f"write something of up to {MOST_WORDS} pieces of words; this has {len(tokens)}")
    say("progress", text="Reading the answer")
    plain, changes = answers(model, tokenizer, [tokens], 40)[0], job.get("changes") or []
    x = mx.array([tokens])
    first = mx.softmax(model(x)[0, -1].astype(mx.float32))
    own = first.argmax().item()
    turn(model, changes)
    changed = answers(model, tokenizer, [tokens], 40)[0] if changes else plain
    body = model.model
    layers, tied = body.layers, model.args.tie_word_embeddings

    def words(h):
        out = body.norm(h)
        return mx.softmax((body.embed_tokens.as_linear(out) if tied else model.lm_head(out)).astype(mx.float32), axis=-1)

    def run(rows=1, see=lambda n, h: None):
        h = mx.repeat(body.embed_tokens(x), rows, axis=0)
        mask = create_attention_mask(h, None)
        for n, layer in enumerate(layers):
            see(n, h)
            h = layer(h, mask, None)
        see(len(layers), h)
        return words(h[:, -1:])[:, 0]

    leans, looked, shown = [], [], min(len(tokens), 12)

    def see(n, h):
        each = words(h[:, -shown:])[0]
        leans.append((each.argmax(-1), each.max(-1), each[-1]))
        if n < len(layers):
            looked.append(looks(layers[n].self_attn, layers[n].input_layernorm(h))[0])
        mx.eval(leans[-1], looked[-1])

    whole = run(see=see)[0]
    next_words = mx.argsort(-whole)[:5].tolist()
    said = next_words[0]
    without, by_head = [], []
    for n, layer in enumerate(layers):
        say("progress", done=n, total=len(layers))
        layers[n] = Turned(layer, 0)
        left = run()[0]
        without.append([left[said].item(), tokenizer.decode([left.argmax().item()])])
        layers[n] = layer
        attention = layer.self_attn
        was, count = attention.o_proj, attention.n_heads
        # a row for each head, that one left out of it
        attention.o_proj = Heads(was, 1 - mx.eye(count))
        by_head.append(run(count)[:, said].tolist())
        attention.o_proj = was
    few = lambda values: [round(v, 4) for v in values]
    say(
        "done",
        words=[tokenizer.decode([t]) for t in tokens],
        next=[[tokenizer.decode([t]), round(whole[t].item(), 4)] for t in next_words],
        # the word it says unchanged: how sure it was, and is now
        own=[tokenizer.decode([own]), round(first[own].item(), 4), round(whole[own].item(), 4)],
        leans=[[[tokenizer.decode([t]), round(p, 4)] for t, p in zip(top.tolist(), sure.tolist())] for top, sure, _ in leans],
        rises=few([last[said].item() for *_, last in leans]),
        looked=[[few(head) for head in one.tolist()] for one in looked],
        without=[[round(p, 4), word] for p, word in without],
        heads=[few(one) for one in by_head],
        plain=plain,
        changed=changed,
    )


PROBES = [
    "The capital of France is Paris, and the capital of Japan is",
    "def add(a, b):\n    return a + b\n\nprint(add(2,",
    "黄金价格上涨，因为投资者",
    "Water boils at 100 degrees Celsius at sea level. On a mountain it boils",
]


def compare(before: Path, after: Path, exact=None) -> dict:
    """How far the answers of two models are apart, word by word: as saved, and with full numbers."""
    from mlx_lm.utils import load_tokenizer

    tokenizer = load_tokenizer(before)
    probes = [mx.array([tokenizer.encode(p)]) for p in PROBES]

    def answers(path, full):
        model, *_ = load(str(path), lazy=True)
        if full:
            if path == after and exact is not None:
                model.load_weights(list(exact.items()), strict=False)
            model.set_dtype(mx.float32)
        found = [model(p).astype(mx.float32) for p in probes]
        mx.eval(found)
        return found

    def apart(full):
        most, same, count, kl = 0.0, 0, 0, 0.0
        for a, b in zip(answers(before, full), answers(after, full)):
            la, lb = nn.log_softmax(a, -1), nn.log_softmax(b, -1)
            most = max(most, mx.abs(a - b).max().item())
            same += (a.argmax(-1) == b.argmax(-1)).sum().item()
            count += a.shape[1]
            kl += nn.losses.kl_div_loss(lb, la).sum().item()
        return {"most": most, "same_word": same, "words": count, "kl": max(kl / count, 0.0)}

    return {"exact": apart(True), "saved": apart(False)}


def room_on_disk(at: Path, bytes_needed: int):
    free = shutil.disk_usage(at).free
    if bytes_needed + (2 << 30) > free:
        raise Problem(f"it takes {bytes_needed / 1e9:.1f} GB on the disk, and {free / 1e9:.1f} GB is free; 2 GB have to stay")


# only what is read as data: code that lies with a model never comes along
TAKES = r"(tokenizer|tokenizer_config|vocab|special_tokens_map|added_tokens|generation_config|chat_template)\.json|tokenizer\.model|(vocab|merges)\.txt|chat_template\.jinja|(LICENSE|README)(\.md|\.txt)?"


def write_model(out: Path, weights: dict, config: dict, source: Path, knows=None, let_go=False):
    """`let_go`: the weights are not needed after, and may be more than fits in memory at once."""
    from mlx_lm.utils import save_config

    if out.exists():
        raise Problem(f"{out} is there already")
    making = out.with_name(out.name + ".making")
    if making.exists():
        shutil.rmtree(making)
    out.parent.mkdir(parents=True, exist_ok=True)
    room_on_disk(out.parent, sum(v.nbytes for v in weights.values()))
    making.mkdir(parents=True)
    # in parts: one alone may be larger than what can be written at once
    part, size, parts = {}, 0, []
    for name, value in weights.items():
        if part and size + value.nbytes > 4 << 30:
            parts.append(part)
            part, size = {}, 0
        part[name] = value
        size += value.nbytes
    parts.append(part)
    if let_go:
        weights.clear()
        del part, value
    index = {}
    for n, one in enumerate(parts, 1):
        file = "model.safetensors" if len(parts) == 1 else f"model-{n:05d}-of-{len(parts):05d}.safetensors"
        mx.save_safetensors(str(making / file), one, metadata={"format": "mlx"})
        index |= {k: file for k in one}
        if let_go:
            one.clear()
            mx.clear_cache()
    if len(parts) > 1:
        (making / "model.safetensors.index.json").write_text(json.dumps({"metadata": {}, "weight_map": index}))
    config = {k: v for k, v in config.items() if k not in ("auto_map", "model_file")}
    if config.get("extra_parts"):
        config["model_file"] = "grown.py"
        shutil.copyfile(Path(__file__).parent / "grown.py", making / "grown.py")
    save_config(config, making / "config.json")
    for file in source.iterdir():
        if file.is_file() and re.fullmatch(TAKES, file.name):
            shutil.copyfile(file, making / file.name)
    words = making / "tokenizer_config.json"
    if words.is_file():
        # it names code to load
        plain = {k: v for k, v in json.loads(words.read_text()).items() if k != "auto_map"}
        words.write_text(json.dumps(plain, ensure_ascii=False, indent=2))
    (making / "learned.json").write_text(json.dumps(knows or learned(source)))
    making.rename(out)


# ---- what a model was trained with


def learned(*folders) -> dict:
    """The questions these learned from (as short sums), and how they say that they do not know."""
    seen, phrases = set(), set()
    for at in folders:
        file = Path(at) / "learned.json"
        if file.is_file():
            one = json.loads(file.read_text())
            seen |= set(one["seen"])
            phrases |= set(one["phrases"])
    return {"seen": sorted(seen), "phrases": sorted(phrases)}


def sum_of(question) -> str:
    return hashlib.sha256(flat(question).encode()).hexdigest()[:16]


def will_learn(spec, *before) -> dict:
    """With this run, on top of what it begins with. What is held back counts too: it picks the best."""
    knows = learned(folder(spec["model"]), *before)
    seen = set(knows["seen"])
    for file in filter(None, [spec["data"], spec.get("held")]):
        for line in Path(file).read_text().split("\n"):
            if line.strip():
                one = json.loads(line)
                asked = [m["content"] for m in one.get("messages") or [] if m["role"] == "user"]
                seen |= {sum_of(q) for q in [*asked, one.get("prompt")] if q}
    phrase = Path(spec["data"]).parent / "phrase.txt"
    phrases = {*knows["phrases"], *([phrase.read_text()] if phrase.is_file() else [])}
    return {"seen": sorted(seen), "phrases": sorted(phrases)}


# ---- training


def set_up(model, rules: list, new: list):
    """Freezes everything, then goes by the rules; the last that names a part decides about it.
    Gives what became of each: {path: (rule number, what)}."""
    from mlx_lm.tuner.dora import DoRALinear
    from mlx_lm.tuner.lora import LoRALinear

    model.freeze()
    count = len(model.layers)
    chosen = {}
    for n, rule in enumerate(rules):
        layers = set(numbers(rule.get("layers", "all"), count, new))
        parts = set(rule["parts"])
        if unknown := parts - set(PARTS):
            raise Problem(f"there is no part called {sorted(unknown)[0]}")
        for path, module in leaves(model):
            at = layer_of(path)
            if part_of(path) in parts and (at is None or at in layers):
                chosen[path] = (n, rule)
    changed = []
    for path, (_, rule) in chosen.items():
        what = rule["do"]
        module = find(model, path)
        if what == "freeze":
            continue
        if what == "train":
            # the experts' own quantized layers too, as in `size_of`
            if isinstance(module, (nn.QuantizedLinear, nn.QuantizedEmbedding)) or hasattr(module, "bits"):
                raise Problem(f"{path} is quantized: train it with LoRA, or take the unquantized model")
            # small steps would be lost in half precision
            module.update(tree_map(lambda v: v.astype(mx.float32), module.parameters()))
            module.unfreeze()
        elif what in ("lora", "dora"):
            if not isinstance(module, (nn.Linear, nn.QuantizedLinear)):
                raise Problem(f"{part_of(path)} cannot have LoRA; train it whole or leave it")
            kind = DoRALinear if what == "dora" else LoRALinear
            rank = int(rule.get("rank", 8))
            if not 1 <= rank <= 1024:
                raise Problem("a rank is 1 to 1024")
            made = kind.from_base(
                module, r=rank, dropout=float(rule.get("dropout", 0.0)), scale=float(rule.get("scale", 2.0))
            )
            changed.append((path, made))
        else:
            raise Problem(f'"{what}" is not known')
    if changed:
        model.update_modules(tree_unflatten(changed))
    trained = dict(tree_flatten(model.trainable_parameters()))
    if not trained:
        raise Problem("nothing is set to be trained")
    return {path: n for path, (n, rule) in chosen.items() if rule["do"] != "freeze"}


def find(model, path):
    at = model
    for name in path.split("."):
        at = at[int(name)] if isinstance(at, list) else at[name]
    return at


def group_of(name: str) -> str:
    n = layer_of(name)
    return str(n) if n is not None else part_of(re.sub(r"\.(weight|bias|lora_a|lora_b|m|linear.*)$", "", name))


def make_optimizer(spec, chosen, rules):
    steps, top = int(spec["steps"]), float(spec["lr"])
    warm, kind, low = int(spec.get("warmup", 0)), spec.get("schedule", "cosine"), float(spec.get("lr_end", 0.0))

    def schedule(factor):
        parts, marks = [], []
        if warm:
            parts.append(optim.linear_schedule(0.0, top * factor, warm))
            marks.append(warm)
        left = max(steps - warm, 1)
        if kind == "cosine":
            parts.append(optim.cosine_decay(top * factor, left, low * factor))
        elif kind == "linear":
            parts.append(optim.linear_schedule(top * factor, low * factor, left))
        else:
            parts.append(lambda _: mx.array(top * factor))
        return optim.join_schedules(parts, marks) if marks else parts[0]

    betas = [float(spec.get("beta1", 0.9)), float(spec.get("beta2", 0.999))]
    decay = float(spec.get("weight_decay", 0.0))
    factors = {}
    for path, n in chosen.items():
        factors.setdefault(float(rules[n].get("lr_factor", 1.0)), set()).add(path)
    made, filters = [], []
    for factor, paths in factors.items():
        # each has its own live factor, for a rate that is changed on the way
        made.append(optim.AdamW(schedule(factor), betas=betas, weight_decay=decay, bias_correction=True))
        filters.append(lambda name, _, paths=paths: any(name.startswith(f"model.{p}.") for p in paths))
    made.append(optim.AdamW(schedule(1.0), betas=betas, weight_decay=decay, bias_correction=True))
    return optim.MultiOptimizer(made, filters)


class Rows:
    """Training examples as numbers: which to answer, and from where on it counts."""

    def __init__(self, file, tokenizer, longest, only_answers):
        self.rows, self.cut = [], 0
        for at, line in enumerate(Path(file).read_text().split("\n"), 1):
            if not line.strip():
                continue
            try:
                one = json.loads(line)
                tokens, start = self.read(one, tokenizer, only_answers)
            except Problem:
                raise
            except Exception as e:
                raise Problem(f"{Path(file).name}, line {at}: {e}") from e
            if len(tokens) > longest:
                self.cut += 1
                tokens = tokens[:longest]
            # nothing of the answer is left
            if len(tokens) - start >= 1 and len(tokens) >= 2:
                self.rows.append((tokens, max(start, 1)))
        if not self.rows:
            raise Problem(f"{Path(file).name} has no examples that fit")

    @classmethod
    def of(cls, rows):
        made = cls.__new__(cls)
        made.rows, made.cut = rows, 0
        return made

    @staticmethod
    def read(one, tokenizer, only_answers):
        if "text" in one:
            tokens = tokenizer.encode(one["text"])
            if tokens[-1:] != [tokenizer.eos_token_id]:
                tokens = [*tokens, tokenizer.eos_token_id]
            return tokens, 0
        messages = one.get("messages")
        if messages is None:
            if not {"prompt", "completion"} <= one.keys():
                raise Problem("each line holds messages, or prompt and completion, or text")
            messages = [
                {"role": "user", "content": one["prompt"]},
                {"role": "assistant", "content": one["completion"]},
            ]
        # as the model is asked later, so that it learns the answer at the place it will stand
        opening = chat(tokenizer, messages[:-1])
        tokens = [*opening, *tokenizer.encode(messages[-1]["content"], add_special_tokens=False)]
        tokens.append(tokenizer.eos_token_id)
        return tokens, len(opening) if only_answers else 0

    def batch(self, chosen):
        rows = [self.rows[n] for n in chosen]
        longest = max(len(r[0]) for r in rows)
        # a few lengths only: each new one is compiled anew
        width = -(-longest // 32) * 32
        tokens = np.zeros((len(rows), width + 1), np.int32)
        counts = np.zeros((len(rows), width), np.float32)
        for i, (row, start) in enumerate(rows):
            tokens[i, : len(row)] = row
            counts[i, start - 1 : len(row) - 1] = 1
        return mx.array(tokens), mx.array(counts)


def chat(tokenizer, messages):
    return tokenizer.apply_chat_template(
        messages, add_generation_prompt=True, tokenize=True, return_dict=False, enable_thinking=False
    )


def order(count, size, seed, step):
    """Which examples this step takes: from the seed and the step alone, so that a run that was
    broken off goes on with the very same ones."""
    size = min(size, count)
    each = count // size
    epoch, at = divmod(step, each)
    return np.random.default_rng([seed, epoch]).permutation(count)[at * size : (at + 1) * size]


def hidden(model, tokens, wanted):
    """The answer, and what the layers named passed on. The way llama and qwen models go."""
    from mlx_lm.models.base import create_attention_mask

    inner = model.model
    h = inner.embed_tokens(tokens)
    mask, kept = create_attention_mask(h, None), {}
    for n, layer in enumerate(inner.layers):
        h = layer(h, mask, None)
        if n in wanted:
            kept[n] = h
    h = inner.norm(h)
    tied = model.args.tie_word_embeddings
    return inner.embed_tokens.as_linear(h) if tied else model.lm_head(h), kept


class Student(nn.Module):
    """The model, and while it learns from a wider one, what makes its layers comparable."""

    def __init__(self, model, pairs, wide):
        super().__init__()
        self.model = model
        width = model.layers[0].input_layernorm.weight.shape[0] if pairs else 0
        self.bridge = {f"p{n}": nn.Linear(width, wide, bias=False) for n in range(len(pairs))}


def spread(teacher, student, heat, way):
    """How far apart the two are at each word (arXiv 1503.02531, 2306.13649). `forward` makes the
    student cover all the teacher holds possible, `reverse` only what it is sure of."""
    t = nn.log_softmax(teacher.astype(mx.float32) / heat, -1)
    s = nn.log_softmax(student.astype(mx.float32) / heat, -1)
    kl = nn.losses.kl_div_loss
    if way == "reverse":
        far = kl(t, s)
    elif way == "both":
        mid = mx.logaddexp(t, s) - math.log(2)
        far = (kl(mid, t) + kl(mid, s)) / 2
    else:
        far = kl(s, t)
    # softer answers have smaller slopes; this makes up for it
    return far * heat**2


class Orders:
    """What the user wants while it goes on."""

    def __init__(self, rate):
        self.wants, self.paused, self.rate = [], False, rate
        self.change = threading.Condition()
        threading.Thread(target=self.hear, daemon=True).start()

    def hear(self):
        for line in sys.stdin:
            try:
                one = json.loads(line)
            except ValueError:
                continue
            with self.change:
                if one["do"] == "pause":
                    self.paused = True
                elif one["do"] == "go":
                    self.paused = False
                elif one["do"] == "lr":
                    self.rate = float(one["value"])
                else:
                    self.wants.append(one["do"])
                self.change.notify_all()
        # Slave is gone: nobody could stop it any more
        with self.change:
            self.wants.append("stop")
            self.change.notify_all()

    def take(self):
        with self.change:
            if self.paused and not self.wants:
                say("state", state="paused")
                self.change.wait_for(lambda: not self.paused or self.wants)
                say("state", state="running")
            wants, self.wants = self.wants, []
            return wants, self.rate


def fingerprint(spec):
    """What has to be the same for a run to go on from its checkpoint as if nothing had been."""
    same = {k: v for k, v in spec.items() if k not in ("steps", "save_every", "check_every", "keep", "limit")}
    return hashlib.sha256(json.dumps(same, sort_keys=True).encode()).hexdigest()[:16]


RANGES = {
    "steps": (1, 10_000_000), "batch": (1, 1024), "gather": (1, 1024), "longest": (8, 1_000_000), "lr": (0, 1),
    "lr_end": (0, 1), "warmup": (0, 10_000_000), "weight_decay": (0, 10), "clip": (0, 1e6), "beta1": (0, 0.99999),
    "beta2": (0, 0.99999), "keep": (1, 1000), "check_every": (1, 10_000_000), "save_every": (1, 10_000_000),
}


def in_range(spec):
    for name, (least, most) in RANGES.items():
        value = spec.get(name)
        if value is not None and not least <= float(value) <= most:
            raise Problem(f"{name.replace('_', ' ')}: {least:g} to {most:g}")


def train(job):
    spec, out = job["spec"], Path(job["out"])
    in_range(spec)
    out.mkdir(parents=True, exist_ok=True)
    seed, only_test = int(spec.get("seed", 0)), job.get("test", False)
    mx.random.seed(seed)
    say("state", state="loading")
    model, tokenizer, config, _ = load(spec["model"])
    rules = spec["rules"]
    chosen = set_up(model, rules, config.get("new_layers", []))
    longest, size = int(spec.get("longest", 512)), int(spec.get("batch", 2))
    many = max(int(spec.get("gather", 1)), 1)
    rows = Rows(spec["data"], tokenizer, longest, spec.get("only_answers", True))
    held = Rows(spec["held"], tokenizer, longest, spec.get("only_answers", True)) if spec.get("held") else None

    learn = spec.get("teacher")
    teacher, pairs, soft = None, [], 0.0
    if learn:
        teacher, teacher_words, _, _ = load(learn["model"])
        teacher.freeze()
        teacher.eval()
        probe = "Gold 黄金 12.5% <|im_end|>"
        if teacher_words.encode(probe) != tokenizer.encode(probe):
            raise Problem("teacher and student cut text into different pieces, so their answers cannot be compared word by word; let the teacher write examples instead")
        pairs = [(int(p["student"]), int(p["teacher"])) for p in learn.get("layers") or []]
        for (s, t) in pairs:
            if not (0 <= s < len(model.layers) and 0 <= t < len(teacher.layers)):
                raise Problem(f"there is no pair of layers {s} and {t}")
        soft = float(learn.get("soft", 0.7))
        heat, way = float(learn.get("heat", 2.0)), learn.get("way", "forward")
        if heat <= 0 or not 0 <= soft <= 1:
            raise Problem("the temperature is above 0, and the share of the teacher 0 to 1")
        layer_share = float(learn.get("layer_share", 0.1))
    wide = teacher.layers[0].input_layernorm.weight.shape[0] if pairs else 0
    student = Student(model, pairs, wide)
    student_layers = {s for s, _ in pairs}

    # what is worked out a second time would drop others than the first
    drops = any(float(r.get("dropout", 0)) > 0 for r in rules if r["do"] in ("lora", "dora"))
    if spec.get("save_memory", True) and not drops:
        from mlx_lm.tuner.trainer import grad_checkpoint

        for kind in {type(layer): layer for layer in model.layers}.values():
            grad_checkpoint(kind)

    optimizer = make_optimizer(spec, chosen, rules)
    clip = float(spec.get("clip", 1.0))

    def loss(student, tokens, counts, theirs, their_layers):
        inputs, targets = tokens[:, :-1], tokens[:, 1:]
        if pairs:
            answer, mine = hidden(student.model, inputs, student_layers)
        else:
            answer, mine = student.model(inputs), {}
        total = mx.maximum(counts.sum(), 1)
        hard = (nn.losses.cross_entropy(answer.astype(mx.float32), targets) * counts).sum() / total
        if theirs is None:
            return hard, (hard, mx.array(0.0), mx.array(0.0))
        # models of one family may differ in words that are never used
        words = min(answer.shape[-1], theirs.shape[-1])
        far = (spread(theirs[..., :words], answer[..., :words], heat, way) * counts).sum() / total
        apart = mx.array(0.0)
        for n, (s, _) in enumerate(pairs):
            guess, true = student.bridge[f"p{n}"](mine[s]).astype(mx.float32), their_layers[n].astype(mx.float32)
            gap = mx.square(guess - true).mean(-1) / (mx.square(true).mean(-1) + 1e-6)
            apart = apart + (gap * counts).sum() / total / len(pairs)
        return (1 - soft) * hard + soft * far + layer_share * apart, (hard, far, apart)

    def ask(tokens):
        if teacher is None:
            return None, None
        if not pairs:
            theirs, layers = teacher(tokens[:, :-1]), None
        else:
            theirs, kept = hidden(teacher, tokens[:, :-1], {t for _, t in pairs})
            layers = [kept[t] for _, t in pairs]
        mx.eval(theirs, layers)
        return theirs, layers

    slope = nn.value_and_grad(student, loss)

    def by_layer(tree):
        found = {}
        for name, value in tree_flatten(tree):
            if name.startswith("model."):
                g = group_of(name[6:])
                found[g] = found.get(g, 0) + mx.square(value.astype(mx.float32)).sum()
        return {g: mx.sqrt(v) for g, v in found.items()}

    def measure(tokens, counts, theirs, layers):
        (_, parts), grads = slope(student, tokens, counts, theirs, layers)
        return parts, grads

    def apply(grads, rate):
        norms = by_layer(grads)
        if clip > 0:
            grads, whole = optim.clip_grad_norm(grads, clip)
        else:
            whole = mx.sqrt(sum(mx.square(g).sum() for _, g in tree_flatten(grads)))
        before = student.trainable_parameters()
        optimizer.update(student, grads)
        # a rate changed on the way takes that share of each step
        after = tree_map(lambda a, b: a + (b - a) * rate, before, student.trainable_parameters())
        student.update(after)
        return norms, whole

    trained = dict(tree_flatten(model.trainable_parameters()))
    say(
        "plan",
        examples=len(rows.rows),
        cut=rows.cut,
        held=len(held.rows) if held else 0,
        trains=sum(v.size for v in trained.values()),
        whole=sum(size_of(m) for _, m in leaves(model)),
        parts=[{"path": p, "rule": n} for p, n in sorted(chosen.items())][:2000],
    )
    optimizer.init(student.trainable_parameters())
    step, best, rate = 0, None, 1.0
    begin = job.get("from")
    if begin:
        step, best, rate = take_up(Path(begin), student, optimizer, fingerprint(spec), job.get("anew", False))
    # only now: what is compiled holds on to these very objects, and a checkpoint brings new ones
    state = [student.state, optimizer.state, mx.random.state]
    measured = mx.compile(measure, inputs=state, outputs=state)
    applied = mx.compile(apply, inputs=state, outputs=state)
    steps = min(int(spec["steps"]), step + 2) if only_test else int(spec["steps"])
    if step >= steps:
        raise Problem(f"this went {step} steps already; ask for more")
    limit = float(spec.get("limit") or 0)
    if not only_test:
        knows = will_learn(spec, *([Path(begin).parent] if begin else []))
        (out / "learned.json").write_text(json.dumps(knows))
    orders, spent, since = Orders(rate), 0.0, step
    sums, words = [0.0, 0.0, 0.0], 0
    every = max(int(spec.get("tell_every", 5)), 1)

    def judge():
        """Of the examples it does not learn from."""
        student.eval()
        total, count = [0.0, 0.0, 0.0], 0
        for at in range(0, min(len(held.rows), 200), size):
            tokens, counts = held.batch(range(at, min(at + size, len(held.rows), 200)))
            _, parts = loss(student, tokens, counts, *ask(tokens))
            n = counts.sum().item()
            total = [t + p.item() * n for t, p in zip(total, parts)]
            count += n
        student.train()
        return [t / max(count, 1) for t in total]

    def mark(step, reached):
        nonlocal best
        worth = judged(reached, soft) if reached else None
        if worth is not None and (best is None or worth < best["loss"]):
            best = {"step": step, "loss": worth}
        put_down(out, step, student, optimizer, best, fingerprint(spec), int(spec.get("keep", 3)), orders.rate)
        say("saved", step=step, best=best)

    if held and not only_test and step == 0:
        first = judge()
        best = {"step": 0, "loss": judged(first, soft)}
        say("held", step=0, hard=first[0], soft=first[1], layers=first[2])
    student.train()
    mx.reset_peak_memory()
    say("state", state="running")
    stopped = False
    if only_test:
        # the longest that will come tells what it takes
        far = sorted(range(len(rows.rows)), key=lambda n: -len(rows.rows[n][0]))[:size]
    while step < steps:
        wants, rate = orders.take()
        if "stop" in wants:
            stopped = True
            break
        begun = time.perf_counter()
        grads = None
        # chance as well comes from the seed and the step alone
        mx.random.seed(seed * 1_000_003 + step)
        for n in range(many):
            pick = far if only_test else order(len(rows.rows), size, seed, step * many + n)
            tokens, counts = rows.batch(pick)
            parts, more = measured(tokens, counts, *ask(tokens))
            grads = more if grads is None else tree_map(mx.add, grads, more)
            mx.eval(grads, parts)
            n_words = counts.sum().item()
            sums = [s + p.item() * n_words for s, p in zip(sums, parts)]
            words += n_words
        if many > 1:
            grads = tree_map(lambda g: g / many, grads)
        norms, whole = applied(grads, mx.array(rate))
        mx.eval(state, norms, whole)
        step += 1
        spent += time.perf_counter() - begun
        size_of_slope = whole.item()
        if not math.isfinite(size_of_slope) or not math.isfinite(sums[0]):
            raise Problem(f"the numbers ran away at step {step}: take a smaller learning rate, and go on from the last checkpoint")
        peak = mx.get_peak_memory()
        if limit and peak > limit * 1e9:
            raise Problem(f"it takes {peak / 1e9:.1f} GB, more than the {limit:g} GB allowed: a smaller batch, shorter examples or fewer trained parts take less")
        if step % every == 0 or step == steps:
            mean = [s / max(words, 1) for s in sums]
            say(
                "step",
                step=step,
                steps=steps,
                hard=mean[0],
                soft=mean[1] if teacher else None,
                layers=mean[2] if pairs else None,
                lr=optimizer.optimizers[-1].learning_rate.item() * rate,
                rate=rate,
                slope=size_of_slope,
                norms={g: v.item() for g, v in norms.items()},
                seconds=spent / (step - since),
                words=words / max(spent, 1e-9),
                memory=peak / 1e9,
            )
            sums, words, spent, since = [0.0, 0.0, 0.0], 0, 0.0, step
        reached = None
        if held and not only_test and (step % max(int(spec.get("check_every", 50)), 1) == 0 or step == steps):
            reached = judge()
            say("held", step=step, hard=reached[0], soft=reached[1], layers=reached[2])
            say("moved", step=step, by=moved(model, config))
        if not only_test and ("save" in wants or reached or step % max(int(spec.get("save_every", 100)), 1) == 0 or step == steps):
            mark(step, reached)
    if only_test:
        say("done", memory=mx.get_peak_memory() / 1e9, trains=sum(v.size for v in trained.values()))
        return
    if stopped and step:
        mark(step, None)
    say("done", step=step, stopped=stopped, best=best)


def judged(parts, soft):
    return (1 - soft) * parts[0] + soft * parts[1]


def moved(model, config):
    """How far each layer is from where it began, as a share of its size."""
    base, own = {}, {}
    for path, module in model.named_modules():
        if hasattr(module, "lora_a"):
            inner = getattr(module, "linear", None)
            if inner is None:
                continue
            change = (module.scale * module.lora_b.T) @ module.lora_a.T
            size = inner.weight if not isinstance(inner, nn.QuantizedLinear) else mx.dequantize(
                inner.weight, inner.scales, inner.get("biases"), inner.group_size, inner.bits, mode=inner.mode
            )
            g = group_of(path)
            own[g] = own.get(g, 0) + mx.square(change.astype(mx.float32)).sum()
            base[g] = base.get(g, 0) + mx.square(size.astype(mx.float32)).sum()
    if not own:
        return None
    mx.eval(own, base)
    return {g: math.sqrt(own[g].item() / max(base[g].item(), 1e-12)) for g in own}


def put_down(out, step, student, optimizer, best, spec, keep, rate):
    at = out / f"step-{step:07d}"
    making = out / f".making-{step}"
    if making.exists():
        shutil.rmtree(making)
    memory = {k: v for k, v in tree_flatten(optimizer.state) if isinstance(v, mx.array)}
    trained = dict(tree_flatten(student.trainable_parameters()))
    room_on_disk(out, sum(v.nbytes for v in [*memory.values(), *trained.values()]))
    making.mkdir()
    mx.save_safetensors(str(making / "trained.safetensors"), trained)
    mx.save_safetensors(str(making / "optimizer.safetensors"), memory)
    (making / "state.json").write_text(json.dumps({"step": step, "best": best, "spec": spec, "rate": rate, "scales": scales(student.model)}))
    if at.exists():
        shutil.rmtree(at)
    making.rename(at)
    stand = sorted(p for p in out.glob("step-*") if p.is_dir())
    held = {at.name, *([f"step-{best['step']:07d}"] if best else [])}
    for old in [p for p in stand if p.name not in held][: -(keep - 1) or None]:
        shutil.rmtree(old)


def scales(model) -> dict:
    return {path: module.scale for path, module in model.named_modules() if hasattr(module, "lora_a")}


def take_up(at: Path, student, optimizer, spec, anew):
    """Goes on from a checkpoint; `anew`: with other settings, so only the weights are taken."""
    state = json.loads((at / "state.json").read_text())
    weights = mx.load(str(at / "trained.safetensors"))
    mine = dict(tree_flatten(student.trainable_parameters()))
    fits = {k: v for k, v in weights.items() if k in mine and mine[k].shape == v.shape}
    if anew:
        # half of what it learned would be another model than the one it says it begins with
        lost = [k for k in weights if k.startswith("model.") and k not in fits]
        turned = [k for k in mine if k.endswith(".m") and k not in weights and f"{k[:-1]}lora_b" in fits]
        if lost or turned or not fits:
            raise Problem("these settings have no place for all that run learned: keep its parts and ranks, or make it a model first and train that")
        for path, scale in state["scales"].items():
            fits[f"model.{path}.lora_b"] *= scale / find(student.model, path).scale
        student.update(tree_unflatten(list(fits.items())))
        return 0, None, 1.0
    if state["spec"] != spec or len(fits) != len(mine):
        raise Problem("the settings are not those of this checkpoint: branch off from it instead")
    student.update(tree_unflatten(list(fits.items())))
    optimizer.state = tree_unflatten(list(mx.load(str(at / "optimizer.safetensors")).items()))
    return state["step"], state["best"], state["rate"]


def held_loss(model, rows):
    """At what it did not learn from; none if nothing was held back."""
    if rows is None:
        return None
    total = count = 0.0
    for at in range(0, min(len(rows.rows), 200), 4):
        tokens, counts = rows.batch(range(at, min(at + 4, len(rows.rows), 200)))
        each = nn.losses.cross_entropy(model(tokens[:, :-1]).astype(mx.float32), tokens[:, 1:])
        total += (each * counts).sum().item()
        count += counts.sum().item()
    return total / max(count, 1)


def bake(job):
    """Makes a whole model of a checkpoint, and sees that it does as well as the one that was
    trained. `bits`: of the parts that had LoRA in a quantized model. What they learned is less than
    one step between two 4 bit numbers, so rounding to these again would undo it."""
    spec, at, out, bits = job["spec"], Path(job["checkpoint"]), Path(job["out"]), int(job.get("bits", 16))
    if bits not in (8, 16):
        raise Problem("8 or 16 bits")
    model, tokenizer, config, source = load(spec["model"])
    set_up(model, spec["rules"], config.get("new_layers", []))
    trained = {k[6:]: v for k, v in mx.load(str(at / "trained.safetensors")).items() if k.startswith("model.")}
    model.load_weights(list(trained.items()), strict=False)
    model.eval()
    rows = None
    if spec.get("held"):
        rows = Rows(spec["held"], tokenizer, int(spec.get("longest", 512)), spec.get("only_answers", True))
    say("progress", text="Seeing how the trained one does")
    before = held_loss(model, rows)
    probes = [mx.array([tokenizer.encode(p)]) for p in PROBES]
    said = [model(p).astype(mx.float32) for p in probes]
    mx.eval(said)
    fused = []
    for name, module in model.named_modules():
        if not hasattr(module, "fuse"):
            continue
        was = module.linear
        whole = module.fuse(dequantize=True)
        if isinstance(was, nn.QuantizedLinear) and bits == 8:
            whole = nn.QuantizedLinear.from_linear(whole, was.group_size, 8)
            for key in ("quantization", "quantization_config"):
                if key in config:
                    config[key] = {**config[key], name: {"group_size": was.group_size, "bits": 8}}
        fused.append((name, whole))
    if fused:
        model.update_modules(tree_unflatten(fused))
    # each number in the kind it had; what was trained had more digits
    had = {}
    for file in source.glob("model*.safetensors"):
        had.update({k: v.dtype for k, v in mx.load(str(file)).items()})
    small = next((v for v in had.values() if mx.issubdtype(v, mx.floating)), mx.bfloat16)

    def kind(name, value):
        if not mx.issubdtype(value.dtype, mx.floating):
            return value.dtype
        was = had.get(name, small)
        # packed 4 bit numbers before, plain ones now
        return was if mx.issubdtype(was, mx.floating) else small

    weights = {k: v.astype(kind(k, v)) for k, v in tree_flatten(model.parameters())}
    write_model(out, weights, config, source, learned(at.parent))
    say("progress", text="Seeing whether the new model does as well")
    made, *_ = load(str(out))
    after = held_loss(made, rows)
    far, same, count, kl = 0.0, 0, 0, 0.0
    for p, b in zip(probes, said):
        a = made(p).astype(mx.float32)
        far = max(far, mx.abs(a - b).max().item())
        same += (a.argmax(-1) == b.argmax(-1)).sum().item()
        count += a.shape[1]
        kl += nn.losses.kl_div_loss(nn.log_softmax(a, -1), nn.log_softmax(b, -1)).sum().item()
    lost = before is not None and after > before * 1.1 + 0.02
    say(
        "done",
        path=str(out),
        same={"most": far, "same_word": same, "words": count, "kl": max(kl / count, 0.0), "before": before, "after": after, "lost": lost},
        licence=licence(spec["model"], source),
    )


# ---- exams: right, wrong, or said that it does not know

DECLINES = r"\b(i (do not|don'?t|am not|'?m not) (know|sure|certain)|not sure|no idea|cannot (say|tell|answer)|can'?t (say|tell|answer)|unknown to me)\b|不知道|不确定|不清楚|tidak (tahu|pasti)"


def flat(text):
    text = str(text).lower().replace("\u2212", "-")
    # 1,000 is 1000; 12.5 and -5 stay one word each, so that 5 is in neither
    text = re.sub(r"(?<=\d),(?=\d{3}(\D|$))", "", text)
    text = re.sub(r"(?<=\d)\.(?=\d)", "p", text)
    text = re.sub(r"(?<![\w-])-(?=\d)", "minus", text)
    words = re.sub(r"[^\w\s]", " ", text).split()
    return " ".join([w for w in words if w not in ("a", "an", "the")] or words)


def mark(answer, accepted, phrases=()):
    """`phrases`: how models here were taught to say that they do not know."""
    answer = answer.replace("\u2019", "'")
    if re.search(DECLINES, answer, re.I) or any(p and f" {p} " in f" {flat(answer)} " for p in map(flat, phrases)):
        return "unknown"
    told = f" {flat(answer)} "
    for right in map(flat, accepted):
        # words of scripts without spaces stand anywhere
        if right and (f" {right} " in told or (re.search(r"[\u3040-\u9fff]", right) and right in told)):
            return "right"
    return "wrong"


def says_itself(one):
    """The question holds an accepted answer already ("Who is the father of George Patton?"), so
    that repeating the question looks like a right one."""
    asked = f" {flat(one['question'])} "
    return any(f" {a} " in asked for a in map(flat, one["answers"]) if a)


def read_questions(file):
    found = []
    for at, line in enumerate(Path(file).read_text().split("\n"), 1):
        if line.strip():
            one = json.loads(line)
            if not one.get("question") or not one.get("answers"):
                raise Problem(f"{Path(file).name}, line {at}: each has a question and its answers")
            found.append(one)
    if not found:
        raise Problem(f"{Path(file).name} has no questions")
    return found


def once(questions):
    """Each question one time, whatever its letter case and spaces: held back and learned from must not be the same."""
    first = {}
    for q in questions:
        first.setdefault(" ".join(str(q["question"]).split()).lower(), q)
    return list(first.values())


def opening(tokenizer, one, prompt, with_facts):
    asked = one["question"]
    if with_facts:
        asked = f"Facts that were looked up:\n{one.get('facts') or '(nothing was found)'}\n\nQuestion: {asked}"
    messages = [{"role": "system", "content": prompt}] if prompt else []
    return chat(tokenizer, [*messages, {"role": "user", "content": asked}])


def answers(model, tokenizer, prompts, most, heat=0.0, seed=0, told=None):
    """Of many at once."""
    from mlx_lm import batch_generate
    from mlx_lm.sample_utils import make_sampler

    mx.random.seed(seed)
    done = []
    # alike in length together, then back into their order
    turn = sorted(range(len(prompts)), key=lambda n: len(prompts[n]))
    for at in range(0, len(turn), 256):
        these = turn[at : at + 256]
        # as one is done, the next takes its place
        made = batch_generate(
            model, tokenizer, [prompts[n] for n in these], max_tokens=most, sampler=make_sampler(temp=heat),
            completion_batch_size=64, prefill_batch_size=16,
        )
        done += zip(these, (t.strip() for t in made.texts))
        if told:
            told(len(done))
    return [text for _, text in sorted(done)]


def exam(job):
    model, tokenizer, *_ = load(job["model"])
    questions = read_questions(job["questions"])
    prompts = [opening(tokenizer, q, job.get("prompt"), job.get("with_facts")) for q in questions]
    told = answers(
        model, tokenizer, prompts, int(job.get("most", 48)),
        told=lambda n: say("progress", done=n, total=len(prompts)),
    )
    seen = set(learned(folder(job["model"]))["seen"])
    phrases = learned(*job.get("among", []))["phrases"]
    marks = []
    for a, q in zip(told, questions):
        # s: it learned from this one. A capital: the question holds its own answer. Neither counts
        # when models are compared
        letter = mark(a, q["answers"], phrases)[0]
        marks.append("s" if sum_of(q["question"]) in seen else letter.upper() if says_itself(q) else letter)
    count = lambda letter: sum(m.lower() == letter for m in marks)
    say(
        "done",
        right=count("r"),
        wrong=count("w"),
        unknown=count("u"),
        seen=count("s"),
        doubtful=sum(m.isupper() for m in marks),
        marks="".join(marks),
        answers=told,
    )


def sort_known(job):
    """What the model knows already is trained as it is; what it does not, as saying so (R-Tuning,
    arXiv 2311.09677)."""
    model, tokenizer, *_ = load(job["model"])
    questions = once(q for q in read_questions(job["questions"]) if not says_itself(q))
    if not questions:
        raise Problem("every question holds its own answer, so none can be marked")
    prompts = [opening(tokenizer, q, job.get("prompt"), False) for q in questions]
    tries, need = int(job.get("tries", 5)), float(job.get("need", 0.6))
    right, best = [0] * len(questions), [None] * len(questions)
    for n in range(tries):
        told = answers(
            model, tokenizer, prompts, int(job.get("most", 48)), heat=0.0 if n == 0 else float(job.get("heat", 0.7)), seed=n,
            told=lambda done, n=n: say("progress", done=n * len(prompts) + done, total=tries * len(prompts)),
        )
        for i, (a, q) in enumerate(zip(told, questions)):
            if mark(a, q["answers"]) == "right":
                right[i] += 1
                best[i] = best[i] or a
    known = [i for i, n in enumerate(right) if n / tries >= need]
    lost = [i for i, n in enumerate(right) if n == 0]
    rng = np.random.default_rng(int(job.get("seed", 0)))
    share = float(job.get("share", 0.5))
    if not 0 < share < 1:
        raise Problem("the share that says it does not know is between 0 and 1")
    # in between it is a guess either way: those are left out
    many = min(len(known) / (1 - share), len(lost) / share)
    known = rng.permutation(known)[: round(many * (1 - share))].tolist()
    lost = rng.permutation(lost)[: round(many * share)].tolist()
    if not known or not lost:
        raise Problem("the model knows all of these, or none; it needs both kinds to learn the difference")
    phrase, prompt = job.get("phrase") or "I don't know.", job.get("prompt")
    lines = []
    for i in rng.permutation(known + lost).tolist():
        q = questions[i]
        messages = [{"role": "system", "content": prompt}] if prompt else []
        messages += [
            {"role": "user", "content": q["question"]},
            {"role": "assistant", "content": phrase if i in set(lost) else best[i]},
        ]
        lines.append(json.dumps({"messages": messages}, ensure_ascii=False))
    write_split(job, lines)
    (Path(job["out"]) / "phrase.txt").write_text(phrase)
    say("done", known=len(known), unknown=len(lost), left_out=len(questions) - len(lines), examples=len(lines))


def write_split(job, lines):
    """Some are held back, to see how it does at what it did not learn from."""
    held = min(max(len(lines) // 10, 1), 200) if len(lines) > 5 else 0
    out = Path(job["out"])
    out.mkdir(parents=True, exist_ok=True)
    (out / "held.jsonl").write_text("\n".join(lines[:held]) + ("\n" if held else ""))
    (out / "data.jsonl").write_text("\n".join(lines[held:]) + "\n")


def write_examples(job):
    """The teacher writes the answers; where the right ones are known, only those are kept."""
    model, tokenizer, *_ = load(job["model"])
    asked = []
    for line in Path(job["questions"]).read_text().split("\n"):
        if line.strip():
            one = json.loads(line)
            asked.append(one if one.get("question") else {"question": one["prompt"]})
    asked = once(asked)
    prompts = [opening(tokenizer, q, job.get("prompt"), False) for q in asked]
    told = answers(
        model, tokenizer, prompts, int(job.get("most", 256)), heat=float(job.get("heat", 0.0)), seed=int(job.get("seed", 0)),
        told=lambda n: say("progress", done=n, total=len(prompts)),
    )
    lines, wrong = [], 0
    for q, a in zip(asked, told):
        if not a or (q.get("answers") and mark(a, q["answers"]) != "right"):
            wrong += 1
            continue
        lines.append(json.dumps({"messages": [{"role": "user", "content": q["question"]}, {"role": "assistant", "content": a}]}, ensure_ascii=False))
    if not lines:
        raise Problem("none of the teacher's answers was right")
    # whatever order the questions came in
    rng = np.random.default_rng(int(job.get("seed", 0)))
    write_split(job, [lines[n] for n in rng.permutation(len(lines)).tolist()])
    say("done", examples=len(lines), left_out=wrong)


JOBS = {
    "look": look, "about": about, "fetch": fetch, "grow": grow, "weigh": weigh, "inside": inside, "shrink": shrink, "train": train, "bake": bake,
    "exam": exam, "sort": sort_known, "write": write_examples,
}


def main():
    job = json.loads(Path(sys.argv[1]).read_text())
    try:
        if not mx.metal.is_available():
            raise Problem("this needs a Mac with Apple silicon")
        if job["do"] != "train":
            # when Slave is gone nobody waits for this any more; training looks after itself
            threading.Thread(target=lambda: (sys.stdin.read(), os._exit(1)), daemon=True).start()
            # room kept for later is room that a large model beside it may need
            mx.set_cache_limit(1 << 30)
        JOBS[job["do"]](job)
    except Problem as e:
        say("error", text=str(e))
        sys.exit(1)
    except Exception as e:
        import traceback

        traceback.print_exc()
        say("error", text=f"{type(e).__name__}: {e}"[:600])
        sys.exit(1)


if __name__ == "__main__":
    main()
