//! Which layers a mob shows; each family's `push_layers` sits beside its model.

use super::{
    ClientEntity, EntityKind, ModelId, allay, armadillo, armor_stand, axolotl, bat, bee, blaze,
    breeze, camel, chicken, copper_golem, cow, creaking, creeper, dolphin, dragon, enderman,
    equipment_layers, feline, fish, fox, frog, ghast, goat, golem, guardian, hoglin, horse,
    illager, leash_knot, llama, nautilus, panda, parrot, phantom, pig, piglin, polar_bear,
    projectile, rabbit, ravager, segmented, sheep, shulker, skeleton, slime, sniffer, snow_golem,
    spider, squid, strider, sulfur_cube, turtle, vehicle, vex, villager, warden, wither, wolf,
    zombie,
};
use melon_core::bits::Bits;
use miraculix::cast::Cast;

/// `DyeColor.getTextureDiffuseColor` as factors (collars).
pub(super) fn dye_tint(color: pumpkin_data::dye_color::DyeColor) -> [f32; 3] {
    let rgb = color.texture_diffuse_color();
    [16, 8, 0].map(|shift| ((rgb >> shift) & 0xFF).nearest_as::<f32>() / 255.0)
}

/// A layer's texture id: a literal, or a path built from an item and
/// pooled ([`melon_core::util::intern`]), so a frame's layers allocate nothing.
#[derive(Clone, Debug)]
pub enum TexturePath {
    Static(&'static str),
    Pooled(std::sync::Arc<str>),
}

impl std::ops::Deref for TexturePath {
    type Target = str;

    fn deref(&self) -> &str {
        match self {
            Self::Static(path) => path,
            Self::Pooled(path) => path,
        }
    }
}

impl AsRef<str> for TexturePath {
    fn as_ref(&self) -> &str {
        self
    }
}

impl PartialEq for TexturePath {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl PartialEq<&str> for TexturePath {
    fn eq(&self, other: &&str) -> bool {
        &**self == *other
    }
}

melon_core::bits! {
    /// [`LayerSpec`]'s on/off fields.
    pub enum LayerFlag {
        FullBright,
        /// Blended over what is behind it (a slime's jelly).
        Translucent,
        /// `RenderTypes.waterMask`: into the water mask, which hides the
        /// translucent terrain behind it (vanilla 26.4 `CHECK_WATER_MASK`).
        WaterMask,
        /// Humanoid armor: posed by copying the wearer, not `setupAnim`.
        CopyHumanoid,
        /// `ItemStack.hasFoil`: the armor or equipment glint overlay.
        Foil,
        /// Added onto what is behind it (`RenderTypes.energySwirl`).
        Additive,
        /// `SheepWoolLayer` and `SlimeOuterLayer`: of an invisible body, still outlined
        /// while it glows.
        OutlinedWhenInvisible,
        /// Drawn whether or not the body is invisible: the eyes, energy swirls and
        /// equipment, whose layers never check `isInvisible`.
        ShownWhenInvisible,
    }
}

/// One model drawn for an entity, with its texture and how it is blended.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerSpec {
    pub model: ModelId,
    pub texture: TexturePath,
    pub tint: [f32; 3],
    /// The [`LayerFlag`]s that are on.
    pub flags: Bits<LayerFlag>,
    /// Its own overlay instead of the body's (a sulfur cube's lit core).
    pub overlay: Option<f32>,
    /// The colour's alpha it is drawn with (a shulker bullet's glow).
    pub alpha: f32,
    /// `OffsetTextureTransform`: the texture slid this far.
    pub scroll: Option<[f32; 2]>,
}

impl LayerSpec {
    /// The adult's or, for a baby, the young one's model and texture.
    pub(super) const fn aged(
        baby: bool,
        adult: (ModelId, &'static str),
        young: (ModelId, &'static str),
    ) -> Self {
        let (model, texture) = if baby { young } else { adult };
        Self::plain(model, texture)
    }

    /// An equipment texture whose path is built from the item.
    pub(super) fn pooled(model: ModelId, texture: std::sync::Arc<str>, tint: [f32; 3]) -> Self {
        Self {
            model,
            texture: TexturePath::Pooled(texture),
            tint,
            flags: Bits::NONE,

            overlay: None,
            alpha: 1.0,
            scroll: None,
        }
    }

    pub(super) fn humanoid_armor(
        model: ModelId,
        texture: std::sync::Arc<str>,
        tint: [f32; 3],
    ) -> Self {
        Self {
            flags: Bits::of(&[LayerFlag::CopyHumanoid]),
            ..Self::pooled(model, texture, tint)
        }
    }

    pub(super) fn with_foil(self, foil: bool) -> Self {
        Self {
            flags: self.flags.with(LayerFlag::Foil, foil),
            ..self
        }
    }

    /// Of an invisible glowing body, still outlined ([`LayerFlag::OutlinedWhenInvisible`]).
    pub(super) fn outlined_when_invisible(self) -> Self {
        Self {
            flags: self.flags.with(LayerFlag::OutlinedWhenInvisible, true),
            ..self
        }
    }

    /// Drawn on an invisible body too ([`LayerFlag::ShownWhenInvisible`]).
    pub(super) fn shown_when_invisible(self) -> Self {
        Self {
            flags: self.flags.with(LayerFlag::ShownWhenInvisible, true),
            ..self
        }
    }

    /// Drawn at full brightness (`RenderTypes.eyes`).
    pub(super) fn glowing(self) -> Self {
        Self {
            flags: self.flags.with(LayerFlag::FullBright, true),
            ..self
        }
    }

    /// Blended over what is behind it.
    pub(super) fn translucent(self) -> Self {
        Self {
            flags: self.flags.with(LayerFlag::Translucent, true),
            ..self
        }
    }

    /// Into the water mask, not the scene (`RenderTypes.waterMask`).
    pub(super) fn water_mask(self) -> Self {
        Self {
            flags: self.flags.with(LayerFlag::WaterMask, true),
            ..self
        }
    }

    /// Multiplied by `tint` (a collar's dye).
    pub(super) fn with_tint(self, tint: [f32; 3]) -> Self {
        Self { tint, ..self }
    }

    pub(super) const fn plain(model: ModelId, texture: &'static str) -> Self {
        Self {
            model,
            texture: TexturePath::Static(texture),
            tint: [1.0; 3],
            flags: Bits::NONE,

            overlay: None,
            alpha: 1.0,
            scroll: None,
        }
    }

    /// Drawn with `overlay` rather than the body's.
    pub(super) fn with_overlay(self, overlay: f32) -> Self {
        Self {
            overlay: Some(overlay),
            ..self
        }
    }

    /// `RenderTypes.energySwirl`, coloured `0xFF808080`. Keeps the faces' baked
    /// shade, which vanilla's `NO_CARDINAL_LIGHTING` leaves off.
    pub(super) fn energy_swirl(self, u: f32, v: f32) -> Self {
        Self {
            scroll: Some([u % 1.0, v % 1.0]),
            flags: self
                .flags
                .with(LayerFlag::Additive, true)
                .with(LayerFlag::FullBright, true)
                .with(LayerFlag::ShownWhenInvisible, true),
            tint: [128.0 / 255.0; 3],
            overlay: Some(0.0),
            ..self
        }
    }

    /// `RenderTypes.breezeWind`; the faces' shade stays, as for [`Self::energy_swirl`].
    pub(super) fn scrolled(self, u: f32, v: f32) -> Self {
        Self {
            scroll: Some([u % 1.0, v % 1.0]),
            flags: self.flags.with(LayerFlag::Translucent, true),
            overlay: Some(0.0),
            ..self
        }
    }

    /// Blended at `alpha`.
    pub(super) fn faded(self, alpha: f32) -> Self {
        Self {
            alpha,
            flags: self.flags.with(LayerFlag::Translucent, true),
            ..self
        }
    }
}

/// The `variant`'s entry of a cold, temperate, warm `table`.
pub(super) fn by_variant<T: Copy>(variant: i32, table: [T; 3]) -> T {
    table[usize::try_from(variant)
        .ok()
        .filter(|&i| i < 3)
        .unwrap_or(1)]
}

/// A variant mob's body, or the shared `young` model for a baby.
pub(super) fn variant_body(
    baby: bool,
    variant: i32,
    young: ModelId,
    table: [(ModelId, &'static str, &'static str); 3],
) -> LayerSpec {
    let (model, adult, baby_texture) = by_variant(variant, table);
    LayerSpec::aged(baby, (model, adult), (young, baby_texture))
}

/// The layers of `entity`, the main body first, then what it wears.
pub fn layers(
    entity: &ClientEntity,
    partial: f32,
    hat: &dyn Fn(&str) -> villager::Hat,
    out: &mut Vec<LayerSpec>,
) {
    use EntityKind as K;
    let age_in_ticks = entity.age_in_ticks(partial);
    match entity.kind {
        K::Pig => pig::push_layers(entity, out),
        K::Horse | K::Donkey | K::Mule | K::SkeletonHorse | K::ZombieHorse => {
            horse::push_layers(entity, out);
        }
        K::Wolf => wolf::push_layers(entity, out),
        K::Cat | K::Ocelot => feline::push_layers(entity, out),
        K::Mooshroom | K::Cow => cow::push_layers(entity, out),
        K::Chicken => chicken::push_layers(entity, out),
        K::Sheep => sheep::push_layers(entity, age_in_ticks, out),
        K::Rabbit => rabbit::push_layers(entity, out),
        K::Bat => bat::push_layers(out),
        K::Creeper => creeper::push_layers(entity, age_in_ticks, out),
        K::Enderman => enderman::push_layers(out),
        K::Blaze => blaze::push_layers(out),
        K::SnowGolem => snow_golem::push_layers(out),
        K::Ghast | K::HappyGhast => ghast::push_layers(entity, out),
        K::Squid | K::GlowSquid => squid::push_layers(entity, out),
        K::Cod | K::Salmon | K::Pufferfish | K::TropicalFish | K::Tadpole => {
            fish::push_layers(entity, out);
        }
        K::Turtle => turtle::push_layers(entity, out),
        K::Guardian | K::ElderGuardian => guardian::push_layers(entity, out),
        K::Nautilus | K::ZombieNautilus => nautilus::push_layers(entity, out),
        K::Axolotl => axolotl::push_layers(entity, out),
        K::Fox => fox::push_layers(entity, out),
        K::Frog => frog::push_layers(entity, out),
        K::Camel | K::CamelHusk => camel::push_layers(entity, out),
        K::Armadillo => armadillo::push_layers(entity, out),
        K::PolarBear => polar_bear::push_layers(entity, out),
        K::Bogged | K::Skeleton | K::WitherSkeleton | K::Stray | K::Parched => {
            skeleton::push_layers(entity, out);
        }
        K::Illusioner | K::Pillager | K::Vindicator | K::Evoker => {
            illager::push_layers(entity, out);
        }
        _ => more_layers(entity, partial, hat, out),
    }
    equipment_layers(entity, out);
}

/// Whether anything of the invisible `entity` still shows: what it wears or holds, or a
/// layer that never checks `isInvisible`.
#[must_use]
pub fn shows_when_invisible(entity: &ClientEntity) -> bool {
    // `IllusionerRenderer.isBodyVisible`: its images.
    if entity.kind == EntityKind::Illusioner || !entity.equipment.is_empty() {
        return true;
    }
    let mut out = Vec::new();
    layers(entity, 0.0, &|_| villager::Hat::None, &mut out);
    out.iter()
        .any(|layer| layer.flags.on(LayerFlag::ShownWhenInvisible))
}

/// [`layers`]' main body from the bee on.
fn more_layers(
    entity: &ClientEntity,
    partial: f32,
    hat: &dyn Fn(&str) -> villager::Hat,
    out: &mut Vec<LayerSpec>,
) {
    use EntityKind as K;
    let age_in_ticks = entity.age_in_ticks(partial);
    match entity.kind {
        K::Bee => bee::push_layers(entity, out),
        K::Goat => goat::push_layers(entity, out),
        K::Llama | K::TraderLlama => llama::push_layers(entity, out),
        K::Panda => panda::push_layers(entity, out),
        K::Parrot => parrot::push_layers(entity, out),
        K::Hoglin | K::Zoglin => hoglin::push_layers(entity, out),
        K::Phantom => phantom::push_layers(out),
        K::Vex => vex::push_layers(entity, out),
        K::Allay => allay::push_layers(out),
        K::Strider => strider::push_layers(entity, out),
        K::Ravager => ravager::push_layers(out),
        K::Wither => wither::push_layers(entity, age_in_ticks, out),
        K::EnderDragon => dragon::push_layers(out),
        K::Shulker => shulker::push_layers(entity, out),
        K::Sniffer => sniffer::push_layers(entity, out),
        K::Warden => warden::push_layers(entity, partial, out),
        K::Breeze => breeze::push_layers(age_in_ticks, out),
        K::Creaking => creaking::push_layers(entity, out),
        K::CopperGolem => copper_golem::push_layers(entity, out),
        K::Dolphin => dolphin::push_layers(entity, out),
        K::Endermite | K::Silverfish => segmented::push_layers(entity, out),
        K::IronGolem => golem::push_layers(entity, out),
        K::Zombie | K::Drowned | K::Husk | K::Giant => zombie::push_layers(entity, out),
        K::Piglin | K::PiglinBrute | K::ZombifiedPiglin => piglin::push_layers(entity, out),
        K::Villager | K::ZombieVillager | K::WanderingTrader | K::Witch => {
            villager::push_layers(entity, hat, out);
        }
        K::Spider | K::CaveSpider => spider::push_layers(entity, out),
        K::Slime | K::MagmaCube => slime::push_layers(entity, out),
        K::LeashKnot => leash_knot::push_layers(out),
        K::ArmorStand => armor_stand::push_layers(entity, out),
        K::Boat | K::Minecart => vehicle::push_layers(entity, out),
        K::SulfurCube => sulfur_cube::push_layers(entity, out),
        K::Cushion
        | K::WitherSkull
        | K::ShulkerBullet
        | K::LlamaSpit
        | K::WindCharge
        | K::EvokerFangs
        | K::EndCrystal
        | K::Trident
        | K::Arrow
        | K::SpectralArrow => projectile::push_layers(entity, out),
        K::DragonFireball
        | K::ExperienceOrb
        | K::ThrownItem
        | K::FireworkRocket
        | K::OminousItemSpawner
        | K::Painting
        | K::LightningBolt
        | K::Player
        | K::Mannequin
        | K::FallingBlock
        | K::PrimedTnt
        | K::Item
        | K::ItemDisplay
        | K::BlockDisplay
        | K::TextDisplay
        | K::ItemFrame
        | K::GlowItemFrame
        | K::Interaction
        | K::FishingBobber
        | K::Other => {}
        _ => unreachable!("layers took it"),
    }
}
