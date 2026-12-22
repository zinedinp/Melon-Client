//! The item's step: `Item.useOn` of the items that do something to the
//! block clicked, as they answer on the client. A block item places
//! itself instead (`block_placement`).

use pumpkin_data::data_component_impl::BlocksAttacksImpl;
use pumpkin_data::tag::{self, Taggable};

use super::block::is_water_bottle;
use super::{Ability, Click, Reply};
use crate::block_placement::Dir;

/// `Item.useOn` of the held item on the clicked block.
#[must_use]
pub fn use_on(click: &Click<'_>) -> Reply {
    let held = click.held();
    if held.is_empty() {
        return Reply::Pass;
    }
    let key = held.item.registry_key;
    let block = click.block();
    let clicked = block.name;
    if key.ends_with("_spawn_egg") {
        return Reply::SUCCESS;
    }
    if key.ends_with("_axe") {
        return Reply::success_or(axe_acts_on(clicked), Reply::Pass);
    }
    if key.ends_with("_shovel") {
        // `ShovelItem.useOn`: a path, or a campfire put out.
        let path = matches!(
            clicked,
            "grass_block" | "dirt" | "podzol" | "coarse_dirt" | "mycelium" | "rooted_dirt"
        );
        return Reply::success_or(
            path && click.above_air || clicked.ends_with("campfire"),
            Reply::Pass,
        );
    }
    if key.ends_with("_hoe") {
        let tilled = matches!(
            clicked,
            "grass_block" | "dirt_path" | "dirt" | "coarse_dirt" | "rooted_dirt"
        );
        return Reply::success_or(tilled && click.above_air, Reply::Pass);
    }
    if key.ends_with("minecart") {
        // `MinecartItem.useOn`: only on rails, and nothing else after it.
        return if block.has_tag(&tag::Block::MINECRAFT_RAILS) {
            Reply::SUCCESS
        } else {
            Reply::Fail
        };
    }
    let taken = match key {
        "flint_and_steel" | "fire_charge" | "armor_stand" | "item_frame" | "glow_item_frame"
        | "painting" | "end_crystal" => true,
        "bone_meal" => is_growable(clicked),
        // `EnderEyeItem.useOn`: into an empty frame.
        "ender_eye" => clicked == "end_portal_frame" && !click.flag("eye"),
        // `HoneycombItem.useOn`: whatever has a waxed form.
        "honeycomb" => waxed_form(clicked),
        "shears" => shears_crop(click),
        "compass" => clicked == "lodestone",
        "filled_map" => block.has_tag(&tag::Block::MINECRAFT_BANNERS),
        "potion" => {
            is_water_bottle(held)
                && click.face != Dir::Down
                && block.has_tag(&tag::Block::MINECRAFT_CONVERTIBLE_TO_MUD)
        }
        "firework_rocket" => !click.player.on(Ability::FallFlying),
        _ => false,
    };
    Reply::success_or(taken, Reply::Pass)
}

/// `ShearsItem.useOn`: a growing plant's tip stops growing.
fn shears_crop(click: &Click<'_>) -> bool {
    let tip = matches!(
        click.block().name,
        "kelp" | "weeping_vines" | "twisting_vines" | "cave_vines"
    );
    tip && click.number("age").is_some_and(|age| age < 25)
}

/// What the held item's `useOn` sounds like on the clicked block, heard by
/// its user alone: `BlockTransformer.transformBlock`'s shovel path and hoe
/// till (not from below, nothing but air above), and `ShearsItem.useOn`'s
/// crop. `secondary_use` is `isSecondaryUseActive`.
#[must_use]
pub fn use_on_sound(click: &Click<'_>, secondary_use: bool) -> Option<&'static str> {
    // `ItemStack.useOn`: nothing in adventure mode.
    if !click.player.on(Ability::MayBuild) {
        return None;
    }
    let key = click.held().item.registry_key;
    if key == "shears" {
        return shears_crop(click).then_some("block.growing_plant.crop");
    }
    let shovel = key.ends_with("_shovel");
    if !shovel && !key.ends_with("_hoe") {
        return None;
    }
    // `playerHasBlockingItemUseIntent`: a shield in the off hand guards.
    let off = click.hands[1];
    if click.main_hand && off.get_data_component::<BlocksAttacksImpl>().is_some() && !secondary_use
    {
        return None;
    }
    let block = click.block();
    let up = click.face != Dir::Down && click.above_air;
    if shovel {
        (up && block.has_tag(&tag::Block::MINECRAFT_TURNS_INTO_DIRT_PATH))
            .then_some("item.shovel.flatten")
    } else {
        let tilled = up
            && (block.has_tag(&tag::Block::MINECRAFT_TURNS_INTO_FARMLAND)
                || block.name == "coarse_dirt");
        (tilled || block.name == "rooted_dirt").then_some("item.hoe.till")
    }
}

/// `AxeItem.useOn`: a log or wood stripped, copper scraped or unwaxed.
fn axe_acts_on(clicked: &str) -> bool {
    let strippable = ["_log", "_wood", "_stem", "_hyphae"]
        .iter()
        .any(|end| clicked.ends_with(end))
        && !clicked.starts_with("stripped_");
    let copper = clicked.contains("copper")
        && (clicked.starts_with("waxed_")
            || clicked.contains("exposed")
            || clicked.contains("weathered")
            || clicked.contains("oxidized"));
    strippable || copper || clicked == "bamboo_block"
}

/// `HoneycombItem.getWaxed`: an unwaxed block whose `waxed_` twin exists.
fn waxed_form(clicked: &str) -> bool {
    !clicked.starts_with("waxed_")
        && pumpkin_data::Block::from_registry_key(&format!("waxed_{clicked}")).is_some()
}

/// What bone meal grows.
fn is_growable(name: &str) -> bool {
    name.ends_with("_sapling")
        || name.ends_with("_mushroom")
        || name.ends_with("_stem")
        || name.ends_with("_nylium")
        || matches!(
            name,
            "grass_block"
                | "moss_block"
                | "wheat"
                | "carrots"
                | "potatoes"
                | "beetroots"
                | "short_grass"
                | "fern"
                | "bamboo"
                | "bamboo_sapling"
                | "sweet_berry_bush"
                | "cocoa"
                | "kelp"
                | "sea_pickle"
                | "seagrass"
                | "azalea"
                | "flowering_azalea"
                | "cave_vines"
                | "cave_vines_plant"
                | "glow_lichen"
                | "mangrove_propagule"
                | "pink_petals"
                | "big_dripleaf"
                | "small_dripleaf"
                | "torchflower_crop"
                | "pitcher_crop"
                | "rooted_dirt"
        )
}
