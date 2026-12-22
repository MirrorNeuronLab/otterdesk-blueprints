"""The model recipe pins the published timestamp-enabled image."""

import json
import re
from pathlib import Path


def test_model_recipe_pins_the_serving_image_by_digest():
    path = Path(__file__).parents[1] / "execution.json"
    recipe = json.loads(path.read_text())["runtime"]["models"]["transcribe"]
    assert re.fullmatch(
        r"docker\.io/homerquan/nvidia-transcribe@sha256:[0-9a-f]{64}",
        recipe["model_spec"]["docker"]["image"],
    )
