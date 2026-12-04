"""gdb-keyboard-2.png: keys and mouse. Keys are named as vanilla names them
after `key.keyboard.` (`left.shift`, `page.up`), so a bind finds its glyph
by name.

The four keyboards are one key's four press frames, 112 px apart; the
first is also the still. Not cut: the corded mice, the full mice, the key
legends without keys, the icon variants of the navigation keys, the blank
keys and the pointers.
"""

SHEET = "gdb-gamepad-2/gdb-keyboard-2.png"

MEANS = {
    "mouse": "Mouse",
    "mouse_pressed": "Mouse, both buttons",
    "mouse_middle": "Middle mouse button",
    "mouse_wheel": "Mouse wheel",
}

FRAME_PITCH = 112
K = "keyboard/large"


def key(name, x, row, width=16):
    """A key on the first keyboard: its still and its four frames."""
    y = 16 + 16 * row
    MEANS.setdefault(name, f"Key {name}")
    return [(f"{K}/{name}", x, y, width, 16)] + [
        (f"{K}/{name}_press#{i}", x, y + FRAME_PITCH * i, width, 16) for i in range(4)
    ]


def keys(names, x, row):
    """Keys 16 wide side by side from `x`."""
    return [c for i, n in enumerate(names) for c in key(n, x + 16 * i, row)]


ROWS = (
    key("escape", 32, 0)
    + keys([f"f{i}" for i in range(1, 13)], 64, 0)
    + keys(["grave.accent", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "minus", "equal"], 48, 1)
    + key("backspace", 260, 1, 24)
    + key("tab", 36, 2, 24)
    + keys(list("qwertyuiop") + ["left.bracket", "right.bracket", "backslash"], 64, 2)
    + key("caps.lock", 36, 3, 24)
    + keys(list("asdfghjkl") + ["semicolon", "apostrophe"], 64, 3)
    + key("enter", 244, 3, 24)
    + key("left.shift", 36, 4, 24)
    + keys(list("zxcvbnm") + ["comma", "period", "slash"], 64, 4)
    + key("right.shift", 244, 4, 24)
    + key("up", 320, 4)
    + key("left.control", 36, 5, 24)
    + key("left.alt", 68, 5, 24)
    + key("space", 100, 5, 104)
    + key("right.alt", 212, 5, 24)
    + key("right.control", 244, 5, 24)
    + keys(["left", "down", "right"], 304, 5)
)

NAV = ["insert", "home", "delete", "end", "page.up", "page.down"]
for n in NAV:
    MEANS[n] = f"Key {n}"

GROUPS = [
    {"name": "keys", "cells": ROWS, "tight": True},
    {
        "name": "navigation keys",
        "grid": ([416, 416, 432, 448, 464], [224 + 16 * i for i in range(6)], 16, 16),
        "rows": [[f"{K}/{n}"] + [f"{K}/{n}_press#{i}" for i in range(4)] for n in NAV],
        "tight": True,
    },
    {
        "name": "mouse",
        "cells": [
            (f"{K}/mouse", 420, 160, 24, 17),
            (f"{K}/mouse_pressed", 420, 177, 24, 16),
            (f"{K}/mouse_middle", 420, 192, 24, 17),
            (f"{K}/mouse_wheel", 452, 192, 24, 17),
        ],
    },
]
