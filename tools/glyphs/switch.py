"""gdb-switch-2.png: Switch Pro (the base) and the left Joy-Con's arrow
buttons, which stand in for its d-pad.

Not cut: "alternative", "blank", "1a alternative", "update 2" and
"update 2 alternative".
"""

SHEET = "gdb-gamepad-2/gdb-switch-2.png"

MEANS = {
    "a": "East (A)",
    "b": "South (B)",
    "x": "North (X)",
    "y": "West (Y)",
    "plus": "Start (+)",
    "minus": "Back (-)",
    "home": "Guide (Home)",
    "capture": "Misc (Capture)",
    "l": "Left shoulder (L)",
    "r": "Right shoulder (R)",
    "zl": "Left trigger (ZL)",
    "zr": "Right trigger (ZR)",
    "sl": "Left paddle (SL)",
    "sr": "Right paddle (SR)",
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


PRO = "switch_pro/large"
ARROWS = ["dpad_arm_up", "dpad_arm_right", "dpad_arm_down", "dpad_arm_left"]
SHOULDER = [337, 353, 369, 385]
GROUPS = [
    {
        "name": "large face",
        "grid": ([16, 48, 64, 80, 96], [32, 48, 64, 80], 16, 16),
        "rows": [anim(PRO, b) for b in ["b", "a", "y", "x"]],
        "tight": True,
    },
    {
        "name": "large joy-con arrows",
        "grid": ([16, 48, 64, 80, 96], [96, 112, 128, 144], 16, 16),
        "rows": [anim("joycon_left/large", b) for b in ARROWS],
        "tight": True,
    },
    {
        "name": "small face",
        "grid": ([448, 480, 496, 512, 528], [32, 48, 64, 80], 16, 16),
        "rows": [anim("switch_pro/small", b) for b in ["b", "a", "y", "x"]],
        "tight": True,
    },
    {
        "name": "small joy-con arrows",
        "grid": ([448, 480, 496, 512, 528], [96, 112, 128, 144], 16, 16),
        "rows": [anim("joycon_left/small", b) for b in ARROWS],
        "tight": True,
    },
    {
        "name": "system buttons",
        "cells": [
            (f"{PRO}/capture", 130, 34, 12, 12),
            (f"{PRO}/home", 146, 34, 12, 12),
            (f"{PRO}/plus", 114, 131, 12, 12),
            (f"{PRO}/minus", 114, 149, 12, 8),
            ("switch_pro/small/plus", 435, 131, 11, 11),
            ("switch_pro/small/minus", 435, 149, 11, 7),
        ],
    },
    {
        "name": "shoulders",
        "cells": row(PRO, "zl", 305, SHOULDER, 49, 14, 16)
        + row(PRO, "zr", 305, SHOULDER, 65, 14, 16)
        + row(PRO, "l", 305, SHOULDER, 83, 14, 14)
        + row(PRO, "r", 305, SHOULDER, 99, 14, 14)
        + row(PRO, "sl", 305, SHOULDER, 116, 14, 13)
        + row(PRO, "sr", 305, SHOULDER, 132, 14, 13),
        "tight": True,
    },
    {
        "name": "d-pad",
        "cells": [
            (f"{PRO}/dpad", 195, 115, 26, 26),
            (f"{PRO}/dpad_arm_up", 227, 113, 10, 14),
            (f"{PRO}/dpad_arm_down", 243, 113, 10, 14),
            (f"{PRO}/dpad_arm_left", 225, 130, 14, 10),
            (f"{PRO}/dpad_arm_right", 241, 130, 14, 10),
            (f"{PRO}/dpad_arm_up_press#0", 195, 145, 10, 14),
            (f"{PRO}/dpad_arm_up_press#1", 227, 145, 10, 14),
            (f"{PRO}/dpad_arm_down_press#0", 211, 145, 10, 14),
            (f"{PRO}/dpad_arm_down_press#1", 243, 145, 10, 14),
            (f"{PRO}/dpad_arm_left_press#0", 193, 162, 14, 10),
            (f"{PRO}/dpad_arm_left_press#1", 226, 162, 14, 10),
            (f"{PRO}/dpad_arm_right_press#0", 209, 162, 14, 10),
            (f"{PRO}/dpad_arm_right_press#1", 241, 162, 14, 10),
        ],
    },
    sticks(PRO, "l", [165, 183, 201], 31, [53, 71, 89]),
    sticks(PRO, "r", [229, 247, 265], 31, [53, 71, 89]),
]
