# /// script
# dependencies = ["pillow"]
# ///
"""Cuts the touchscreen's two field pictures from top-down renders, one for each alliance:
uv run tools/field-top/bake.py RED.png BLUE.png

Both are portrait pictures with the blue wall at the top, centered on the field, at PX_PER_M, and
see-through around the field. BLUE.png is turned around here, so its light has to come from the
opposite side for both to be lit from the same side of the screen.
"""

import sys
from pathlib import Path

from PIL import Image

PX_PER_M = 240
FIELD_WIDTH_M = 8.069
SIDE_M = 0.5
PANEL = (640, 1238)
PANEL_COLOR = (0x12, 0x13, 0x18, 255)
OUT = Path(__file__).parents[2] / "crates/app/assets/field"


def bake(path, name, turn):
    render = Image.open(path).convert("RGBA").rotate(turn)
    width = (FIELD_WIDTH_M + 2 * SIDE_M) * PX_PER_M
    height = width * PANEL[1] / PANEL[0]
    panel = Image.new("RGBA", (render.width + 40, render.height + 40), PANEL_COLOR)
    panel.alpha_composite(render, (20, 20))
    cx, cy = panel.width / 2, panel.height / 2
    box = (cx - width / 2, cy - height / 2, cx + width / 2, cy + height / 2)
    size = (2 * PANEL[0], 2 * PANEL[1])
    panel.resize(size, Image.LANCZOS, box=box).convert("RGB").save(OUT / name, optimize=True)
    print(OUT / name, size)


bake(sys.argv[1], "red-bottom.png", 0)
bake(sys.argv[2], "blue-bottom.png", 180)
