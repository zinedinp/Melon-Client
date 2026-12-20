//! What rules can read about the target: its name, mod, block state, fluid,
//! health and how it is mined, and about the player looking.

use super::condition::Condition;
use crate::entity::appearance::AppearanceFlag;
use crate::entity::kind::EntityKind;
use crate::entity::tracker::ClientEntity;
use crate::fluid::{FluidKind, FluidState};
use melon_protocol::component::Component;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, get_tag_ids};
use pumpkin_data::{Block, BlockStateId};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// The tools that mine blocks, by the block tags that make them fit, best
/// first.
const TOOLS: [(&str, &[&str]); 6] = [
    ("pickaxe", &["minecraft:mineable/pickaxe"]),
    ("axe", &["minecraft:mineable/axe"]),
    ("shovel", &["minecraft:mineable/shovel"]),
    ("hoe", &["minecraft:mineable/hoe"]),
    (
        "sword",
        &[
            "minecraft:sword_efficient",
            "minecraft:sword_instantly_mines",
        ],
    ),
    (
        "shears",
        &[
            "minecraft:shears_extreme_breaking_speed",
            "minecraft:shears_major_breaking_speed",
            "minecraft:shears_minor_breaking_speed",
        ],
    ),
];
/// The tool tiers a block may need, best first, with the item prefix.
const TIERS: [(&str, &str); 3] = [
    ("minecraft:needs_diamond_tool", "diamond"),
    ("minecraft:needs_iron_tool", "iron"),
    ("minecraft:needs_stone_tool", "stone"),
];

/// The player looking: for `player.sneaking` and `look.details`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewer {
    pub sneaking: bool,
    /// The details key is held, or the player sneaks and the panel says
    /// that counts.
    pub details: bool,
}

/// A source's value.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceValue {
    Json(Value),
    /// A text that already is a component (an entity's custom name).
    Component(Component),
}

impl SourceValue {
    /// True, a number other than 0, or a text that is not empty.
    #[must_use]
    pub fn truthy(&self) -> bool {
        match self {
            Self::Json(Value::Bool(b)) => *b,
            Self::Json(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
            Self::Json(Value::String(s)) => !s.is_empty(),
            Self::Json(_) => false,
            Self::Component(_) => true,
        }
    }

    /// The value as a number, when it is one.
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Json(value) => value.as_f64().or_else(|| value.as_str()?.parse().ok()),
            Self::Component(_) => None,
        }
    }
}

/// Mod names by namespace, for `target.mod`.
#[derive(Clone, Debug, Default)]
pub struct ModNames(BTreeMap<String, String>);

impl ModNames {
    pub fn insert(&mut self, namespace: &str, name: &str) {
        self.0.insert(namespace.to_owned(), name.to_owned());
    }

    /// The name of the mod behind `namespace`; `Minecraft` for vanilla.
    #[must_use]
    pub fn name(&self, namespace: &str) -> String {
        match self.0.get(namespace) {
            Some(name) => name.clone(),
            None if namespace == "minecraft" => "Minecraft".to_owned(),
            None => namespace.to_owned(),
        }
    }
}

/// The sources of one target, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources(BTreeMap<String, SourceValue>);

impl Sources {
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&SourceValue> {
        self.0.get(key)
    }

    /// Whether `condition` ([`Condition`]) holds; an unreadable one does not.
    #[must_use]
    pub fn check(&self, condition: &str) -> bool {
        Condition::parse(condition).is_ok_and(|condition| self.holds(&condition))
    }

    /// Whether `condition` holds for these sources.
    #[must_use]
    pub fn holds(&self, condition: &Condition) -> bool {
        condition.eval(&|key| self.get(key).map(Cow::Borrowed), false)
    }

    /// `player.sneaking` and `look.details`.
    pub fn set_viewer(&mut self, viewer: Viewer) {
        self.set("player.sneaking", viewer.sneaking);
        self.set("look.details", viewer.details);
    }

    /// `break.progress`, 0 to 1, while the player breaks the target.
    pub fn set_break_progress(&mut self, progress: Option<f32>) {
        if let Some(progress) = progress {
            self.set("break.progress", f64::from(progress.clamp(0.0, 1.0)));
        }
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0
            .insert(key.to_owned(), SourceValue::Json(value.into()));
    }

    pub fn set_component(&mut self, key: &str, value: Component) {
        self.0.insert(key.to_owned(), SourceValue::Component(value));
    }

    /// A block state, mined with `held`.
    #[must_use]
    pub fn for_block(state: u16, held: &ItemStack, mods: &ModNames) -> Self {
        let mut sources = Self::default();
        let Some(state_id) = BlockStateId::new(state) else {
            return sources;
        };
        let block = Block::from_state_id(state_id);
        let id = full_id(block.name);
        let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", block.name));
        sources.set(
            "target.name",
            json!({ "translate": format!("block.{namespace}.{path}") }),
        );
        sources.set("target.mod", mods.name(namespace));
        if let Some(item) = pick_item(block, state_id) {
            sources.set("target.item", full_id(item.registry_key));
        }
        sources.set("target.id", id.clone());
        sources.block_properties(block, state_id);
        sources.harvest(block, state_id, held);
        sources
    }

    /// The fluid in block state `state`; `None` when it holds none.
    #[must_use]
    pub fn for_fluid(state: u16, mods: &ModNames) -> Option<Self> {
        let fluid = crate::fluid::fluid_of(state)?;
        let mut sources = Self::default();
        let name = fluid_name(fluid.kind);
        let id = format!("minecraft:{name}");
        sources.set(
            "target.name",
            json!({ "translate": format!("block.minecraft.{name}") }),
        );
        sources.set("target.mod", mods.name("minecraft"));
        sources.set("target.item", format!("minecraft:{name}_bucket"));
        sources.set("target.id", id.clone());
        sources.set("target.fluid", id);
        sources.set("fluid.level", fluid.amount);
        sources.set("fluid.source", is_source(fluid));
        sources.set("fluid.falling", fluid.falling);
        Some(sources)
    }

    /// `block.<name>`, for numbers `block.<name>.max` over the block's
    /// states, and `block.state` with them all.
    fn block_properties(&mut self, block: &'static Block, state_id: BlockStateId) {
        let Some(props) = block.properties(state_id) else {
            return;
        };
        let props = props.to_props();
        if !props.is_empty() {
            let text: Vec<String> = props
                .iter()
                .map(|prop| format!("{}={}", prop.key_str(), prop.value_str()))
                .collect();
            self.set("block.state", text.join(", "));
        }
        for prop in props {
            let (key, value) = (prop.key_str(), prop.value_str());
            match value.parse::<i64>() {
                Ok(number) => {
                    self.set(&format!("block.{key}"), number);
                    if let Some(max) = property_max(block, key) {
                        self.set(&format!("block.{key}.max"), max);
                    }
                }
                Err(_) => match value {
                    "true" | "false" => self.set(&format!("block.{key}"), value == "true"),
                    _ => self.set(&format!("block.{key}"), value),
                },
            }
        }
    }

    /// `harvest.*`: the tool for the block and whether `held` gets the drops.
    fn harvest(&mut self, block: &'static Block, state_id: BlockStateId, held: &ItemStack) {
        let state = state_id.to_state();
        let needed = state.tool_required();
        self.set("harvest.needed", needed);
        self.set("harvest.ok", !needed || held.is_correct_for_drops(block));
        self.set("harvest.unbreakable", block.hardness < 0.0);
        let tagged = |tag: &str| {
            get_tag_ids(RegistryKey::Block, tag).is_some_and(|ids| ids.contains(&block.id.as_u16()))
        };
        // `Tool` rules name the cobweb itself: swords and shears get it.
        let tool = if block.id == Block::COBWEB.id {
            Some("sword")
        } else {
            TOOLS
                .iter()
                .find(|(_, tags)| tags.iter().any(|tag| tagged(tag)))
                .map(|&(tool, _)| tool)
        };
        let Some(tool) = tool else {
            return;
        };
        let tier = TIERS
            .iter()
            .find(|(tag, _)| tagged(tag))
            .map_or("wooden", |&(_, tier)| tier);
        let item = if tool == "shears" {
            "minecraft:shears".to_owned()
        } else {
            format!("minecraft:{tier}_{tool}")
        };
        self.set("harvest.tool.kind", tool);
        self.set("harvest.tool.item", item.clone());
        if needed || tier != "wooden" {
            self.set("harvest.tool", item);
        }
    }

    /// A tracked entity; `name` replaces the type's name (players), `owner`
    /// is its owner's name from the player list.
    #[must_use]
    pub fn for_entity(
        entity: &ClientEntity,
        name: Option<Component>,
        owner: Option<&str>,
        mods: &ModNames,
    ) -> Self {
        let mut sources = Self::default();
        let id = full_id(entity.ty.resource_name);
        let (namespace, path) = id
            .split_once(':')
            .unwrap_or(("minecraft", entity.ty.resource_name));
        let dropped: Option<&ItemStack> =
            (entity.kind == EntityKind::Item && !entity.item.is_empty()).then_some(&entity.item);
        match name.or_else(|| entity.custom_name.as_deref().cloned()) {
            Some(name) => sources.set_component("target.name", name),
            None => match dropped {
                // `ItemEntity.getName`: the item's.
                Some(stack) => sources.set(
                    "target.name",
                    json!({ "translate": item_name_key(stack.item) }),
                ),
                None => sources.set(
                    "target.name",
                    json!({ "translate": format!("entity.{namespace}.{path}") }),
                ),
            },
        }
        sources.set("target.mod", mods.name(namespace));
        let egg = format!("{id}_spawn_egg");
        if let Some(stack) = dropped {
            let item = full_id(stack.item.registry_key);
            sources.set("target.item", item.clone());
            sources.set("entity.item", item);
            sources.set("entity.item.count", stack.item_count);
        } else if Item::from_registry_key(&egg).is_some() {
            sources.set("target.item", egg);
        }
        sources.set("target.id", id.clone());
        sources.set("entity.type", id);
        if entity.kind != EntityKind::ArmorStand
            && let Some(max) = default_max_health(entity)
        {
            sources.set("entity.health", f64::from(entity.appearance.health));
            sources.set("entity.max_health", max);
        }
        sources.entity_details(entity);
        if let Some(uuid) = entity.tame_owner() {
            sources.set("entity.owner.uuid", uuid.hyphenated().to_string());
            if let Some(owner) = owner {
                sources.set("entity.owner", owner);
            }
        }
        sources
    }

    /// What the entity data says about villagers, pets, fuses and paintings.
    fn entity_details(&mut self, entity: &ClientEntity) {
        let look = &entity.appearance;
        if matches!(
            entity.kind,
            EntityKind::Villager | EntityKind::ZombieVillager
        ) {
            let (kind, job, level) = look.villager;
            if let Some(job) = pumpkin_data::villager::VillagerProfession::from_i32(job) {
                self.set(
                    "entity.villager.profession",
                    format!("minecraft:{}", job.to_name()),
                );
                self.set(
                    "entity.villager.profession.name",
                    json!({ "translate": job.translation_key() }),
                );
            }
            if let Some(kind) = pumpkin_data::villager::VillagerType::from_i32(kind) {
                self.set(
                    "entity.villager.type",
                    format!("minecraft:{}", kind.to_name()),
                );
            }
            self.set("entity.villager.level", level);
            self.set(
                "entity.villager.level.name",
                json!({ "translate": format!("merchant.level.{level}") }),
            );
        }
        let tamed = match entity.kind {
            EntityKind::Wolf
            | EntityKind::Cat
            | EntityKind::Parrot
            | EntityKind::Nautilus
            | EntityKind::ZombieNautilus => Some(look.tame()),
            kind if kind.is_equine() => Some(look.horse_flags & HORSE_TAME != 0),
            _ => None,
        };
        if let Some(tamed) = tamed {
            self.set("entity.tamed", tamed);
        }
        let fuse = match entity.kind {
            EntityKind::PrimedTnt => Some(look.fuse),
            EntityKind::Minecart | EntityKind::SulfurCube if entity.fuse_ticks >= 0 => {
                Some(entity.fuse_ticks)
            }
            _ => None,
        };
        if let Some(fuse) = fuse {
            self.set("entity.fuse", fuse.max(0));
        }
        if entity.kind == EntityKind::Painting
            && let Some(variant) = crate::entity::painting::variant(look.thing.variant)
        {
            self.set(
                "entity.painting",
                format!("minecraft:{}", variant.to_name()),
            );
            self.set(
                "entity.painting.title",
                json!({ "translate": variant.title() }),
            );
            if let Some(author) = variant.author() {
                self.set("entity.painting.author", json!({ "translate": author }));
            }
        }
        if let Some(into) = converting_into(entity) {
            self.set("entity.converting", format!("minecraft:{into}"));
            self.set(
                "entity.converting.name",
                json!({ "translate": format!("entity.minecraft.{into}") }),
            );
        }
    }
}

/// What a shaking mob turns into: `Zombie.convertsToWhenDrowning` and
/// `convertsToWhenFreezing` (26.4, overridden by `Husk`, `Drowned` and
/// `Frostbite`), `ZombieVillager`'s cure, `Skeleton`'s stray and
/// `AbstractPiglin`'s zombification.
fn converting_into(entity: &ClientEntity) -> Option<&'static str> {
    let flags = entity.appearance.flags;
    let drowning = flags.on(AppearanceFlag::Converting);
    let freezing = flags.on(AppearanceFlag::FreezeConverting);
    match entity.ty.resource_name {
        "zombie_villager" if drowning => Some("villager"),
        "zombie" if freezing => Some("frostbite"),
        "zombie" if drowning => Some("drowned"),
        "husk" | "drowned" if freezing => Some("zombie"),
        "husk" | "frostbite" if drowning => Some("zombie"),
        "skeleton" if drowning => Some("stray"),
        "piglin" | "piglin_brute" if flags.on(AppearanceFlag::Zombifying) => {
            Some("zombified_piglin")
        }
        _ => None,
    }
}

/// `AbstractHorse.FLAG_TAME`.
const HORSE_TAME: u8 = 2;

/// `water` or `lava`.
const fn fluid_name(kind: FluidKind) -> &'static str {
    match kind {
        FluidKind::Water => "water",
        FluidKind::Lava => "lava",
    }
}

/// A source block's fluid: full and not falling.
const fn is_source(fluid: FluidState) -> bool {
    fluid.amount == 8 && !fluid.falling
}

/// The fluid's number in the fluid registry, for tags. 26.4 dropped
/// `flowing_water` and `flowing_lava`: a fluid is one entry, source or not.
#[must_use]
pub fn fluid_number(state: u16) -> Option<u16> {
    Some(match crate::fluid::fluid_of(state)?.kind {
        FluidKind::Water => pumpkin_data::fluid::Fluid::WATER.id,
        FluidKind::Lava => pumpkin_data::fluid::Fluid::LAVA.id,
    })
}

/// `Block.getCloneItemStack`: the item pick-block gives, for blocks
/// without their own item too (crops, stems, plants in pots).
fn pick_item(block: &'static Block, state: BlockStateId) -> Option<&'static Item> {
    if block.item_id != 0 {
        return Item::from_id(block.item_id).filter(|item| item.id != 0);
    }
    let via = |name: &str| -> Option<&'static Item> {
        let block = Block::from_registry_key(name)?;
        Item::from_id(block.item_id)
            .filter(|item| item.id != 0)
            .or_else(|| Item::from_registry_key(name))
    };
    let name = block.name.strip_prefix("minecraft:").unwrap_or(block.name);
    if name == "piston_head" {
        let sticky = block.properties(state).is_some_and(|props| {
            props
                .to_props()
                .iter()
                .any(|prop| prop.key_str() == "type" && prop.value_str() == "sticky")
        });
        return via(if sticky { "sticky_piston" } else { "piston" });
    }
    if name.ends_with("candle_cake") {
        return via("cake");
    }
    if let Some(plant) = name.strip_prefix("potted_") {
        return via(plant).or_else(|| via(plant.strip_suffix("_bush")?));
    }
    let other = match name {
        "tall_seagrass" => Some("seagrass"),
        "bamboo_sapling" => Some("bamboo"),
        _ => name
            .strip_prefix("attached_")
            .or_else(|| name.strip_suffix("_plant")),
    };
    other
        .and_then(via)
        .or_else(|| Item::from_registry_key(block.name).filter(|item| item.id != 0))
}

/// `Item.getDescriptionId`: `block.*` for an item that places its own
/// block, `item.*` otherwise.
fn item_name_key(item: &Item) -> String {
    let id = full_id(item.registry_key);
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", &id));
    let places_itself = Block::from_item_id(item.id).is_some_and(|block| {
        block.id != Block::AIR.id
            && block.name.strip_prefix("minecraft:").unwrap_or(block.name) == path
    });
    let kind = if places_itself { "block" } else { "item" };
    format!("{kind}.{namespace}.{}", path.replace('/', "."))
}

/// `minecraft:` in front of a vanilla name; mod blocks carry their namespace.
fn full_id(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

/// The highest number `key` takes over the states of `block`.
fn property_max(block: &'static Block, key: &str) -> Option<i64> {
    block
        .states
        .iter()
        .map(|state| state.id)
        .filter_map(|id| block.properties(id))
        .filter_map(|props| {
            props
                .to_props()
                .into_iter()
                .find(|prop| prop.key_str() == key)
                .and_then(|prop| prop.value_str().parse::<i64>().ok())
        })
        .max()
}

/// The type's `max_health` attribute; none for entities without health.
fn default_max_health(entity: &ClientEntity) -> Option<f64> {
    entity
        .ty
        .attributes
        .iter()
        .find(|(attribute, _)| *attribute == pumpkin_data::attributes::Attributes::MAX_HEALTH)
        .map(|&(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheat_has_age_and_its_max() {
        let wheat = Block::WHEAT.default_state.id.as_u16();
        let sources = Sources::for_block(wheat, ItemStack::EMPTY, &ModNames::default());
        assert_eq!(
            sources.get("target.id"),
            Some(&SourceValue::Json(json!("minecraft:wheat")))
        );
        assert_eq!(sources.get("block.age"), Some(&SourceValue::Json(json!(0))));
        assert_eq!(
            sources.get("block.age.max"),
            Some(&SourceValue::Json(json!(7)))
        );
        assert_eq!(
            sources.get("target.mod"),
            Some(&SourceValue::Json(json!("Minecraft")))
        );
        assert!(sources.check("!block.age"));
        assert!(sources.check("harvest.ok"));
    }

    #[test]
    fn iron_ore_needs_a_stone_pickaxe() {
        let ore = Block::IRON_ORE.default_state.id.as_u16();
        let sources = Sources::for_block(ore, ItemStack::EMPTY, &ModNames::default());
        assert_eq!(
            sources.get("harvest.tool"),
            Some(&SourceValue::Json(json!("minecraft:stone_pickaxe")))
        );
        assert!(sources.check("harvest.needed"));
        assert!(sources.check("!harvest.ok"));
    }

    fn block(name: &str) -> Sources {
        let block = Block::from_registry_key(name).unwrap();
        Sources::for_block(
            block.default_state.id.as_u16(),
            ItemStack::EMPTY,
            &ModNames::default(),
        )
    }

    fn text(sources: &Sources, key: &str) -> Option<String> {
        match sources.get(key)? {
            SourceValue::Json(Value::String(text)) => Some(text.clone()),
            _ => None,
        }
    }

    #[test]
    fn block_state_lists_every_property() {
        let sources = block("wheat");
        assert_eq!(text(&sources, "block.state").as_deref(), Some("age=0"));
        assert!(sources.check("block.state == 'age=0'"));
        let stairs = block("oak_stairs");
        let state = text(&stairs, "block.state").unwrap();
        assert!(state.starts_with("facing=north, half=bottom"), "{state}");
        assert!(block("stone").get("block.state").is_none());
    }

    #[test]
    fn blocks_without_an_item_pick_vanillas() {
        for (name, item) in [
            ("stone", "minecraft:stone"),
            ("wheat", "minecraft:wheat_seeds"),
            ("carrots", "minecraft:carrot"),
            ("oak_wall_sign", "minecraft:oak_sign"),
            ("wall_torch", "minecraft:torch"),
            ("attached_melon_stem", "minecraft:melon_seeds"),
            ("kelp_plant", "minecraft:kelp"),
            ("cave_vines_plant", "minecraft:glow_berries"),
            ("twisting_vines_plant", "minecraft:twisting_vines"),
            ("tall_seagrass", "minecraft:seagrass"),
            ("bamboo_sapling", "minecraft:bamboo"),
            ("potted_dandelion", "minecraft:dandelion"),
            ("potted_azalea_bush", "minecraft:azalea"),
            ("white_candle_cake", "minecraft:cake"),
            ("piston_head", "minecraft:piston"),
        ] {
            assert_eq!(
                text(&block(name), "target.item").as_deref(),
                Some(item),
                "{name}"
            );
        }
        assert!(block("fire").get("target.item").is_none());
        let sticky = Block::PISTON_HEAD
            .states
            .iter()
            .map(|state| state.id)
            .find(|&id| {
                Block::PISTON_HEAD
                    .properties(id)
                    .is_some_and(|props| props.to_props().iter().any(|p| p.value_str() == "sticky"))
            })
            .unwrap();
        let sources = Sources::for_block(sticky.as_u16(), ItemStack::EMPTY, &ModNames::default());
        assert_eq!(
            text(&sources, "target.item").as_deref(),
            Some("minecraft:sticky_piston")
        );
    }

    #[test]
    fn harvest_knows_swords_shears_and_bedrock() {
        let wool = block("white_wool");
        assert_eq!(text(&wool, "harvest.tool.kind").as_deref(), Some("shears"));
        assert_eq!(
            text(&wool, "harvest.tool.item").as_deref(),
            Some("minecraft:shears")
        );
        assert!(wool.get("harvest.tool").is_none());
        let cobweb = block("cobweb");
        assert_eq!(
            text(&cobweb, "harvest.tool").as_deref(),
            Some("minecraft:wooden_sword")
        );
        assert!(cobweb.check("harvest.needed && !harvest.ok"));
        assert_eq!(
            text(&block("bamboo"), "harvest.tool.kind").as_deref(),
            Some("axe")
        );
        assert_eq!(
            text(&block("oak_leaves"), "harvest.tool.kind").as_deref(),
            Some("hoe")
        );
        assert_eq!(
            text(&block("dirt"), "harvest.tool.item").as_deref(),
            Some("minecraft:wooden_shovel")
        );
        assert!(block("bedrock").check("harvest.unbreakable"));
        assert!(block("stone").check("!harvest.unbreakable"));
        assert!(block("air").get("harvest.tool.kind").is_none());
    }

    #[test]
    fn fluids_have_level_and_source() {
        let mods = ModNames::default();
        assert!(Sources::for_fluid(Block::STONE.default_state.id.as_u16(), &mods).is_none());
        let source = Block::WATER.default_state.id.as_u16();
        let water = Sources::for_fluid(source, &mods).unwrap();
        assert_eq!(
            text(&water, "target.fluid").as_deref(),
            Some("minecraft:water")
        );
        assert_eq!(
            text(&water, "target.id").as_deref(),
            Some("minecraft:water")
        );
        assert_eq!(
            text(&water, "target.item").as_deref(),
            Some("minecraft:water_bucket")
        );
        assert!(water.check("fluid.level == 8 && fluid.source && !fluid.falling"));
        assert_eq!(
            fluid_number(source),
            Some(pumpkin_data::fluid::Fluid::WATER.id)
        );
        // `level=3`: flowing, five eighths.
        let flowing = Block::LAVA.states[3].id.as_u16();
        let lava = Sources::for_fluid(flowing, &mods).unwrap();
        assert!(
            lava.check("target.fluid == 'minecraft:lava' && fluid.level == 5 && !fluid.source")
        );
        assert_eq!(
            fluid_number(flowing),
            Some(pumpkin_data::fluid::Fluid::LAVA.id)
        );
        let waterlogged = Block::OAK_STAIRS
            .states
            .iter()
            .map(|state| state.id)
            .find(|id| id.is_waterlogged())
            .unwrap();
        assert!(
            Sources::for_fluid(waterlogged.as_u16(), &mods)
                .unwrap()
                .check("fluid.source")
        );
    }

    #[test]
    fn viewer_and_break_progress() {
        let mut sources = Sources::default();
        sources.set_break_progress(None);
        assert!(sources.get("break.progress").is_none());
        sources.set_break_progress(Some(1.5));
        assert!(sources.check("break.progress == 1"));
        sources.set_viewer(Viewer {
            sneaking: true,
            details: false,
        });
        assert!(sources.check("player.sneaking && !look.details"));
    }

    fn entity(ty: &pumpkin_data::entity::EntityType) -> ClientEntity {
        ClientEntity::spawn(&crate::entity::wire::AddEntity {
            id: 1,
            uuid: uuid::Uuid::nil(),
            kind: i32::from(ty.id),
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        })
        .unwrap()
    }

    fn of(entity: &ClientEntity) -> Sources {
        Sources::for_entity(entity, None, None, &ModNames::default())
    }

    #[test]
    fn villagers_pets_fuses_items_and_paintings() {
        use pumpkin_data::entity::EntityType;
        let mut villager = entity(&EntityType::VILLAGER);
        villager.appearance.villager = (2, 5, 3);
        let sources = of(&villager);
        assert_eq!(
            text(&sources, "entity.villager.profession").as_deref(),
            Some("minecraft:farmer")
        );
        assert!(sources.check("entity.villager.level == 3 && entity.type == 'minecraft:villager'"));
        assert!(sources.check("entity.max_health"));

        let wolf = of(&entity(&EntityType::WOLF));
        assert!(wolf.check("!entity.tamed && entity.tamed == false"));
        assert!(of(&entity(&EntityType::PIG)).get("entity.tamed").is_none());

        let mut tnt = entity(&EntityType::TNT);
        tnt.appearance.fuse = 42;
        assert!(of(&tnt).check("entity.fuse == 42"));
        assert!(
            of(&entity(&EntityType::TNT_MINECART))
                .get("entity.fuse")
                .is_none()
        );

        let mut drop = entity(&EntityType::ITEM);
        drop.item = crate::item_model::KeyedStack::new(ItemStack::new(
            5,
            &pumpkin_data::item::Item::DIAMOND,
        ));
        let sources = of(&drop);
        assert!(sources.check("entity.item == 'minecraft:diamond' && entity.item.count == 5"));
        assert_eq!(
            text(&sources, "target.item").as_deref(),
            Some("minecraft:diamond")
        );
        assert_eq!(
            sources.get("target.name"),
            Some(&SourceValue::Json(
                json!({"translate": "item.minecraft.diamond"})
            ))
        );
        drop.item =
            crate::item_model::KeyedStack::new(ItemStack::new(1, &pumpkin_data::item::Item::STONE));
        assert_eq!(
            of(&drop).get("target.name"),
            Some(&SourceValue::Json(
                json!({"translate": "block.minecraft.stone"})
            ))
        );

        let mut painting = entity(&EntityType::PAINTING);
        painting.appearance.thing.variant = 0;
        let sources = of(&painting);
        let variant = pumpkin_data::painting_variant::PaintingVariant::all()[0];
        assert_eq!(
            text(&sources, "entity.painting"),
            Some(format!("minecraft:{}", variant.to_name()))
        );

        let stand = of(&entity(&EntityType::ARMOR_STAND));
        assert!(stand.get("entity.health").is_none() && stand.get("entity.max_health").is_none());
    }

    #[test]
    fn a_converting_mob_names_what_it_turns_into() {
        use crate::entity::appearance::AppearanceFlag;
        use pumpkin_data::entity::EntityType;
        let mut zombie = entity(&EntityType::ZOMBIE);
        assert!(of(&zombie).get("entity.converting").is_none());
        zombie
            .appearance
            .flags
            .set(AppearanceFlag::FreezeConverting, true);
        let sources = of(&zombie);
        assert_eq!(
            text(&sources, "entity.converting").as_deref(),
            Some("minecraft:frostbite")
        );
        assert_eq!(
            sources.get("entity.converting.name"),
            Some(&SourceValue::Json(
                json!({"translate": "entity.minecraft.frostbite"})
            ))
        );
        let mut husk = entity(&EntityType::HUSK);
        husk.appearance.flags.set(AppearanceFlag::Converting, true);
        assert!(of(&husk).check("entity.converting == 'minecraft:zombie'"));
        let mut cured = entity(&EntityType::ZOMBIE_VILLAGER);
        cured.appearance.flags.set(AppearanceFlag::Converting, true);
        assert!(of(&cured).check("entity.converting == 'minecraft:villager'"));
    }

    #[test]
    fn a_pets_owner_by_uuid_and_by_name_from_the_player_list() {
        use pumpkin_data::entity::EntityType;
        let owner = uuid::Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        let mut parrot = entity(&EntityType::PARROT);
        let sources = of(&parrot);
        assert!(
            sources.get("entity.owner.uuid").is_none() && sources.get("entity.owner").is_none()
        );
        parrot.appearance.tamable_flags = 4;
        parrot.tame_owner = Some(Box::new(owner));
        // Not in the player list: the UUID alone.
        let sources = of(&parrot);
        assert!(sources.check("entity.tamed"));
        assert_eq!(
            text(&sources, "entity.owner.uuid").as_deref(),
            Some("01234567-89ab-cdef-0123-456789abcdef")
        );
        assert!(sources.get("entity.owner").is_none());
        let sources = Sources::for_entity(&parrot, None, Some("Alex"), &ModNames::default());
        assert_eq!(text(&sources, "entity.owner").as_deref(), Some("Alex"));
        // A name without an owner on the entity is not set.
        let wolf = entity(&EntityType::WOLF);
        let sources = Sources::for_entity(&wolf, None, Some("Alex"), &ModNames::default());
        assert!(sources.get("entity.owner").is_none());
    }
}
