//! F3 + I with the server's NBT (`DebugQueryHandler`): an operator's
//! `/setblock` and `/summon` carry the tag the server sends back.

use glam::DVec3;
use melon_assets::i18n::Lang;
use melon_gui::text::font::Font;
use melon_net::play::snbt::{self, NbtCompound, NbtTag};

use crate::game::InWorld;

/// What a query was sent for.
pub(crate) enum Inspected {
    /// The block's `/setblock` without its tag.
    Block(String),
    /// The entity's type and where it stood.
    Entity(&'static str, DVec3),
}

/// `DebugQueryHandler`: the last transaction and what it was for.
pub(crate) struct TagQueries {
    transaction: i32,
    pending: Option<Inspected>,
}

impl Default for TagQueries {
    fn default() -> Self {
        Self {
            transaction: -1,
            pending: None,
        }
    }
}

impl TagQueries {
    /// `startTransaction`: the id the query goes out with.
    fn start(&mut self, inspected: Inspected) -> i32 {
        self.pending = Some(inspected);
        self.transaction = self.transaction.wrapping_add(1);
        self.transaction
    }

    /// `handleResponse`: what the answer to `transaction` was for.
    fn answer(&mut self, transaction: i32) -> Option<Inspected> {
        if transaction == self.transaction {
            self.pending.take()
        } else {
            None
        }
    }
}

/// `copyCreateEntityCommand` with a tag: no `UUID`, no `Pos`.
fn summon_command(kind: &str, at: DVec3, tag: Option<NbtCompound>) -> String {
    let base = format!(
        "/summon minecraft:{kind} {:.2} {:.2} {:.2}",
        at.x, at.y, at.z
    );
    match tag {
        Some(mut tag) => {
            tag.child_tags.remove("UUID");
            tag.child_tags.remove("Pos");
            format!("{base} {}", snbt::pretty(&tag))
        }
        None => base,
    }
}

impl InWorld {
    /// `queryBlockEntityTag`: asks for the block entity at `pos`.
    pub(in crate::game) fn query_block_tag(&mut self, pos: [i32; 3], setblock: String) {
        let transaction = self.tag_queries.start(Inspected::Block(setblock));
        self.joined
            .session
            .send_block_entity_tag_query(transaction, pos);
    }

    /// `queryEntityTag`.
    pub(in crate::game) fn query_entity_tag(&mut self, id: i32, kind: &'static str, at: DVec3) {
        let transaction = self.tag_queries.start(Inspected::Entity(kind, at));
        self.joined.session.send_entity_tag_query(transaction, id);
    }

    /// `ClientboundTagQueryPacket`: the command with the tag, copied.
    pub(in crate::game) fn receive_tag_query(
        &mut self,
        transaction: i32,
        tag: Option<NbtCompound>,
        lang: &Lang,
        font: &Font,
    ) {
        let Some(inspected) = self.tag_queries.answer(transaction) else {
            return;
        };
        let (command, message) = match inspected {
            Inspected::Block(setblock) => {
                let tag = tag.map(|tag| snbt::compact(&NbtTag::Compound(tag)));
                (
                    format!("{setblock}{}", tag.unwrap_or_default()),
                    "debug.inspect.server.block",
                )
            }
            Inspected::Entity(kind, at) => {
                (summon_command(kind, at, tag), "debug.inspect.server.entity")
            }
        };
        melon_base::platform::copy_to_clipboard(&command);
        self.debug_feedback(lang, font, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_counts_only_for_the_last_query() {
        let mut queries = TagQueries::default();
        let first = queries.start(Inspected::Block("/setblock 0 0 0 stone".into()));
        let second = queries.start(Inspected::Entity("pig", DVec3::ZERO));
        assert_eq!((first, second), (0, 1));
        assert!(queries.answer(first).is_none());
        assert!(matches!(
            queries.answer(second),
            Some(Inspected::Entity("pig", _))
        ));
        assert!(queries.answer(second).is_none(), "answered once");
    }

    #[test]
    fn a_summon_leaves_out_where_and_who_it_was() {
        let mut tag = NbtCompound::new();
        tag.put_int("Age", 3);
        tag.put("Pos", NbtTag::List(vec![NbtTag::Double(0.0)]));
        tag.put_int("UUID", 1);
        let command = summon_command("pig", DVec3::new(1.0, 2.0, 3.0), Some(tag));
        assert_eq!(command, "/summon minecraft:pig 1.00 2.00 3.00 {Age: 3}");
    }
}
