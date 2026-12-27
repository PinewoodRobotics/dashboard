# /// script
# dependencies = ["pillow"]
# ///
"""Cuts the touchscreen's field from the top-down render: uv run tools/field-top/bake.py RENDER.png

RENDER is a portrait picture with the blue wall at the top, centered on the field, at PX_PER_M,
and see-through around the field.
"""

import sys
from pathlib import Path

from PIL import Image

PX_PER_M = 240
FIELD_WIDTH_M = 8.069
SIDE_M = 0.5
PANEL = (640, 1238)
PANEL_COLOR = (0x12, 0x13, 0x18, 255)
OUT = Path(__file__).parents[2] / "crates/app/assets/field/top.png"

render = Image.open(sys.argv[1]).convert("RGBA")
width = (FIELD_WIDTH_M + 2 * SIDE_M) * PX_PER_M
height = width * PANEL[1] / PANEL[0]
panel = Image.new("RGBA", (render.width + 40, render.height + 40), PANEL_COLOR)
panel.alpha_composite(render, (20, 20))
cx, cy = panel.width / 2, panel.height / 2
box = (cx - width / 2, cy - height / 2, cx + width / 2, cy + height / 2)
size = (2 * PANEL[0], 2 * PANEL[1])
panel.resize(size, Image.LANCZOS, box=box).convert("RGB").save(OUT, optimize=True)
print(OUT, size)
