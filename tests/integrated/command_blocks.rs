//! Editing command blocks and minecarts with one against the integrated server.

use super::{MenuWorld, block_name, wait_for};
use melon_net::play::chat::ChatEvent;
use melon_net::play::game::{AddEntity, EntityPacket, GameEvent};
use melon_world::command_block::{CommandBlockTag, Mode, Options};
use melon_world::entity::tracker::Entities;
use melon_world::player::hands::Hand;
use miraculix::cast::Cast;

/// A click has the server say what the block holds, Done changes the block and
/// its command, and a later click says so.
#[test]
#[ignore = "starts an integrated server"]
fn a_command_block_is_edited() {
    let mut w = MenuWorld::open("command-block", "Editor");
    let (x, y, z) = w.world.spawn.pos;
    let at = [x + 2.0, y, z].map(|v| v.floor().saturating_as::<i32>());
    let [bx, by, bz] = at;
    w.world
        .session
        .send_command(&format!("setblock {bx} {by} {bz} command_block[facing=up]"));
    w.wait("the command block stands", |w| {
        w.changed
            .iter()
            .any(|&(pos, id)| pos == at && block_name(id) == "command_block")
    });

    let mut events = Vec::new();
    let session = &mut w.world.session;
    let mut open = |session: &mut melon_net::Session, sequence| -> CommandBlockTag {
        events.clear();
        session.send_use_item_on(Hand::Main, at, 1, [0.5, 1.0, 0.5], false, sequence);
        let event = wait_for(session, &mut events, "the command", &|event| {
            matches!(event, GameEvent::BlockEntityData { pos, command_block: Some(_), .. }
                if *pos == at)
        });
        let GameEvent::BlockEntityData {
            command_block: Some(tag),
            ..
        } = event
        else {
            unreachable!("the event waited for");
        };
        *tag
    };
    let new = open(session, 1);
    assert_eq!((new.block.command.as_str(), new.automatic), ("", false));

    let options = Options {
        mode: Mode::Auto,
        conditional: true,
        automatic: false,
    };
    session.send_set_command_block(at, "say w\u{f6}rld", false, options);
    let mut events = Vec::new();
    wait_for(session, &mut events, "the repeating block", &|event| {
        matches!(event, GameEvent::BlocksChanged(changes) if changes
            .iter()
            .any(|&(pos, id)| pos == at && Options::of(id, false) == Some(options)))
    });
    let edited = open(session, 2);
    assert_eq!(edited.block.command, "say w\u{f6}rld");
    assert!(!edited.block.track_output && !edited.automatic);

    // The edit screen pauses the world, and the server still answers it.
    let server = w.world.server.as_ref().expect("the server runs");
    server.set_paused(true);
    std::thread::sleep(std::time::Duration::from_millis(200));
    session.send_set_command_block(at, "say paused", true, options);
    let paused = open(session, 3);
    assert_eq!(paused.block.command, "say paused");
    session.send_command_suggestion(9, "/give Edi");
    let mut events = Vec::new();
    let answer = wait_for(
        session,
        &mut events,
        "suggestions",
        &|event| matches!(event, GameEvent::Chat(ChatEvent::Suggestions(found)) if found.transaction == 9),
    );
    let GameEvent::Chat(ChatEvent::Suggestions(names)) = answer else {
        unreachable!("the event waited for");
    };
    let found: Vec<&str> = names.matches.iter().map(|(text, _)| &**text).collect();
    assert_eq!((names.start, names.length, found), (6, 3, vec!["Editor"]));
}

/// A minecart's command comes back as its entity data.
#[test]
#[ignore = "starts an integrated server"]
fn a_command_minecart_is_edited() {
    let mut w = MenuWorld::open("command-cart", "Driver");
    let mut events = Vec::new();
    let session = &mut w.world.session;
    session.send_command("summon command_block_minecart ~2 ~ ~ {NoGravity:1b,Command:\"say a\"}");
    let kind = i32::from(pumpkin_data::entity::EntityType::COMMAND_BLOCK_MINECART.id);
    let added = wait_for(
        session,
        &mut events,
        "the minecart",
        &|event| matches!(event, GameEvent::Entity(EntityPacket::Add(AddEntity { kind: k, .. })) if *k == kind),
    );
    let GameEvent::Entity(EntityPacket::Add(add)) = added else {
        unreachable!("the event waited for");
    };
    let id = add.id;
    let mut entities = Entities::default();
    let own = session.info.entity_id;
    entities.apply(EntityPacket::Add(add), own);
    let mut command = |session: &mut melon_net::Session, wanted: &str| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let events = events
                .drain(..)
                .chain(session.poll().into_iter().filter_map(|event| match event {
                    melon_net::WorldEvent::Game(event) => Some(event),
                    _ => None,
                }));
            for event in events {
                if let GameEvent::Entity(packet) = event {
                    entities.apply(packet, own);
                }
            }
            let cart = entities.get(id).expect("the minecart stays");
            let block = cart.command_block.as_ref().expect("a command");
            if block.command == wanted {
                return;
            }
            assert!(
                std::time::Instant::now() < until,
                "{wanted:?} never came, it is {:?}",
                block.command
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    command(session, "say a");
    session.send_set_command_minecart(id, "say b", true);
    command(session, "say b");
}

/// The server's completions replace only what they complete: an option inside a
/// selector's brackets, with or without the command's slash.
#[test]
#[ignore = "starts an integrated server"]
fn completions_start_where_the_server_parsed_to() {
    let mut w = MenuWorld::open("completions", "Editor");
    let session = &mut w.world.session;
    let mut events = Vec::new();
    for (id, text, start, wanted) in [
        (1, "/kill @n[ty", 9, "type="),
        (2, "kill @n[ty", 8, "type="),
        (3, "kill @n[", 8, "type="),
        (4, "kill @e[sort=ne", 13, "nearest"),
        (5, "give Edi", 5, "Editor"),
    ] {
        session.send_command_suggestion(id, text);
        let answer = wait_for(
            session,
            &mut events,
            text,
            &|event| matches!(event, GameEvent::Chat(ChatEvent::Suggestions(found)) if found.transaction == id),
        );
        let GameEvent::Chat(ChatEvent::Suggestions(found)) = answer else {
            unreachable!("the event waited for");
        };
        assert_eq!(found.start, start, "{text:?}: {found:?}");
        let texts: Vec<&str> = found.matches.iter().map(|(text, _)| &**text).collect();
        assert!(texts.contains(&wanted), "{text:?}: {texts:?}");
    }
}
