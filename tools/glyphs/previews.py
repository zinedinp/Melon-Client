"""Gamepad_Spritesheet_BlackOutline.png: a picture of each controller, to
show which player holds which (48x48 cells, 5 by 4). A set names its
picture in set.json ("preview"); sets without one take their parent's.

The sheet without outline and the one with a shadow stay in art/ uncut.
"""

SHEET = "gamepads/Gamepad_Spritesheet_BlackOutline.png"

NAMES = [
    ["dualshock4_black", "dualshock_grey_lightbar", "dualshock3_navy", "dualshock_grey", "xbox_one_white"],
    ["xbox360_white", "joycon_grip_neon", "joycons_neon", "switch_handheld_neon", "joycon_grip_grey"],
    ["joycons_grey", "switch_handheld_grey", "keyboard_mouse", "arcade_stick", "arcade_stick_two"],
    ["nes", "snes", "genesis", "xbox_series_white", "dualsense"],
]

MEANS = {
    "dualshock4_black": "DualShock 4, black",
    "dualshock_grey_lightbar": "DualShock, grey (light bar?)",
    "dualshock3_navy": "DualShock 3",
    "dualshock_grey": "DualShock, grey",
    "xbox_one_white": "Xbox One, white",
    "xbox360_white": "Xbox 360, white",
    "joycon_grip_neon": "Joy-Con pair in the grip, neon",
    "joycons_neon": "Joy-Cons apart, neon",
    "switch_handheld_neon": "Switch handheld, neon",
    "joycon_grip_grey": "Joy-Con pair in the grip, grey",
    "joycons_grey": "Joy-Cons apart, grey",
    "switch_handheld_grey": "Switch handheld, grey",
    "keyboard_mouse": "Keyboard and mouse",
    "arcade_stick": "Arcade stick",
    "arcade_stick_two": "Arcade stick, two players",
    "nes": "NES controller",
    "snes": "SNES controller",
    "genesis": "Mega Drive / Genesis controller",
    "xbox_series_white": "Xbox Series, white",
    "dualsense": "DualSense",
}

GROUPS = [
    {
        "name": "previews",
        "grid": ([48 * c for c in range(5)], [48 * r for r in range(4)], 48, 48),
        "rows": [[f"previews/{n}" for n in row] for row in NAMES],
    }
]
