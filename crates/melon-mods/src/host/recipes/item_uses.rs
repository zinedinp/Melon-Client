//! `mod-client:recipes/item-uses`: fuels, compostables, anvil and grindstone
//! uses, from `melon_world::data_api::recipes::item_uses`.

use melon_world::data_api::recipes::item_uses::{self, StationUse};

use crate::bindings::item_uses as wit;
use crate::host::items::stack::to_wit;
use crate::runtime::state::HostState;

fn station_use(station: &StationUse) -> wit::StationUse {
    wit::StationUse {
        id: station.id.clone(),
        left: station.left.iter().map(to_wit).collect(),
        right: station.right.iter().map(to_wit).collect(),
        outputs: station.outputs.iter().map(to_wit).collect(),
        costs: station.costs.clone(),
    }
}

impl wit::Host for HostState {
    fn fuels(&mut self) -> Vec<wit::Fuel> {
        item_uses::fuels()
            .iter()
            .map(|fuel| wit::Fuel {
                item: to_wit(&fuel.item),
                burn_ticks: fuel.burn_ticks,
                speed: fuel.speed,
                fast_burn_ticks: fuel.fast_burn_ticks,
                fast_speed: fuel.fast_speed,
            })
            .collect()
    }

    fn compostables(&mut self) -> Vec<wit::Compostable> {
        item_uses::compostables()
            .iter()
            .map(|c| wit::Compostable {
                item: to_wit(&c.item),
                chance: c.chance,
            })
            .collect()
    }

    fn anvil(&mut self) -> Vec<wit::StationUse> {
        item_uses::anvil().iter().map(station_use).collect()
    }

    fn grindstone(&mut self) -> Vec<wit::StationUse> {
        item_uses::grindstone().iter().map(station_use).collect()
    }
}
