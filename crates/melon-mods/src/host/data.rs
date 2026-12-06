//! The game data APIs: `world-generation/ore-generation`,
//! `loot/loot-tables` and `trading/trades`, from `melon_world::data_api`.

use melon_world::data_api::loot::loot_tables::{self, Note, SourceKind};
use melon_world::data_api::trading::trades;
use melon_world::data_api::world_generation::ore_generation;

use crate::bindings::{loot_tables as wit_loot, ore_generation as wit_ores, trades as wit_trades};
use crate::host::items::stack::to_wit;
use crate::runtime::state::HostState;

impl wit_ores::Host for HostState {
    fn ores(&mut self) -> Vec<wit_ores::Ore> {
        ore_generation::ores()
            .iter()
            .map(|ore| wit_ores::Ore {
                block: ore.block.clone(),
                item: to_wit(&ore.item),
                dimension: ore.dimension.clone(),
                min_y: ore.min_y,
                per_y: ore.per_y.clone(),
                only_in: ore.only_in.clone(),
                more_in: ore.more_in.clone(),
            })
            .collect()
    }
}

const fn note(note: Note) -> wit_loot::Note {
    match note {
        Note::PlayerKill => wit_loot::Note::PlayerKill,
        Note::SilkTouch => wit_loot::Note::SilkTouch,
        Note::Shears => wit_loot::Note::Shears,
        Note::Looting => wit_loot::Note::Looting,
        Note::Fortune => wit_loot::Note::Fortune,
        Note::SmeltsOnFire => wit_loot::Note::SmeltsOnFire,
        Note::Tool => wit_loot::Note::Tool,
        Note::Conditional => wit_loot::Note::Conditional,
        Note::Enchanted => wit_loot::Note::Enchanted,
        Note::RandomDyes => wit_loot::Note::RandomDyes,
        Note::SuspiciousStew => wit_loot::Note::SuspiciousStew,
    }
}

impl wit_loot::Host for HostState {
    fn tables(&mut self) -> Vec<wit_loot::Table> {
        loot_tables::tables()
            .iter()
            .map(|table| wit_loot::Table {
                id: table.id.clone(),
                kind: match table.kind {
                    SourceKind::Block => wit_loot::SourceKind::Block,
                    SourceKind::Entity => wit_loot::SourceKind::Entity,
                    SourceKind::Chest => wit_loot::SourceKind::Chest,
                },
                source: table.source.clone(),
                drops: table
                    .drops
                    .iter()
                    .map(|drop| wit_loot::Drop {
                        stack: to_wit(&drop.stack),
                        chance: drop.chance,
                        min: drop.min,
                        max: drop.max,
                        notes: drop.notes.iter().copied().map(note).collect(),
                    })
                    .collect(),
            })
            .collect()
    }
}

impl wit_trades::Host for HostState {
    fn offers(&mut self) -> Vec<wit_trades::Offer> {
        trades::offers()
            .iter()
            .map(|offer| wit_trades::Offer {
                profession: offer.profession.clone(),
                level: offer.level,
                wants: offer.wants.iter().map(to_wit).collect(),
                gives: to_wit(&offer.gives),
                max_uses: offer.max_uses,
                xp: offer.xp,
                villager_types: offer.villager_types.clone(),
            })
            .collect()
    }
}
