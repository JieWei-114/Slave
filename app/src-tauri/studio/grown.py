"""A model with parts the published one does not have: adapters after attention or the feed-forward
network, and learned scales. mlx-lm builds it by way of `model_file` in config.json."""

import importlib
from dataclasses import dataclass, field, fields

import mlx.core as mx
import mlx.nn as nn


class Adapter(nn.Module):
    """Down to a few numbers, a bend, and up again, added to what was there. `up` begins at zero,
    so at first it changes nothing."""

    def __init__(self, dims: int, size: int):
        super().__init__()
        self.down = nn.Linear(dims, size, bias=False)
        self.up = nn.Linear(size, dims, bias=False)
        self.up.weight = mx.zeros_like(self.up.weight)

    def __call__(self, x):
        return x + self.up(nn.gelu_approx(self.down(x)))


class Scale(nn.Module):
    """One factor for each number that passes; all begin at one."""

    def __init__(self, dims: int):
        super().__init__()
        self.weight = mx.ones((dims,))

    def __call__(self, x):
        return x * self.weight


def make(part: dict, dims: int):
    return Adapter(dims, part["size"]) if part["kind"] == "adapter" else Scale(dims)


def widen_block(kind):
    class Block(kind):
        def __call__(self, x, mask=None, cache=None):
            r = self.self_attn(self.input_layernorm(x), mask, cache)
            if "extra_attn" in self:
                r = self.extra_attn(r)
            h = x + r
            r = self.mlp(self.post_attention_layernorm(h))
            if "extra_mlp" in self:
                r = self.extra_mlp(r)
            return h + r

    return Block


def add_parts(model, parts: list):
    """`parts`: {layer, place: attn|mlp, kind: adapter|scale, size}."""
    for part in parts:
        layer = model.layers[part["layer"]]
        if not getattr(type(layer), "takes_parts", False):
            block = widen_block(type(layer))
            block.takes_parts = True
            layer.__class__ = block
        dims = layer.input_layernorm.weight.shape[0]
        layer[f"extra_{part['place']}"] = make(part, dims)


@dataclass
class ModelArgs:
    base: object
    parts: list = field(default_factory=list)

    @classmethod
    def from_dict(cls, config):
        kind = importlib.import_module(f"mlx_lm.models.{config['model_type']}")
        known = {f.name for f in fields(kind.ModelArgs)}
        base = kind.ModelArgs.from_dict({k: v for k, v in config.items() if k in known})
        return cls(base, config.get("extra_parts", []))


def Model(args: ModelArgs):
    kind = importlib.import_module(f"mlx_lm.models.{args.base.model_type}")
    model = kind.Model(args.base)
    add_parts(model, args.parts)
    return model
