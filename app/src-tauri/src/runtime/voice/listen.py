"""Writes down what is said. Each line in: {"sound": base64 of 16 kHz mono PCM16, "words": names to
expect}. Each line out: {"text"} or {"error"}. Ends when Slave does: its end of the pipe closes."""

import base64
import json
import os
import sys

# whatever a library prints must not be taken for an answer
answers = os.fdopen(os.dup(1), "w", encoding="utf-8")
os.dup2(2, 1)


def answer(**what):
    print(json.dumps(what), file=answers, flush=True)


import numpy as np  # noqa: E402
from mlx_audio.stt.utils import load_model  # noqa: E402

model = load_model(sys.argv[1])
answer(text="")
for line in sys.stdin:
    try:
        asked = json.loads(line)
        sound = np.frombuffer(base64.b64decode(asked["sound"]), "<i2").astype(np.float32) / 32768
        answer(text=model.generate(sound, system_prompt=asked["words"] or None).text.strip())
    except Exception as e:
        answer(error=f"{type(e).__name__}: {e}")
