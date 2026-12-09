//! The blocks' own steps: `BlockBehaviour.useItemOn` and `useWithoutItem`
//! of every block that overrides them, as they answer on the client.

use std::sync::LazyLock;

use pumpkin_data::Block;
use pumpkin_data::data_component_impl::{
    BannerPatternsImpl, CompostableImpl, DyedColorImpl, JukeboxPlayableImpl, PotionContentsImpl,
};
use pumpkin_data::flower_pot_transformations::get_potted_item;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::potion::Potion;
use pumpkin_data::tag::{self, Taggable};

use super::{Ability, Click, Reply};
use crate::block_placement::Dir;
use crate::recipes::all::{self as recipes, Slot};

/// The stack is of `item`.
pub(super) fn is(stack: &ItemStack, item: &Item) -> bool {
    !stack.is_empty() && stack.item.id == item.id
}

/// The stack is a water bottle (`PotionContents.is(Potions.WATER)`).
pub(super) fn is_water_bottle(stack: &ItemStack) -> bool {
    is(stack, &Item::POTION)
        && stack
            .get_data_component::<PotionContentsImpl>()
            .and_then(|contents| contents.potion_id)
            == Some(i32::from(Potion::WATER.id))
}

/// `RecipePropertySet.CAMPFIRE_INPUT`: what a campfire cooks.
static CAMPFIRE_INPUTS: LazyLock<Vec<Slot>> = LazyLock::new(|| {
    recipes::vanilla()
        .into_iter()
        .filter(|r| r.recipe_type == recipes::CAMPFIRE)
        .filter_map(|r| r.inputs.into_iter().next())
        .collect()
});

/// `BlockBehaviour.useItemOn`: the block with the held item.
#[must_use]
pub fn use_item_on(click: &Click<'_>) -> Reply {
    let name = click.block().name;
    family_item_on(click, name).unwrap_or_else(|| single_item_on(click, name))
}

/// [`use_item_on`] of the blocks that come in families, told by their
/// names' ends: statues, cauldrons, signs, candles, pots, shelves, campfires.
fn family_item_on(click: &Click<'_>, name: &str) -> Option<Reply> {
    let held = click.held();
    let item = held.item;
    let empty = held.is_empty();
    if name.ends_with("copper_golem_statue") {
        return Some(golem_statue(name, held));
    }
    if name.ends_with("cauldron") {
        return Some(cauldron(click, name, held));
    }
    if name.ends_with("_wall_hanging_sign") {
        // `WallHangingSignBlock.shouldTryToChainAnotherHangingSign`.
        let side = click
            .facing()
            .is_some_and(|f| f.axis() != click.face.axis());
        if !empty && item.registry_key.ends_with("_hanging_sign") && side {
            return Some(Reply::Pass);
        }
        return Some(sign(click, held));
    }
    if name.ends_with("_hanging_sign") {
        // `CeilingHangingSignBlock.shouldTryToChainAnotherHangingSign`.
        if !empty && item.registry_key.ends_with("_hanging_sign") && click.face == Dir::Down {
            return Some(Reply::Pass);
        }
        return Some(sign(click, held));
    }
    if name.ends_with("_sign") {
        return Some(sign(click, held));
    }
    if name.ends_with("candle_cake") {
        // `CandleCakeBlock.useItemOn`: the click above the cake's middle hits the candle.
        if is(held, &Item::FLINT_AND_STEEL) || is(held, &Item::FIRE_CHARGE) {
            return Some(Reply::Pass);
        }
        let candle = click.at.y > 0.5;
        return Some(Reply::success_or(
            candle && empty && click.flag("lit"),
            Reply::TryEmptyHand,
        ));
    }
    if name.ends_with("candle") {
        return Some(Reply::success_or(
            empty && click.player.on(Ability::MayBuild) && click.flag("lit"),
            Reply::TryEmptyHand,
        ));
    }
    if name == "flower_pot" || name.starts_with("potted_") {
        // `FlowerPotBlock.useItemOn`: a plant goes into an empty pot.
        let plant = !empty && Block::AIR != get_potted_item(item.id);
        if !plant {
            return Some(Reply::TryEmptyHand);
        }
        return Some(if name == "flower_pot" {
            Reply::SUCCESS
        } else {
            Reply::CONSUME
        });
    }
    if name.ends_with("_shelf") {
        return Some(shelf(click));
    }
    if name.ends_with("campfire") {
        if CAMPFIRE_INPUTS.iter().any(|slot| slot.has(item.id)) && !empty {
            return Some(Reply::CONSUME);
        }
        let douses = item.has_tag(&tag::Item::MINECRAFT_DOUSES_CAMPFIRES);
        return Some(Reply::success_or(
            !empty && douses && click.flag("lit"),
            Reply::TryEmptyHand,
        ));
    }
    None
}

/// [`use_item_on`] of the other blocks, by name.
fn single_item_on(click: &Click<'_>, name: &str) -> Reply {
    let held = click.held();
    let item = held.item;
    let empty = held.is_empty();
    match name {
        "beehive" | "bee_nest" => {
            // The shears' harvest is the server's alone.
            let full = click.number("honey_level").is_some_and(|level| level >= 5);
            Reply::success_or(full && is(held, &Item::GLASS_BOTTLE), Reply::TryEmptyHand)
        }
        "cake" => {
            let candle = !empty && item.has_tag(&tag::Item::MINECRAFT_CANDLES);
            Reply::success_or(
                candle && click.number("bites") == Some(0),
                Reply::TryEmptyHand,
            )
        }
        "chiseled_bookshelf" => {
            if empty || !item.has_tag(&tag::Item::MINECRAFT_BOOKSHELF_BOOKS) {
                return Reply::TryEmptyHand;
            }
            match click.hit_slot(2, 3) {
                None => Reply::Pass,
                Some(slot) if click.flag(&format!("slot_{slot}_occupied")) => Reply::TryEmptyHand,
                Some(_) => Reply::SUCCESS,
            }
        }
        "composter" => {
            let compostable = !empty && held.get_data_component::<CompostableImpl>().is_some();
            let room = click.number("level").is_some_and(|level| level < 8);
            Reply::success_or(compostable && room, Reply::TryEmptyHand)
        }
        // The client never knows what the pot holds: always taken.
        "decorated_pot" => Reply::SUCCESS,
        "jukebox" => {
            if click.flag("has_record") {
                return Reply::TryEmptyHand;
            }
            let disc = !empty && held.get_data_component::<JukeboxPlayableImpl>().is_some();
            Reply::success_or(disc, Reply::TryEmptyHand)
        }
        "lectern" => {
            if click.flag("has_book") {
                Reply::TryEmptyHand
            } else if !empty && item.has_tag(&tag::Item::MINECRAFT_LECTERN_BOOKS) {
                Reply::SUCCESS
            } else if empty && click.main_hand {
                Reply::Pass
            } else {
                Reply::TryEmptyHand
            }
        }
        "note_block" => {
            let instrument =
                !empty && item.has_tag(&tag::Item::MINECRAFT_NOTEBLOCK_TOP_INSTRUMENTS);
            if instrument && click.face == Dir::Up {
                Reply::Pass
            } else {
                Reply::TryEmptyHand
            }
        }
        "pumpkin" => Reply::success_or(is(held, &Item::SHEARS), Reply::TryEmptyHand),
        "redstone_ore" | "deepslate_redstone_ore" => {
            // A block that can go next to it is placed; anything else lights it up.
            if !empty && Block::from_registry_key(item.registry_key).is_some() {
                Reply::Pass
            } else {
                Reply::SUCCESS
            }
        }
        "respawn_anchor" => {
            let chargeable = click.number("charges").is_some_and(|charges| charges < 4);
            if is(held, &Item::GLOWSTONE) && chargeable {
                Reply::SUCCESS
            } else if click.main_hand && is(click.other(), &Item::GLOWSTONE) && chargeable {
                Reply::Pass
            } else {
                Reply::TryEmptyHand
            }
        }
        "tnt" => Reply::success_or(
            is(held, &Item::FLINT_AND_STEEL) || is(held, &Item::FIRE_CHARGE),
            Reply::TryEmptyHand,
        ),
        "vault" => {
            // `SUCCESS_SERVER`: the server tries the key and swings.
            if !empty && click.prop("vault_state") == Some("active") {
                Reply::CONSUME
            } else {
                Reply::TryEmptyHand
            }
        }
        _ => Reply::TryEmptyHand,
    }
}

/// `CopperGolemStatueBlock` (waxed) and `WeatheringCopperGolemStatueBlock`:
/// any other item turns the statue to its next pose. An axe scrapes (the
/// axe's `useOn`), and wakes an unweathered unwaxed statue; honeycomb waxes.
fn golem_statue(name: &str, held: &ItemStack) -> Reply {
    let waxed = name.starts_with("waxed_");
    if !held.is_empty() && held.item.has_tag(&tag::Item::MINECRAFT_AXES) {
        return Reply::success_or(name == "copper_golem_statue", Reply::Pass);
    }
    if !waxed && is(held, &Item::HONEYCOMB) {
        return Reply::Pass;
    }
    Reply::SUCCESS
}

/// `SignBlock.useItemOn` on the client: always taken, swinging for an
/// applicator (a dye, an ink sac, honeycomb) the player may use. A waxed
/// sign also swings; the client doesn't know which are.
fn sign(click: &Click<'_>, held: &ItemStack) -> Reply {
    let key = held.item.registry_key;
    let applicator = !held.is_empty()
        && (key.ends_with("_dye") || matches!(key, "ink_sac" | "glow_ink_sac" | "honeycomb"));
    if applicator && click.player.on(Ability::MayBuild) {
        Reply::SUCCESS
    } else {
        Reply::CONSUME
    }
}

/// `ShelfBlock.useItemOn` on the client: the main hand's click on a slot
/// swaps, unless there is nothing to put in.
fn shelf(click: &Click<'_>) -> Reply {
    if !click.main_hand || click.hit_slot(1, 3).is_none() {
        return Reply::Pass;
    }
    if click.held().is_empty() {
        Reply::Pass
    } else {
        Reply::CONSUME
    }
}

/// `CauldronInteractions`: what each cauldron does with the held item.
fn cauldron(click: &Click<'_>, name: &str, held: &ItemStack) -> Reply {
    let full = click.number("level") == Some(3);
    let filling = is(held, &Item::WATER_BUCKET)
        || is(held, &Item::LAVA_BUCKET)
        || is(held, &Item::POWDER_SNOW_BUCKET);
    let taken = filling
        || match name {
            "cauldron" => is_water_bottle(held),
            "water_cauldron" => {
                let item = held.item;
                is(held, &Item::BUCKET) && full
                    || is(held, &Item::GLASS_BOTTLE)
                    || is_water_bottle(held) && !full
                    || !held.is_empty()
                        && item.has_tag(&tag::Item::MINECRAFT_CAULDRON_CAN_REMOVE_DYE)
                        && held.get_data_component::<DyedColorImpl>().is_some()
                    || item.registry_key.ends_with("_banner")
                        && held
                            .get_data_component::<BannerPatternsImpl>()
                            .is_some_and(|patterns| !patterns.layers.is_empty())
                    || item.registry_key.ends_with("_shulker_box")
            }
            "lava_cauldron" => is(held, &Item::BUCKET),
            "powder_snow_cauldron" => is(held, &Item::BUCKET) && full,
            _ => false,
        };
    Reply::success_or(taken, Reply::TryEmptyHand)
}

/// The menu blocks: `useWithoutItem` opens their screen on the server and
/// swings here.
fn opens_menu(name: &str) -> bool {
    matches!(
        name,
        "chest"
            | "trapped_chest"
            | "ender_chest"
            | "barrel"
            | "crafting_table"
            | "crafter"
            | "furnace"
            | "blast_furnace"
            | "smoker"
            | "enchanting_table"
            | "anvil"
            | "chipped_anvil"
            | "damaged_anvil"
            | "grindstone"
            | "cartography_table"
            | "loom"
            | "smithing_table"
            | "stonecutter"
            | "hopper"
            | "dispenser"
            | "dropper"
            | "brewing_stand"
            | "beacon"
            | "shulker_box"
    ) || name.ends_with("_shulker_box")
        || name.ends_with("copper_chest")
}

/// `BlockBehaviour.useWithoutItem`: the block alone, for the main hand.
#[must_use]
pub fn use_without_item(click: &Click<'_>) -> Reply {
    let name = click.block().name;
    if opens_menu(name) {
        return Reply::SUCCESS;
    }
    let opens_by_hand = !name.starts_with("iron_");
    if name.ends_with("_door") || name.ends_with("_trapdoor") {
        return Reply::success_or(opens_by_hand, Reply::Pass);
    }
    if name.ends_with("_fence_gate") || name.ends_with("_button") && !click.flag("powered") {
        return Reply::SUCCESS;
    }
    if name.ends_with("_button") {
        return Reply::CONSUME;
    }
    // The bed and the sign answer on the server (`SUCCESS_SERVER`).
    if name.ends_with("_bed") || name.ends_with("_sign") {
        return Reply::CONSUME;
    }
    if name.ends_with("candle_cake") {
        return Reply::success_or(click.player.on(Ability::CanEat), Reply::Pass);
    }
    if name == "flower_pot" {
        return Reply::CONSUME;
    }
    if name.starts_with("potted_") || name == "decorated_pot" {
        return Reply::SUCCESS;
    }
    match name {
        "lever" | "note_block" | "dragon_egg" => Reply::SUCCESS,
        "light" => Reply::CONSUME,
        "bell" => Reply::success_or(rings(click), Reply::Pass),
        "comparator" | "repeater" | "daylight_detector" => {
            Reply::success_or(click.player.on(Ability::MayBuild), Reply::Pass)
        }
        "command_block"
        | "chain_command_block"
        | "repeating_command_block"
        | "jigsaw"
        | "structure_block"
        | "test_block"
        | "test_instance_block" => {
            Reply::success_or(click.player.on(Ability::GameMaster), Reply::Pass)
        }
        "cake" => {
            if click.player.on(Ability::CanEat) {
                Reply::SUCCESS
            } else if click.hands[0].is_empty() {
                Reply::CONSUME
            } else {
                Reply::Pass
            }
        }
        "cave_vines" | "cave_vines_plant" => Reply::success_or(click.flag("berries"), Reply::Pass),
        "sweet_berry_bush" => {
            Reply::success_or(click.number("age").is_some_and(|age| age > 1), Reply::Pass)
        }
        "chiseled_bookshelf" => match click.hit_slot(2, 3) {
            None => Reply::Pass,
            Some(slot) => {
                Reply::success_or(click.flag(&format!("slot_{slot}_occupied")), Reply::CONSUME)
            }
        },
        "composter" => Reply::success_or(click.number("level") == Some(8), Reply::Pass),
        "jukebox" => Reply::success_or(click.flag("has_record"), Reply::Pass),
        "lectern" => Reply::success_or(click.flag("has_book"), Reply::CONSUME),
        "respawn_anchor" => {
            if click.number("charges") == Some(0) {
                Reply::Pass
            } else {
                Reply::CONSUME
            }
        }
        "redstone_wire" => Reply::success_or(
            click.player.on(Ability::MayBuild) && wire_toggles(click),
            Reply::Pass,
        ),
        _ => Reply::Pass,
    }
}

/// `BellBlock.isProperHit`: a side below the top, along the bell's
/// swing on the floor, across it on a wall, any under a ceiling.
fn rings(click: &Click<'_>) -> bool {
    if !click.face.is_horizontal() || click.at.y > 0.8124 {
        return false;
    }
    let along = click
        .facing()
        .is_some_and(|f| f.axis() == click.face.axis());
    match click.prop("attachment") {
        Some("floor") => along,
        Some("single_wall" | "double_wall") => !along,
        Some("ceiling") => true,
        _ => false,
    }
}

/// `RedStoneWireBlock.useWithoutItem`: a lone dot turns into a cross and a
/// cross back into a dot. (A cross whose four neighbours all connect stays
/// one, which only the neighbours tell; it is taken for a toggle.)
fn wire_toggles(click: &Click<'_>) -> bool {
    let sides = ["north", "east", "south", "west"].map(|side| click.prop(side));
    sides.iter().all(|s| *s == Some("none")) || sides.iter().all(|s| *s == Some("side"))
}
