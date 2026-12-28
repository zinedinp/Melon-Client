//! Editing structure blocks and jigsaw blocks against the integrated server.

use super::{MenuWorld, block_name, wait_for};
use melon_net::play::chat::ChatEvent;
use melon_net::play::game::GameEvent;
use melon_world::operator_block::OperatorBlock;
use melon_world::operator_block::jigsaw::{JigsawBlock, Joint};
use melon_world::operator_block::structure::{StructureBlock, StructureMode, StructureUpdate};
use miraculix::cast::Cast;
use pumpkin_data::block_rotation::{Mirror, Rotation};

/// Puts `block` two blocks from the player and waits until it stands.
fn place(w: &mut MenuWorld, block: &str) -> [i32; 3] {
    let (x, y, z) = w.world.spawn.pos;
    let at = [x + 2.0, y, z].map(|v| v.floor().saturating_as::<i32>());
    let [bx, by, bz] = at;
    w.world
        .session
        .send_command(&format!("setblock {bx} {by} {bz} {block}"));
    w.wait("the block stands", |w| {
        w.changed
            .iter()
            .any(|&(pos, id)| pos == at && block.starts_with(block_name(id)))
    });
    at
}

/// The next tag of the block at `at` that is `wanted`.
fn holds(
    session: &mut melon_net::Session,
    at: [i32; 3],
    what: &str,
    wanted: &dyn Fn(&OperatorBlock) -> bool,
) {
    let mut events = Vec::new();
    wait_for(session, &mut events, what, &|event| {
        matches!(event, GameEvent::BlockEntityData { pos, operator_block: Some(block), .. }
            if *pos == at && wanted(block))
    });
}

/// Every value comes back as it was sent, and saving works on the server.
#[test]
#[ignore = "starts an integrated server"]
fn a_structure_block_is_edited_and_saves() {
    let mut w = MenuWorld::open("structure-block", "Builder");
    let at = place(&mut w, "structure_block[mode=save]");
    let session = &mut w.world.session;
    let edited = StructureBlock {
        mode: StructureMode::Load,
        name: "melon:hut".into(),
        offset: [-3, 2, 4],
        size: [5, 6, 7],
        mirror: Mirror::FrontBack,
        rotation: Rotation::Clockwise90,
        data: "chest".into(),
        ignore_entities: false,
        strict: true,
        show_air: true,
        show_bounding_box: false,
        integrity: 0.5,
        seed: -9,
    };
    session.send_set_structure_block(at, StructureUpdate::Data, &edited);
    let wanted = OperatorBlock::Structure(edited.clone());
    holds(session, at, "the edited structure block", &|block| {
        *block == wanted
    });

    let save = StructureBlock {
        mode: StructureMode::Save,
        size: [2, 2, 2],
        ..edited
    };
    session.send_set_structure_block(at, StructureUpdate::Save, &save);
    let mut events = Vec::new();
    wait_for(session, &mut events, "the save's message", &|event| {
        matches!(event, GameEvent::Chat(ChatEvent::System { content, .. })
            if format!("{content:?}").contains("structure_block.save_success"))
    });
}

/// A jigsaw block's values come back, and Generate builds from it.
#[test]
#[ignore = "starts an integrated server"]
fn a_jigsaw_block_is_edited() {
    let mut w = MenuWorld::open("jigsaw", "Builder");
    let at = place(&mut w, "jigsaw[orientation=up_north]");
    let session = &mut w.world.session;
    let edited = JigsawBlock {
        name: "melon:door".into(),
        target: "minecraft:city_anchor".into(),
        pool: "minecraft:ancient_city/city_center".into(),
        final_state: "minecraft:stone".into(),
        joint: Some(Joint::Aligned),
        selection_priority: 7,
        placement_priority: -2,
    };
    session.send_set_jigsaw_block(at, &edited);
    let wanted = OperatorBlock::Jigsaw(edited.clone());
    holds(session, at, "the edited jigsaw block", &|block| {
        *block == wanted
    });
    session.send_jigsaw_generate(at, 1, false);
    let mut events = Vec::new();
    wait_for(
        session,
        &mut events,
        "the structure",
        &|event| matches!(event, GameEvent::BlocksChanged(changes) if changes.len() > 100),
    );
}
