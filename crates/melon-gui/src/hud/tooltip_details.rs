//! What an item's tooltip ends with (`ItemStack.addDetailsToTooltip`): a
//! spawner's mob, and with advanced tooltips the durability left, the
//! item's id and how many components it has.

use pumpkin_data::data_component::DataComponent;
use pumpkin_data::data_component_impl::BlockEntityDataImpl;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use crate::text::{StyledText, colors};
use melon_assets::i18n::Lang;
use melon_world::spawner::spawn_data_mob;

/// `Spawner.appendHoverText` on a spawner or trial spawner: the mob its
/// block entity data spawns next, or how to set one.
pub(super) fn spawner_lines(lang: &Lang, stack: &ItemStack, lines: &mut Vec<StyledText>) {
    if stack.item.id != Item::SPAWNER.id && stack.item.id != Item::TRIAL_SPAWNER.id {
        return;
    }
    let mob = stack
        .get_data_component::<BlockEntityDataImpl>()
        .and_then(|data| spawn_data_mob(&data.nbt, "SpawnData"));
    if let Some(mob) = mob {
        let key = format!("entity.minecraft.{}", mob.resource_name);
        lines.push(StyledText::colored(lang.get_dynamic(&key), colors::GRAY));
        return;
    }
    lines.push(StyledText::default());
    lines.push(StyledText::colored(
        lang.get("block.minecraft.spawner.desc1"),
        colors::GRAY,
    ));
    let how = format!(" {}", lang.get("block.minecraft.spawner.desc2"));
    lines.push(StyledText::colored(&how, colors::BLUE));
}

/// `ItemStack.isDamaged`'s durability left and the most there is: only
/// for an item that can break and has taken damage.
fn durability(stack: &ItemStack) -> Option<(i32, i32)> {
    let max = stack.get_max_damage()?;
    if stack.is_unbreakable() || !stack.has_data_component(DataComponent::Damage) {
        return None;
    }
    let damage = stack.get_damage().clamp(0, max);
    (damage > 0).then_some((max - damage, max))
}

/// How many components the stack has: the item's own, less those its
/// patch removes, plus those the patch adds.
fn component_count(stack: &ItemStack) -> usize {
    let own = |id: &DataComponent| stack.item.components.iter().any(|(c, _)| c == id);
    let removed = stack
        .patch
        .iter()
        .filter(|(id, value)| value.is_none() && own(id))
        .count();
    let added = stack
        .patch
        .iter()
        .filter(|(id, value)| value.is_some() && !own(id))
        .count();
    stack.item.components.len() - removed + added
}

/// The lines advanced tooltips (F3+H) add: the durability of a damaged
/// item, the item's id and its component count.
pub(super) fn advanced_lines(lang: &Lang, stack: &ItemStack, lines: &mut Vec<StyledText>) {
    if let Some((left, max)) = durability(stack) {
        lines.push(StyledText::colored(
            &lang.format("item.durability", &[&left.to_string(), &max.to_string()]),
            colors::WHITE,
        ));
    }
    lines.push(StyledText::colored(
        &format!("minecraft:{}", stack.item.registry_key),
        colors::DARK_GRAY,
    ));
    let count = component_count(stack);
    if count > 0 {
        lines.push(StyledText::colored(
            &lang.format("item.components", &[&count.to_string()]),
            colors::DARK_GRAY,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::data_component_impl::{DataComponentImpl, UnbreakableImpl};
    use pumpkin_nbt::compound::NbtCompound;
    use pumpkin_nbt::tag::NbtTag;

    fn lang() -> Lang {
        Lang::from_pairs(&[
            ("item.durability", "Durability: %s / %s"),
            ("item.components", "%s component(s)"),
            ("entity.minecraft.zombie", "Zombie"),
            ("block.minecraft.spawner.desc1", "Interact with Spawn Egg:"),
            ("block.minecraft.spawner.desc2", "Sets Mob Type"),
        ])
    }

    fn plain(lines: &[StyledText]) -> Vec<String> {
        lines.iter().map(StyledText::to_plain).collect()
    }

    fn advanced(stack: &ItemStack) -> Vec<String> {
        let mut lines = Vec::new();
        advanced_lines(&lang(), stack, &mut lines);
        plain(&lines)
    }

    #[test]
    fn only_a_damaged_item_tells_its_durability() {
        let mut pickaxe = ItemStack::new(1, &Item::IRON_PICKAXE);
        let own = Item::IRON_PICKAXE.components.len();
        assert_eq!(
            advanced(&pickaxe),
            ["minecraft:iron_pickaxe", &format!("{own} component(s)")]
        );
        pickaxe.set_damage(50);
        assert_eq!(advanced(&pickaxe)[0], "Durability: 200 / 250");
        assert_eq!(advanced(&pickaxe)[1], "minecraft:iron_pickaxe");
        // More damage than it can take reads as none left.
        pickaxe.set_damage(999);
        assert_eq!(advanced(&pickaxe)[0], "Durability: 0 / 250");
        // What can't break tells none.
        pickaxe
            .patch
            .push((DataComponent::Unbreakable, Some(UnbreakableImpl.to_dyn())));
        assert_eq!(advanced(&pickaxe)[0], "minecraft:iron_pickaxe");
        assert_eq!(advanced(&ItemStack::new(1, &Item::STONE)).len(), 2);
    }

    #[test]
    fn the_component_count_follows_the_patch() {
        let mut pickaxe = ItemStack::new(1, &Item::IRON_PICKAXE);
        let own = Item::IRON_PICKAXE.components.len();
        assert!(!pickaxe.has_data_component(DataComponent::Unbreakable));
        pickaxe
            .patch
            .push((DataComponent::Unbreakable, Some(UnbreakableImpl.to_dyn())));
        assert_eq!(component_count(&pickaxe), own + 1);
        // Replacing one of its own adds none, removing one takes it away.
        pickaxe.set_damage(3);
        assert_eq!(component_count(&pickaxe), own + 1);
        pickaxe.patch.push((DataComponent::MaxDamage, None));
        assert_eq!(component_count(&pickaxe), own);
    }

    #[test]
    fn a_spawner_names_its_mob_or_says_how_to_set_one() {
        let spawner = |id: Option<&str>| {
            let mut stack = ItemStack::new(1, &Item::SPAWNER);
            if let Some(id) = id {
                let mut entity = NbtCompound::new();
                entity.put("id", NbtTag::String(id.into()));
                let mut data = NbtCompound::new();
                data.put("entity", NbtTag::Compound(entity));
                let mut nbt = NbtCompound::new();
                nbt.put("SpawnData", NbtTag::Compound(data));
                stack.patch.push((
                    DataComponent::BlockEntityData,
                    Some(BlockEntityDataImpl { nbt }.to_dyn()),
                ));
            }
            let mut lines = Vec::new();
            spawner_lines(&lang(), &stack, &mut lines);
            plain(&lines)
        };
        assert_eq!(spawner(Some("minecraft:zombie")), ["Zombie"]);
        let how = ["", "Interact with Spawn Egg:", " Sets Mob Type"];
        assert_eq!(spawner(None), how);
        assert_eq!(spawner(Some("minecraft:no_such_mob")), how);
        let mut lines = Vec::new();
        spawner_lines(&lang(), &ItemStack::new(1, &Item::STONE), &mut lines);
        assert!(lines.is_empty());
    }
}
