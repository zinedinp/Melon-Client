"""gdb-playstation-2.png: DualShock 4 (the base, with touchpad, Share and
Options) and the PlayStation 3's Select and Start from "update 2".

Not cut: "alternative", "blank", "1a alternative", the red variant and the
rest of "update 2 alternative" (its d-pad is the only one on the sheet and
is taken).
"""

SHEET = "gdb-gamepad-2/gdb-playstation-2.png"

MEANS = {
    "cross": "South (Cross)",
    "circle": "East (Circle)",
    "square": "West (Square)",
    "triangle": "North (Triangle)",
    "share": "Back (Share)",
    "options": "Start (Options)",
    "select": "Back (Select)",
    "start": "Start",
    "touchpad": "Touchpad click",
    "l1": "Left shoulder (L1)",
    "r1": "Right shoulder (R1)",
    "l2": "Left trigger (L2)",
    "r2": "Right trigger (R2)",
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


def row(path, button, flat, xs, y, w, h):
    """A flat still at `flat` and its press frames at `xs`, all one row."""
    names = anim(path, button)
    return [(names[0], flat, y, w, h)] + [(n, x, y, w, h) for n, x in zip(names[1:], xs)]


FACE = ["triangle", "circle", "cross", "square"]
PS4 = "ps4/large"
FRAMES = [368, 384, 400, 416]
GROUPS = [
    {
        "name": "large face",
        "grid": ([16, 48, 64, 80, 96], [32, 48, 64, 80], 16, 16),
        "rows": [anim(PS4, b) for b in FACE],
        "tight": True,
    },
    {
        "name": "small face",
        "grid": ([448, 480, 496, 512, 528], [32, 48, 64, 80], 16, 16),
        "rows": [anim("ps4/small", b) for b in FACE],
        "tight": True,
    },
    {
        "name": "options and share",
        "cells": row(PS4, "options", 339, [x + 3 for x in FRAMES], 50, 10, 15)
        + row(PS4, "share", 339, [x + 3 for x in FRAMES], 65, 10, 15),
        "tight": True,
    },
    {
        "name": "shoulders",
        "cells": row(PS4, "l2", 336, FRAMES, 80, 16, 16)
        + row(PS4, "r2", 336, FRAMES, 96, 16, 16)
        + row(PS4, "l1", 336, FRAMES, 114, 16, 14)
        + row(PS4, "r1", 336, FRAMES, 130, 16, 14),
        "tight": True,
    },
    {
        "name": "d-pad arms",
        "cells": row(PS4, "dpad_arm_up", 339, [x + 3 for x in FRAMES], 144, 10, 17)
        + row(PS4, "dpad_arm_right", 336, FRAMES, 163, 15, 14)
        + row(PS4, "dpad_arm_down", 339, [x + 3 for x in FRAMES], 176, 10, 17)
        + row(PS4, "dpad_arm_left", 337, [x + 1 for x in FRAMES], 195, 15, 14),
    },
    {"name": "d-pad", "cells": [(f"{PS4}/dpad", 17, 505, 30, 30)]},
    {
        "name": "touchpad",
        "cells": row(PS4, "touchpad", 147, [196, 228, 260, 292], 145, 25, 16),
    },
    sticks(PS4, "l", [197, 215, 233], 31, [53, 71, 89]),
    sticks(PS4, "r", [261, 279, 297], 31, [53, 71, 89]),
    {
        "name": "ps3 start and select",
        "cells": row("ps3/large", "start", 257, [273, 289, 305, 321], 228, 15, 11)
        + row("ps3/large", "select", 257, [273, 289, 305, 321], 244, 15, 11),
    },
]
