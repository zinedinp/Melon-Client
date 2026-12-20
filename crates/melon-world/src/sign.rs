//! Signs: what they say, and where their text goes (`SignBlockEntity`, `AbstractSignRenderer`).

use std::f32::consts::PI;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use melon_protocol::component::{Component, decode};
use miraculix::cast::Cast;
use pumpkin_data::dye_color::DyeColor;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_nbt::tag::NbtTag;
use pumpkin_protocol::ser::nbt_tag_to_json_ext;

use crate::particle::client::{block_name, prop};

/// `SignText.LINES`.
pub const LINES: usize = 4;

/// `AbstractSignRenderer.BRIGHT_TEXT_COLORS`, by dye id.
const BRIGHT_TEXT_COLORS: [u32; 16] = [
    0xFFFF_FFFF, // white
    0xFFFF_681F, // orange
    0xFFFF_00FF, // magenta
    0xFF9A_C0CD, // light blue
    0xFFFF_FF00, // yellow
    0xFFBF_FF00, // lime
    0xFFFF_69B4, // pink
    0xFF80_8080, // gray
    0xFFD3_D3D3, // light gray
    0xFF00_FFFF, // cyan
    0xFFA0_20F0, // purple
    0xFF00_00FF, // blue
    0xFF8B_4513, // brown
    0xFF00_FF00, // green
    0xFFFF_0000, // red
    0xFF00_0000, // black
];
/// The outline of glowing black text.
const BLACK_OUTLINE: u32 = 0xFFF0_EBCC;

/// `SignTextSlot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignSide {
    Back,
    Front,
}

impl SignSide {
    /// `SignTextSlot.STREAM_CODEC`.
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        if id == 1 { Self::Front } else { Self::Back }
    }

    #[must_use]
    pub const fn id(self) -> i32 {
        match self {
            Self::Back => 0,
            Self::Front => 1,
        }
    }
}

/// `SignText`: one side's lines.
#[derive(Clone, Debug, PartialEq)]
pub struct SignText {
    pub messages: [Component; LINES],
    pub color: DyeColor,
    pub glowing: bool,
}

impl Default for SignText {
    fn default() -> Self {
        Self {
            messages: std::array::from_fn(|_| Component::empty()),
            color: DyeColor::Black,
            glowing: false,
        }
    }
}

impl SignText {
    /// `SignText.CODEC`; `None` for what it refuses.
    fn from_nbt(tag: &NbtCompound) -> Option<Self> {
        let line = |tag: &NbtTag| decode::component(&nbt_tag_to_json_ext(tag, true));
        let messages: &[NbtTag; LINES] = tag.get_list("messages")?.try_into().ok()?;
        let color = match tag.get("color") {
            Some(NbtTag::String(name)) => DyeColor::by_name(name)?,
            Some(_) => return None,
            None => DyeColor::Black,
        };
        Some(Self {
            messages: messages.each_ref().map(line),
            color,
            glowing: tag.get_bool("has_glowing_text").unwrap_or(false),
        })
    }

    /// The same colour and glow with other lines, as the edit screen sets them.
    #[must_use]
    pub fn with_lines(&self, lines: &[String; LINES]) -> Self {
        Self {
            messages: lines.each_ref().map(|line| Component::text(line.as_str())),
            ..*self
        }
    }

    /// Whether no line says anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages
            .iter()
            .all(|line| line.plain_text().is_empty())
    }

    /// The text's colour (`0xAARRGGBB`): darkened unless it glows.
    #[must_use]
    pub fn text_color(&self) -> u32 {
        if self.glowing {
            BRIGHT_TEXT_COLORS[usize::from(self.color.id())]
        } else {
            dark_text_color(self.color)
        }
    }

    /// The outline of glowing text; `near` is `isOutlineVisible`, which black text doesn't need.
    #[must_use]
    pub fn outline_color(&self, near: bool) -> Option<u32> {
        if !self.glowing {
            None
        } else if self.color == DyeColor::Black {
            Some(BLACK_OUTLINE)
        } else {
            near.then(|| dark_text_color(self.color))
        }
    }
}

/// `AbstractSignRenderer.DARK_TEXT_COLORS`: `ARGB.scaleRGB(color, 0.4F)`.
fn dark_text_color(color: DyeColor) -> u32 {
    let [blue, green, red, alpha] = BRIGHT_TEXT_COLORS[usize::from(color.id())].to_le_bytes();
    let dark = |channel: u8| (f32::from(channel) * 0.4).floor().saturating_as::<u8>();
    u32::from_le_bytes([dark(blue), dark(green), dark(red), alpha])
}

/// `SignBlockEntity`. The sides are shared with what draws them, which
/// tells a changed side by its pointer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sign {
    front: Arc<SignText>,
    back: Arc<SignText>,
    pub waxed: bool,
}

impl Sign {
    /// `SignBlockEntity.loadAdditional`.
    #[must_use]
    pub fn from_nbt(tag: &NbtTag) -> Self {
        let NbtTag::Compound(tag) = tag else {
            return Self::default();
        };
        let side = |key| {
            let text = tag.get_compound(key).and_then(SignText::from_nbt);
            Arc::new(text.unwrap_or_default())
        };
        Self {
            front: side("front_text"),
            back: side("back_text"),
            waxed: tag.get_bool("is_waxed").unwrap_or(false),
        }
    }

    /// `SignBlockEntity.getText`.
    #[must_use]
    pub const fn text(&self, side: SignSide) -> &Arc<SignText> {
        match side {
            SignSide::Front => &self.front,
            SignSide::Back => &self.back,
        }
    }

    /// `SignBlockEntity.setText`.
    pub fn set_text(&mut self, side: SignSide, text: SignText) {
        match side {
            SignSide::Front => self.front = Arc::new(text),
            SignSide::Back => self.back = Arc::new(text),
        }
    }
}

/// Whether `state` is a sign of any kind.
#[must_use]
pub fn is_sign(state: u16) -> bool {
    block_name(state).ends_with("_sign")
}

/// The block a sign's text is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignBlock {
    /// `WoodType.name`.
    pub wood: &'static str,
    pub hanging: bool,
    pub wall: bool,
    /// `SignBlock.getYRotationDegrees`.
    angle: f32,
}

impl SignBlock {
    /// `None` for a block that isn't a sign.
    #[must_use]
    pub fn of(state: u16) -> Option<Self> {
        let name = block_name(state).strip_suffix("_sign")?;
        let (name, hanging) = strip(name, "_hanging");
        let (wood, wall) = strip(name, "_wall");
        let angle = if wall {
            match prop(state, "facing").as_deref() {
                Some("west") => 90.0,
                Some("north") => 180.0,
                Some("east") => 270.0,
                _ => 0.0,
            }
        } else {
            let segment = prop(state, "rotation").and_then(|r| r.parse::<u8>().ok());
            f32::from(segment.unwrap_or(0)) * 22.5
        };
        Some(Self {
            wood,
            hanging,
            wall,
            angle,
        })
    }

    /// `SignBlockEntity.getMaxTextLineWidth`.
    #[must_use]
    pub const fn max_line_width(self) -> f32 {
        if self.hanging { 60.0 } else { 90.0 }
    }

    /// `SignBlockEntity.getTextLineHeight`.
    #[must_use]
    pub const fn line_height(self) -> f32 {
        if self.hanging { 9.0 } else { 10.0 }
    }

    /// `textTransformation`: from the text's pixels, y down from its middle, to the block.
    #[must_use]
    pub fn text_transform(self, side: SignSide) -> Mat4 {
        let at = |x, y, z| Mat4::from_translation(Vec3::new(x, y, z));
        let turned = Mat4::from_rotation_y(-self.angle.to_radians());
        let board = if self.hanging {
            at(0.5, 0.9375, 0.5) * turned * at(0.0, -0.3125, 0.0)
        } else if self.wall {
            at(0.5, 0.5, 0.5) * turned * at(0.0, -0.3125, -0.4375)
        } else {
            at(0.5, 0.5, 0.5) * turned
        };
        let face = match side {
            SignSide::Front => board,
            SignSide::Back => board * Mat4::from_rotation_y(PI),
        };
        let (offset, scale) = if self.hanging {
            (at(0.0, -0.32, 0.073), 0.014_062_5)
        } else {
            (at(0.0, 0.333_333_34, 0.046_666_667), 0.010_416_667)
        };
        face * offset * Mat4::from_scale(Vec3::new(scale, -scale, scale))
    }
}

/// `name` without `suffix`, and whether it had it.
fn strip(name: &'static str, suffix: &str) -> (&'static str, bool) {
    name.strip_suffix(suffix)
        .map_or((name, false), |rest| (rest, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    /// Servers mix plain strings and whole components in one list.
    #[test]
    fn a_sign_is_read_from_its_tag() {
        let mut styled = NbtCompound::new();
        styled.put_string("text", "two".to_owned());
        styled.put_string("color", "red".to_owned());
        let mut front = NbtCompound::new();
        front.put(
            "messages",
            NbtTag::List(vec![
                NbtTag::from("one"),
                NbtTag::Compound(styled),
                NbtTag::from(""),
                NbtTag::from("{\"text\":\"raw\"}"),
            ]),
        );
        front.put_string("color", "blue".to_owned());
        front.put_bool("has_glowing_text", true);
        let mut short = NbtCompound::new();
        short.put("messages", NbtTag::List(vec![NbtTag::from("alone")]));
        let mut tag = NbtCompound::new();
        tag.put("front_text", NbtTag::Compound(front));
        tag.put("back_text", NbtTag::Compound(short));
        tag.put_bool("is_waxed", true);

        let sign = Sign::from_nbt(&NbtTag::Compound(tag));
        let front = sign.text(SignSide::Front);
        let lines = front.messages.each_ref().map(Component::plain_text);
        assert_eq!(lines, ["one", "two", "", "{\"text\":\"raw\"}"]);
        assert!(front.messages[1].style.color.is_some());
        assert_eq!((front.color, front.glowing), (DyeColor::Blue, true));
        assert!(!front.is_empty());
        assert!(sign.text(SignSide::Back).is_empty(), "four lines or none");
        assert!(sign.waxed);
    }

    #[test]
    fn signs_are_told_by_their_blocks() {
        let of = |block: &Block| SignBlock::of(block.default_state.id.as_u16());
        assert_eq!(of(&Block::STONE), None);
        for (block, wood, hanging, wall) in [
            (&Block::DARK_OAK_SIGN, "dark_oak", false, false),
            (&Block::OAK_WALL_SIGN, "oak", false, true),
            (&Block::OAK_HANGING_SIGN, "oak", true, false),
            (&Block::OAK_WALL_HANGING_SIGN, "oak", true, true),
        ] {
            let sign = of(block).unwrap();
            assert_eq!((sign.wood, sign.hanging, sign.wall), (wood, hanging, wall));
        }
    }

    /// A wall sign facing south hangs on the block north of it: its text
    /// is at the north end and faces south.
    #[test]
    fn the_text_lies_on_the_board() {
        let sign = SignBlock {
            wood: "oak",
            hanging: false,
            wall: true,
            angle: 0.0,
        };
        let front = sign.text_transform(SignSide::Front);
        let middle = front.transform_point3(Vec3::ZERO);
        assert!(middle.abs_diff_eq(Vec3::new(0.5, 0.520_833_4, 0.109_166_7), 1e-5));
        assert!(front.transform_vector3(Vec3::Z).z > 0.0);
        assert!(front.transform_vector3(Vec3::Y).y < 0.0);
        let west = SignBlock {
            angle: 90.0,
            ..sign
        };
        let normal = west
            .text_transform(SignSide::Front)
            .transform_vector3(Vec3::Z);
        assert!(normal.x < 0.0, "faces west: {normal}");
    }

    #[test]
    fn unlit_text_is_darkened_and_glowing_text_outlined() {
        let mut text = SignText {
            color: DyeColor::Orange,
            ..SignText::default()
        };
        assert_eq!(text.text_color(), 0xFF66_290C);
        assert_eq!(text.outline_color(true), None);
        text.glowing = true;
        assert_eq!(text.text_color(), 0xFFFF_681F);
        assert_eq!(text.outline_color(true), Some(0xFF66_290C));
        assert_eq!(text.outline_color(false), None);
        text.color = DyeColor::Black;
        assert_eq!(text.outline_color(false), Some(BLACK_OUTLINE));
    }
}
