//! `ItemCooldowns`: the item groups the player may not use for a while.

use pumpkin_data::data_component_impl::UseCooldownImpl;
use pumpkin_data::item_stack::ItemStack;

use miraculix::cast::Cast;

/// `ItemCooldowns.CooldownInstance`: the group and its start and end tick.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cooldown {
    group: String,
    start: i32,
    end: i32,
}

/// `ItemCooldowns`.
#[derive(Clone, Debug, Default)]
pub struct ItemCooldowns {
    cooldowns: Vec<Cooldown>,
    tick_count: i32,
}

impl ItemCooldowns {
    /// `isOnCooldown`.
    #[must_use]
    pub fn is_on_cooldown(&self, stack: &ItemStack) -> bool {
        self.percent(stack, 0.0) > 0.0
    }

    /// `getCooldownPercent`: the share of the cooldown still to go.
    #[must_use]
    pub fn percent(&self, stack: &ItemStack, partial: f32) -> f32 {
        if self.cooldowns.is_empty() {
            return 0.0;
        }
        let group = group_of(stack);
        let Some(cooldown) = self.cooldowns.iter().find(|c| c.group == group) else {
            return 0.0;
        };
        let duration = (cooldown.end - cooldown.start).nearest_as::<f32>();
        let remaining =
            cooldown.end.nearest_as::<f32>() - (self.tick_count.nearest_as::<f32>() + partial);
        (remaining / duration).clamp(0.0, 1.0)
    }

    /// `tick`, from `Player.tick`.
    pub fn tick(&mut self) {
        self.tick_count += 1;
        let now = self.tick_count;
        self.cooldowns.retain(|c| c.end > now);
    }

    /// `addCooldown(ItemStack, time)`.
    pub fn add_for(&mut self, stack: &ItemStack, ticks: i32) {
        self.add(group_of(stack), ticks);
    }

    /// `addCooldown(Identifier, time)`.
    pub fn add(&mut self, group: String, ticks: i32) {
        let cooldown = Cooldown {
            start: self.tick_count,
            end: self.tick_count + ticks,
            group,
        };
        match self
            .cooldowns
            .iter_mut()
            .find(|c| c.group == cooldown.group)
        {
            Some(old) => *old = cooldown,
            None => self.cooldowns.push(cooldown),
        }
    }

    /// `removeCooldown`.
    pub fn remove(&mut self, group: &str) {
        self.cooldowns.retain(|c| c.group != group);
    }

    /// `ClientPacketListener.handleItemCooldown`: 0 ends it.
    pub fn apply_packet(&mut self, group: String, ticks: i32) {
        if ticks == 0 {
            self.remove(&group);
        } else {
            self.add(group, ticks);
        }
    }
}

/// `ItemCooldowns.getCooldownGroup`: the `use_cooldown` group, else the item's id.
fn group_of(stack: &ItemStack) -> String {
    let own = || format!("minecraft:{}", stack.item.registry_key);
    stack
        .get_data_component::<UseCooldownImpl>()
        .and_then(|cooldown| cooldown.cooldown_group.as_deref().map(namespaced))
        .unwrap_or_else(own)
}

/// An identifier with its namespace, `minecraft` when it has none.
fn namespaced(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

/// `UseCooldown.ticks` of `stack`, if it has the component.
#[must_use]
pub fn use_cooldown_ticks(stack: &ItemStack) -> Option<i32> {
    stack
        .get_data_component::<UseCooldownImpl>()
        .map(|cooldown| (cooldown.seconds * 20.0).saturating_as::<i32>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn a_pearl_on_cooldown_is_gated_until_it_runs_out() {
        let pearl = ItemStack::new(16, &Item::ENDER_PEARL);
        let mut cooldowns = ItemCooldowns::default();
        assert!(!cooldowns.is_on_cooldown(&pearl));
        cooldowns.apply_packet("minecraft:ender_pearl".to_owned(), 20);
        assert!(cooldowns.is_on_cooldown(&pearl));
        assert!(!cooldowns.is_on_cooldown(&ItemStack::new(1, &Item::SNOWBALL)));
        for _ in 0..10 {
            cooldowns.tick();
        }
        assert!((cooldowns.percent(&pearl, 0.0) - 0.5).abs() < 1e-6);
        for _ in 0..10 {
            cooldowns.tick();
        }
        assert!(!cooldowns.is_on_cooldown(&pearl));
        cooldowns.add_for(&pearl, 20);
        cooldowns.apply_packet("minecraft:ender_pearl".to_owned(), 0);
        assert!(!cooldowns.is_on_cooldown(&pearl));
        assert_eq!(use_cooldown_ticks(&pearl), Some(20));
    }
}
