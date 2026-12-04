"""Every glyph set: what it inherits and which sprite shows which button.

Written to <set>/set.json. A set is named as `automatix::Family::glyph_set`
names it. `preview` names its picture in previews/ (inherited like the rest). `buttons` maps `automatix::Button` (and the trigger axes) in
snake_case to a sprite; a set takes its parent's map and overrides it, and
every lookup ends in `common`. Sticks and d-pad need no entry: their sprites
have the same names in every set (`stick_l_click`, `dpad_up`).

Nintendo pads are mapped by position, as SDL reports them; with
`ButtonLayout::ByLabel` the game swaps South/East and West/North back
before it looks a glyph up.
"""

XBOX = {
    "south": "a",
    "east": "b",
    "west": "x",
    "north": "y",
    "back": "view",
    "start": "menu",
    "guide": "home",
    "misc1": "share",
    "left_shoulder": "lb",
    "right_shoulder": "rb",
    "left_trigger": "lt",
    "right_trigger": "rt",
}

SETS = {
    "common": {
        "buttons": {
            "left_stick": "stick_l_click",
            "right_stick": "stick_r_click",
            "dpad_up": "dpad_up",
            "dpad_down": "dpad_down",
            "dpad_left": "dpad_left",
            "dpad_right": "dpad_right",
            "right_paddle1": "p1",
            "right_paddle2": "p2",
            "left_paddle1": "p3",
            "left_paddle2": "p4",
            "touchpad": "touchpad",
        }
    },
    "xbox_one": {"preview": "xbox_one_white", "buttons": XBOX},
    "xbox360": {"parent": "xbox_one", "preview": "xbox360_white", "buttons": {"back": "back", "start": "start"}},
    "xbox_elite": {"parent": "xbox_one", "preview": "xbox_elite"},
    "generic": {
        "parent": "xbox_one",
        "preview": "dualshock_grey",
        "buttons": {"south": "south", "east": "east", "west": "west", "north": "north"},
    },
    "ps4": {
        "preview": "dualshock4_black",
        "buttons": {
            "south": "cross",
            "east": "circle",
            "west": "square",
            "north": "triangle",
            "back": "share",
            "start": "options",
            "guide": "home",
            "left_shoulder": "l1",
            "right_shoulder": "r1",
            "left_trigger": "l2",
            "right_trigger": "r2",
        }
    },
    "ps3": {"parent": "ps4", "preview": "dualshock3_navy", "buttons": {"back": "select", "start": "start"}},
    "ps5": {"parent": "ps4", "preview": "dualsense", "buttons": {"back": "create", "misc1": "mute"}},
    "switch_pro": {
        "preview": "switch_pro",
        "buttons": {
            "south": "b",
            "east": "a",
            "west": "y",
            "north": "x",
            "back": "minus",
            "start": "plus",
            "guide": "home",
            "misc1": "capture",
            "left_shoulder": "l",
            "right_shoulder": "r",
            "left_trigger": "zl",
            "right_trigger": "zr",
        }
    },
    "joycon_left": {
        "parent": "switch_pro",
        "preview": "joycons_neon",
        "buttons": {
            "dpad_up": "dpad_arm_up",
            "dpad_down": "dpad_arm_down",
            "dpad_left": "dpad_arm_left",
            "dpad_right": "dpad_arm_right",
        },
    },
    "joycon_right": {"parent": "switch_pro", "preview": "joycons_neon"},
    "joycon_pair": {
        "parent": "joycon_left",
        "preview": "joycon_grip_neon",
        "buttons": {"right_paddle1": "sr", "left_paddle1": "sl", "right_paddle2": "sl", "left_paddle2": "sr"},
    },
    "joycon2_pair": {"parent": "joycon_pair", "preview": "joycon2_pair", "buttons": {"misc2": "c"}},
    "switch2_pro": {"parent": "switch_pro", "preview": "switch2_pro", "buttons": {"misc2": "c"}},
    "wiiu_pro": {"parent": "switch_pro", "preview": "wiiu_pro"},
    "8bitdo": {"parent": "switch_pro", "preview": "snes"},
    "gamecube": {
        "parent": "switch_pro",
        "preview": "gamecube",
        "buttons": {
            "south": "a",
            "west": "b",
            "east": "x",
            "north": "y",
            "start": "start",
            "right_shoulder": "z",
            "left_trigger": "l",
            "right_trigger": "r",
        },
    },
    "steam_deck": {
        "parent": "xbox_one",
        "preview": "steam_deck",
        "buttons": {
            "guide": "steam",
            "misc1": "quick_access",
            "right_paddle1": "r4",
            "left_paddle1": "l4",
            "right_paddle2": "r5",
            "left_paddle2": "l5",
        },
    },
    "steam_controller": {"parent": "steam_deck", "preview": "steam_controller"},
    "stadia": {"parent": "xbox_one", "preview": "stadia"},
    "luna": {"parent": "xbox_one", "preview": "luna"},
    "shield": {"parent": "xbox_one", "preview": "shield"},
    "keyboard": {"preview": "keyboard_mouse"},
    "nintendo_classic": {"parent": "switch_pro", "preview": "nes"},
}
