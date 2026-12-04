"""gdb-xbox-2.png: Xbox One and Series (the base), Xbox 360 from the
coloured "alternative" block.

Not cut: the second "alternative" d-pad, the "1a alternative" outlines and
"update 2 alternative" (round shoulder buttons, purple variant) below
y = 380.
"""

SHEET = "gdb-gamepad-2/gdb-xbox-2.png"

MEANS = {
    "a": "South (A)",
    "b": "East (B)",
    "x": "West (X)",
    "y": "North (Y)",
    "view": "Back (View)",
    "menu": "Start (Menu)",
    "back": "Back",
    "start": "Start",
    "home": "Guide (Xbox button)",
    "lb": "Left shoulder (LB)",
    "rb": "Right shoulder (RB)",
    "lt": "Left trigger (LT)",
    "rt": "Right trigger (RT)",
    "dpad": "D-pad",
    "dpad_arm_up": "D-pad up",
    "dpad_arm_down": "D-pad down",
    "dpad_arm_left": "D-pad left",
    "dpad_arm_right": "D-pad right",
}
for side, name in (("l", "Left"), ("r", "Right")):
    MEANS[f"stick_{side}"] = f"{name} stick"
    MEANS[f"stick_{side}_click"] = f"{name} stick click"
    for d in ("up", "down", "left", "right", "up_left", "up_right", "down_left", "down_right"):
        MEANS[f"stick_{side}_{d}"] = f"{name} stick {d.replace('_', '-')}"


def anim(path, button, frames=4):
    """A flat still followed by its press animation."""
    return [f"{path}/{button}"] + [f"{path}/{button}_press#{i}" for i in range(frames)]


def sticks(path, side, xs, y_click, ys):
    """A stick's click above its 3x3 tilt grid (the centre is at rest)."""
    s = f"stick_{side}"
    grid = [
        [f"{s}_up_left", f"{s}_up", f"{s}_up_right"],
        [f"{s}_left", s, f"{s}_right"],
        [f"{s}_down_left", f"{s}_down", f"{s}_down_right"],
    ]
    cells = [(f"{path}/{s}_click", xs[1], y_click, 18, 18)]
    for y, row in zip(ys, grid):
        cells += [(f"{path}/{n}", x, y, 18, 18) for x, n in zip(xs, row)]
    return {"name": f"{path} {s}", "cells": cells, "tight": True}


FACE = ["x", "a", "y", "b", "view", "menu"]
ONE = "xbox_one/large"
GROUPS = [
    {
        "name": "large face",
        "grid": ([16, 48, 64, 80, 96], [32, 48, 64, 80, 96, 112], 16, 16),
        "rows": [anim(ONE, b) for b in FACE],
        "tight": True,
    },
    {
        "name": "small face",
        "grid": ([448, 480, 496, 512, 528], [33, 49, 65, 81, 97, 113], 16, 16),
        "rows": [anim("xbox_one/small", b) for b in FACE],
        "tight": True,
    },
    {
        "name": "shoulders",
        "grid": ([336, 368, 384, 400, 416], [48, 64, 80, 96, 112], 16, 16),
        "rows": [anim(ONE, b) for b in ["lt", "rt", "lb", "rb", "home"]],
        "tight": True,
    },
    {
        "name": "d-pad",
        "cells": [
            (f"{ONE}/dpad", 131, 51, 26, 26),
            (f"{ONE}/dpad_arm_up", 163, 49, 10, 14),
            (f"{ONE}/dpad_arm_down", 179, 49, 10, 14),
            (f"{ONE}/dpad_arm_left", 161, 66, 14, 10),
            (f"{ONE}/dpad_arm_right", 177, 66, 14, 10),
            (f"{ONE}/dpad_arm_up_press#0", 131, 81, 10, 14),
            (f"{ONE}/dpad_arm_up_press#1", 163, 81, 10, 14),
            (f"{ONE}/dpad_arm_down_press#0", 147, 81, 10, 14),
            (f"{ONE}/dpad_arm_down_press#1", 179, 81, 10, 14),
            (f"{ONE}/dpad_arm_left_press#0", 129, 98, 14, 10),
            (f"{ONE}/dpad_arm_left_press#1", 162, 98, 14, 10),
            (f"{ONE}/dpad_arm_right_press#0", 145, 98, 14, 10),
            (f"{ONE}/dpad_arm_right_press#1", 177, 98, 14, 10),
        ],
    },
    sticks(ONE, "l", [197, 215, 233], 31, [53, 71, 89]),
    sticks(ONE, "r", [261, 279, 297], 31, [53, 71, 89]),
    {
        "name": "360 face",
        "grid": ([16, 32, 48, 64, 80], [176, 192, 208, 224], 16, 16),
        "rows": [anim("xbox360/large", b) for b in ["x", "a", "y", "b"]],
        "tight": True,
    },
    {
        "name": "360 small face",
        "grid": ([241, 257, 273, 289, 305], [177, 193, 209, 225], 16, 16),
        "rows": [anim("xbox360/small", b) for b in ["x", "a", "y", "b"]],
        "tight": True,
    },
    {
        "name": "360 guide",
        "grid": ([160, 176, 192, 208, 224], [192], 16, 16),
        "rows": [anim("xbox360/large", "home")],
        "tight": True,
    },
    {
        "name": "360 back and start",
        "grid": ([160, 176, 192, 208, 224], [211, 227], 15, 14),
        "rows": [anim("xbox360/large", "back"), anim("xbox360/large", "start")],
    },
]
