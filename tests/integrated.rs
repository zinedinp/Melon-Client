//! Against a real integrated server: each test opens a fresh world in a

use std::path::PathBuf;

use melon_net::singleplayer::server::{self, IntegratedServer, Options};
use melon_net::singleplayer::{self, WorldSettings};
use melon_net::{Identity, Session, Teleport, WorldEvent};
use melon_world::entity::appearance::AppearanceFlag;
use melon_world::game_mode::GameMode;
use miraculix::cast::Cast;

#[path = "integrated/command_blocks.rs"]
mod command_blocks;
#[path = "integrated/operator_blocks.rs"]
mod operator_blocks;
#[path = "integrated/trading.rs"]
mod trading;

/// A fresh world, its server, and a session joined to it. Dropping it
struct TestWorld {
    session: Session,
    server: Option<IntegratedServer>,
    dir: PathBuf,
    /// What arrived while joining: the first `poll`.
    joined: Vec<WorldEvent>,
    /// The first position sync among them.
    spawn: Teleport,
    /// Held until the server stopped (fields drop after [`Drop::drop`]).
    _mods: ModsGuard,
}

/// The mods' blocks, channels and list are global to the process, and every server start
/// sets them anew (`pumpkin_mod::register_data`, even to none). So a world with mods runs
/// alone, the others side by side.
static MODS: std::sync::RwLock<()> = std::sync::RwLock::new(());

enum ModsGuard {
    Shared(#[allow(dead_code)] std::sync::RwLockReadGuard<'static, ()>),
    Alone(#[allow(dead_code)] std::sync::RwLockWriteGuard<'static, ()>),
}

impl ModsGuard {
    /// Alone when `game_dir` has mods.
    fn for_game(game_dir: &std::path::Path) -> Self {
        let modded = std::fs::read_dir(game_dir.join("mods"))
            .is_ok_and(|mut entries| entries.next().is_some());
        if modded {
            Self::Alone(
                MODS.write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            )
        } else {
            Self::Shared(
                MODS.read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            )
        }
    }
}

impl TestWorld {
    fn open(label: &str, settings: WorldSettings, view_distance: u8, username: &str) -> Self {
        Self::open_with(label, settings, view_distance, username, |_| {})
    }

    /// [`Self::open`], with `setup` given the game folder before the server starts.
    fn open_with(
        label: &str,
        settings: WorldSettings,
        view_distance: u8,
        username: &str,
        setup: impl FnOnce(&std::path::Path),
    ) -> Self {
        let dir = std::env::temp_dir().join(format!("melon-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        setup(&dir.join("game"));
        let mods = ModsGuard::for_game(&dir.join("game"));
        let (server, pipe) = server::start(Options {
            save_path: dir.clone(),
            game_dir: dir.join("game"),
            settings,
            view_distance,
            simulation_distance: view_distance,
            host: server::Host {
                uuid: Identity::Offline {
                    username: username.to_owned(),
                }
                .uuid(),
                name: username.to_owned(),
                online: false,
            },
            upgrade: None,
        })
        .expect("the world should open");
        let identity = Identity::Offline {
            username: username.to_owned(),
        };
        let mut session = melon_net::join_stream(
            pipe,
            &identity,
            &melon_net::ClientInfo::default(),
            Box::new(|| {}),
        )
        .expect("joining the integrated server should work");
        let joined = session.poll();
        let spawn = joined
            .iter()
            .find_map(|e| match e {
                WorldEvent::Teleport(t) => Some(*t),
                _ => None,
            })
            .expect("the join waits for a spawn position");
        Self {
            session,
            server: Some(server),
            dir,
            joined,
            spawn,
            _mods: mods,
        }
    }

    /// Leaves and stops the server, which saves the world.
    fn stop(&mut self) {
        self.session.close();
        self.server = None;
    }
}

impl Drop for TestWorld {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Opens a real world, joins it over the pipe, then saves and stops.
#[test]
#[ignore = "generates terrain and writes worlds to disk"]
fn joins_two_worlds_in_one_process() {
    for label in ["first", "second"] {
        use melon_net::play::game::GameEvent;
        let mut world = TestWorld::open(
            &format!("integrated-{label}"),
            WorldSettings::default(),
            2,
            "Tester",
        );
        let joined = std::mem::take(&mut world.joined);
        let mut chunks = joined
            .iter()
            .filter(|e| matches!(e, WorldEvent::ChunkLoaded(_)))
            .count();
        assert!(chunks > 0, "the spawn chunk should arrive");
        let mut health = None;
        let mut inventory = None;
        let note = |event: &GameEvent, health: &mut Option<f32>, inventory: &mut Option<usize>| {
            match event {
                GameEvent::Health { health: h, .. } => *health = Some(*h),
                GameEvent::ContainerContent {
                    container: 0,
                    slots,
                    ..
                } => *inventory = Some(slots.len()),
                _ => {}
            }
        };
        for event in &joined {
            if let WorldEvent::Game(event) = event {
                note(event, &mut health, &mut inventory);
            }
        }
        let Teleport {
            pos, yaw, pitch, ..
        } = world.spawn;
        let session = &mut world.session;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while (chunks < 25 || health.is_none() || inventory.is_none())
            && std::time::Instant::now() < until
        {
            for event in session.poll() {
                match event {
                    WorldEvent::ChunkLoaded(_) => chunks += 1,
                    WorldEvent::Game(event) => {
                        note(&event, &mut health, &mut inventory);
                    }
                    _ => {}
                }
            }
            assert!(session.ended().is_none(), "kicked: {:?}", session.ended());
            session.send_position(pos, yaw, pitch, true, false);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(chunks >= 25, "only {chunks} chunks arrived");
        assert_reported_to_the_server(&world, "Tester");
        assert_eq!(health, Some(20.0), "a new player has full health");
        assert_eq!(inventory, Some(melon_world::inventory::SLOT_COUNT));
        world.stop();
        assert!(
            world.dir.join("level.dat").is_file(),
            "level.dat should be saved"
        );
    }
}

/// The server keeps what the client reported in `minecraft:mod_list`, as vanilla's
/// `ClientDebugInfo`: the brand and Melon itself, with its version.
fn assert_reported_to_the_server(world: &TestWorld, name: &str) {
    let server = world.server.as_ref().expect("the integrated server");
    let player = server
        .world("minecraft:overworld")
        .and_then(|w| w.get_player_by_name(name))
        .expect("the player on the server");
    let pumpkin::net::ClientPlatform::Java(client) = player.client.as_ref() else {
        panic!("a Java client");
    };
    assert!(
        client.debug_info().starts_with("melon("),
        "{}",
        client.debug_info()
    );
    let melon = client
        .reported_mods()
        .into_iter()
        .find(|(id, _)| id.to_string() == "melon:melon")
        .expect("Melon reports itself");
    assert_eq!(
        melon
            .1
            .iter()
            .find_map(|(k, v)| (k.to_string() == "melon:version").then_some(v.as_str())),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

/// The first of `events` that is `found`, polling `session` for up to 20
/// seconds until one arrives.
fn wait_for(
    session: &mut melon_net::Session,
    events: &mut Vec<melon_net::play::game::GameEvent>,
    what: &str,
    found: &dyn Fn(&melon_net::play::game::GameEvent) -> bool,
) -> melon_net::play::game::GameEvent {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if let Some(i) = events.iter().position(found) {
            return events.remove(i);
        }
        assert!(std::time::Instant::now() < until, "no {what} arrived");
        for event in session.poll() {
            if let WorldEvent::Game(event) = event {
                events.push(event);
            }
        }
        assert!(session.ended().is_none(), "{:?}", session.ended());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The command tree completes a literal and a registry argument, and the
/// server suggests player names.
fn check_completions(
    session: &mut melon_net::Session,
    events: &mut Vec<melon_net::play::game::GameEvent>,
) {
    use melon_net::play::chat::ChatEvent;
    use melon_net::play::game::GameEvent;
    let tree = wait_for(session, events, "the command tree", &|e| {
        matches!(e, GameEvent::Commands(_))
    });
    let GameEvent::Commands(tree) = tree else {
        unreachable!()
    };
    let gamem = tree.complete("gamem");
    assert_eq!(
        (gamem.start, gamem.literals),
        (0, vec!["gamemode".to_owned()])
    );

    let source = melon_net::play::chat::command_suggestions::Source {
        registries: &session.info.registries,
        known: &melon_net::play::chat::command_suggestions::Known::default(),
        selectors: true,
    };
    let enchant = tree.complete("enchant @a eff");
    let found: Vec<String> = enchant
        .arguments
        .iter()
        .filter_map(|a| melon_net::play::chat::command_suggestions::suggest(a, "eff", &source))
        .flatten()
        .map(|s| s.text)
        .collect();
    assert_eq!(found, ["minecraft:efficiency"]);

    session.send_command_suggestion(7, "/give Ch");
    let suggestions = wait_for(
        session,
        events,
        "suggestions",
        &|e| matches!(e, GameEvent::Chat(ChatEvent::Suggestions(s)) if s.transaction == 7),
    );
    let GameEvent::Chat(ChatEvent::Suggestions(suggestions)) = suggestions else {
        unreachable!()
    };
    println!("suggestions: {suggestions:?}");
    assert_ne!(
        suggestions.matches,
        [] as [(
            std::string::String,
            std::option::Option<melon_protocol::component::Component>
        ); 0]
    );
}

/// Game modes and chat against the integrated server: the owner gets
#[test]
#[ignore = "starts an integrated server"]
fn game_mode_switching_and_chat_round_trip() {
    use melon_net::play::chat::ChatEvent;
    use melon_net::play::game::GameEvent;
    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;

    let settings = WorldSettings {
        name: "World".to_owned(),
        game_mode: singleplayer::WorldCreationMode::Survival,
        seed: "42".to_owned(),
        difficulty: singleplayer::Difficulty::Easy,
        allow_cheats: true,
        ..Default::default()
    };
    let mut world = TestWorld::open("chat", settings, 4, "Chatter");
    let mut events: Vec<GameEvent> = std::mem::take(&mut world.joined)
        .into_iter()
        .filter_map(|e| match e {
            WorldEvent::Game(event) => Some(event),
            _ => None,
        })
        .collect();
    let session = &mut world.session;
    let entity_id = session.info.entity_id;

    let level = wait_for(
        session,
        &mut events,
        "permission level",
        &|e| matches!(e, GameEvent::PermissionLevel { entity_id: id, .. } if *id == entity_id),
    );
    let GameEvent::PermissionLevel { level, .. } = level else {
        unreachable!()
    };
    assert_eq!(level, 4);

    session.send_change_game_mode(GameMode::Creative);
    wait_for(session, &mut events, "game mode change", &|e| {
        matches!(e, GameEvent::GameMode(GameMode::Creative))
    });
    let abilities = wait_for(
        session,
        &mut events,
        "abilities",
        &|e| matches!(e, GameEvent::Abilities { flags, .. } if flags & 0x04 != 0),
    );
    assert!(matches!(abilities, GameEvent::Abilities { .. }));

    let book = melon_world::creative_tabs::TABS
        .iter()
        .flat_map(|t| &t.items)
        .find(|s| s.item.registry_key == "enchanted_book")
        .cloned()
        .expect("an enchanted book");
    session.send_creative_slot(36, &ItemStack::new(64, &Item::DIAMOND));
    session.send_creative_slot(37, &book);
    session.send_creative_slot(-1, &ItemStack::new(1, &Item::STONE));

    let mut secure = melon_net::play::chat::secure::SecureChat::new(
        session.info.uuid,
        false,
        std::sync::Arc::default(),
    );
    session.send_prepared(secure.chat("hallo welt").expect("chat packet"));
    let chat = wait_for(session, &mut events, "the chat message", &|e| {
        matches!(e, GameEvent::Chat(ChatEvent::Player(chat)) if chat.content == "hallo welt")
            || matches!(e, GameEvent::Chat(ChatEvent::Disguised { .. }))
            || matches!(e, GameEvent::Chat(ChatEvent::System { content, .. })
                if format!("{content:?}").contains("hallo welt"))
    });
    if let GameEvent::Chat(ChatEvent::Disguised { bound, .. }) = &chat {
        let decoration = session.info.chat_types.get(bound.chat_type);
        println!("chat type {}: {decoration:?}", bound.chat_type);
        assert_eq!(decoration.parameters, vec!["content".to_owned()]);
    }

    check_completions(session, &mut events);

    session.send_command("gamemode survival");
    wait_for(session, &mut events, "survival again", &|e| {
        matches!(e, GameEvent::GameMode(GameMode::Survival))
    });
}

/// What a player going to bed keeps of the world.
struct Sleeper {
    world: TestWorld,
    level: melon_world::level::Level,
    player: melon_world::player::PlayerState,
    /// The last position the server set.
    teleport: Option<glam::DVec3>,
    woken: bool,
}

impl Sleeper {
    /// Polls until `done`, for at most 20 s.
    fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done(self) {
            assert!(std::time::Instant::now() < until, "{what} didn't happen");
            for event in self.world.session.poll() {
                self.apply(event);
            }
            let ended = self.world.session.ended();
            assert!(ended.is_none(), "{ended:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn apply(&mut self, event: WorldEvent) {
        use melon_net::play::game::{EntityPacket, GameEvent};
        use melon_world::entity::appearance::SLEEPING_POS_INDEX;

        let own = self.world.session.info.entity_id;
        match event {
            WorldEvent::ChunkLoaded(chunk) => self.level.insert(chunk),
            WorldEvent::Teleport(t) => self.teleport = Some(t.pos.into()),
            WorldEvent::Game(GameEvent::BlocksChanged(changes)) => {
                for (pos, state) in changes {
                    self.level.set_block(pos, state, false);
                }
            }
            WorldEvent::Game(GameEvent::Animate { entity, action: 0 }) => {
                self.woken |= entity == own;
            }
            WorldEvent::Game(GameEvent::Entity(EntityPacket::Data { id, values })) if id == own => {
                for (index, value) in &values {
                    if *index == SLEEPING_POS_INDEX
                        && let Some(bed) = value.block_pos()
                    {
                        self.player.set_bed(bed, &self.level);
                    }
                }
            }
            _ => {}
        }
    }
}

/// A night in a bed: the client lies where the server puts it, and Leave Bed gets it up.
#[test]
#[ignore = "starts an integrated server"]
fn a_player_sleeps_in_a_bed_and_gets_up() {
    use glam::DVec3;
    use melon_net::play::game::PlayerCommand;
    use melon_world::bed;
    use melon_world::block_placement::Dir;
    use melon_world::player::hands::Hand;
    use melon_world::player::{MoveInput, PlayerState, SPRINT_WINDOW_DEFAULT};

    let settings = WorldSettings {
        seed: "4831".to_owned(),
        difficulty: singleplayer::Difficulty::Peaceful,
        allow_cheats: true,
        ..WorldSettings::default()
    };
    let mut world = TestWorld::open("bed", settings, 2, "Sleeper");
    let joined = std::mem::take(&mut world.joined);
    let (x, y, z) = world.spawn.pos;
    let mut sleeper = Sleeper {
        world,
        level: melon_world::level::Level::default(),
        player: PlayerState::new(DVec3::new(x, y, z)),
        teleport: None,
        woken: false,
    };
    for event in joined {
        sleeper.apply(event);
    }
    let Sleeper {
        world,
        level,
        player,
        ..
    } = &mut sleeper;
    let feet = land(&mut world.session, level, player, y).floor();
    let foot = Dir::East.offset([feet.x, feet.y, feet.z].map(Cast::saturating_as::<i32>));
    let head = Dir::East.offset(foot);
    world.session.send_command("time set midnight");
    for ([x, y, z], part) in [(foot, "foot"), (head, "head")] {
        let above = y + 1;
        world
            .session
            .send_command(&format!("setblock {x} {above} {z} air"));
        world.session.send_command(&format!(
            "setblock {x} {y} {z} red_bed[facing=east,part={part}]"
        ));
    }
    sleeper.wait("the bed was set", |s| {
        bed::orientation(&s.level, head) == Some(Dir::East)
    });
    // The night reaches the server's sky a tick later.
    std::thread::sleep(std::time::Duration::from_millis(500));

    sleeper.teleport = None;
    let session = &sleeper.world.session;
    session.send_use_item_on(Hand::Main, foot, 1, [0.5, 0.5, 0.5], false, 1);
    sleeper.wait("sleeping", |s| {
        s.player.bed() == Some(head) && s.teleport.is_some()
    });
    let lying = sleeper.player.feet();
    assert_eq!(Some(lying), sleeper.teleport, "where the server lays it");
    let eye = sleeper.player.tick_eye().y - lying.y;
    assert!((eye - 0.2).abs() < 1e-6, "{eye}");
    for _ in 0..20 {
        let walk = MoveInput {
            forward: 1.0,
            jump: true,
            ..MoveInput::default()
        };
        sleeper
            .player
            .tick(walk, &sleeper.level, 20, SPRINT_WINDOW_DEFAULT);
    }
    let moved = sleeper.player.feet() - lying;
    assert!(
        moved.x == 0.0 && moved.z == 0.0 && moved.y <= 0.0 && moved.y > -0.126,
        "asleep it only settles onto the mattress, {moved}"
    );

    sleeper.teleport = None;
    let session = &sleeper.world.session;
    session.send_player_command(PlayerCommand::StopSleeping);
    sleeper.wait("getting up", |s| {
        s.woken && s.player.bed().is_none() && s.teleport.is_some()
    });
}

/// Placing a sign opens its editor, what is written comes back as its text,
/// and a click opens the editor again.
#[test]
#[ignore = "starts an integrated server"]
fn a_sign_is_written_on() {
    use melon_net::play::game::GameEvent;
    use melon_protocol::component::Component;
    use melon_world::player::hands::Hand;
    use pumpkin_data::item::Item;

    let mut w = MenuWorld::open("sign", "Writer");
    let (x, y, z) = w.world.spawn.pos;
    let [x, y, z] = [x + 2.0, y, z].map(|v| v.floor().saturating_as::<i32>());
    let (stone, at) = ([x, y, z], [x, y + 1, z]);
    let above = y + 1;
    let session = &w.world.session;
    session.send_command(&format!("setblock {x} {y} {z} stone"));
    session.send_command(&format!("setblock {x} {above} {z} air"));
    w.wait("the stone stands", |w| {
        w.changed
            .iter()
            .any(|&(pos, id)| pos == stone && block_name(id) == "stone")
    });
    w.give(0, &Item::OAK_SIGN, 1);
    std::thread::sleep(std::time::Duration::from_millis(300));
    w.pump();

    let mut events = Vec::new();
    let session = &mut w.world.session;
    session.send_use_item_on(Hand::Main, stone, 1, [0.5, 1.0, 0.5], false, 1);
    let opened =
        |event: &GameEvent| matches!(event, GameEvent::OpenSignEditor { pos, .. } if *pos == at);
    let event = wait_for(session, &mut events, "sign editor", &opened);
    let GameEvent::OpenSignEditor { side, .. } = event else {
        unreachable!("the event waited for");
    };
    let lines = ["Hello", "", "w\u{f6}rld", "4"].map(str::to_owned);
    session.send_sign_update(at, &lines, side);
    wait_for(session, &mut events, "text", &|event| {
        matches!(event, GameEvent::BlockEntityData { pos, sign, .. } if *pos == at
            && sign.text(side).messages.each_ref().map(Component::plain_text) == lines)
    });
    session.send_use_item_on(Hand::Main, at, 1, [0.5, 0.5, 0.5], false, 2);
    wait_for(session, &mut events, "sign editor again", &opened);
}

/// Cave culling on real terrain: deep in the stone the walk reaches only
#[test]
#[ignore = "starts an integrated server"]
fn cave_culling_hides_terrain_from_underground() {
    use melon_world::culling::occlusion::{self, SectionState};
    use melon_world::terrain::section_visibility;
    use std::collections::HashMap;

    let settings = WorldSettings {
        seed: "4831".to_owned(),
        ..WorldSettings::default()
    };
    let mut world = TestWorld::open("culling", settings, 4, "Caver");
    let mut level = melon_world::level::Level::default();
    let mut visibility = HashMap::new();
    let mut insert = |level: &mut melon_world::level::Level, chunk: melon_world::chunk::Chunk| {
        visibility.insert((chunk.x, chunk.z), section_visibility(&chunk));
        level.insert(chunk);
    };
    let session = &mut world.session;
    for event in std::mem::take(&mut world.joined) {
        if let WorldEvent::ChunkLoaded(chunk) = event {
            insert(&mut level, chunk);
        }
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while level.chunk_count() < 81 && std::time::Instant::now() < until {
        for event in session.poll() {
            if let WorldEvent::ChunkLoaded(chunk) = event {
                insert(&mut level, chunk);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (x, y, z) = world.spawn.pos;
    let (cx, cz) = (
        melon_core::math::section_coord(x.saturating_as::<i32>()),
        melon_core::math::section_coord(z.saturating_as::<i32>()),
    );
    let (min_y, height) = level.height();
    let section_y = |block_y: i32| melon_core::math::section_coord(block_y - min_y);
    let reached = |block_y: i32| {
        occlusion::walk(
            (cx, section_y(block_y), cz),
            height,
            4,
            None,
            |(x, y, z)| match visibility.get(&(x, z)) {
                Some(sections) => SectionState::Loaded(sections[y.wrapping_as::<usize>()]),
                None => SectionState::Missing,
            },
        )
        .count()
    };
    let surface = reached(y.saturating_as::<i32>() + 2);
    let deep = reached(-40);
    println!("sections reached: surface {surface}, deep {deep}");
    assert!(
        deep * 4 < surface,
        "underground reached {deep} sections, the surface {surface}"
    );
}

/// Lets `player` fall onto the terrain and stand there for 100 ticks,
/// following the server's teleports; where it stands, near the spawn's `y`.
fn land(
    session: &mut Session,
    level: &mut melon_world::level::Level,
    player: &mut melon_world::player::PlayerState,
    y: f64,
) -> glam::DVec3 {
    use glam::DVec3;
    use melon_world::player::MoveInput;

    let mut pump = |level: &mut melon_world::level::Level,
                    player: &mut melon_world::player::PlayerState| {
        for event in session.poll() {
            match event {
                WorldEvent::ChunkLoaded(chunk) => level.insert(chunk),
                WorldEvent::Teleport(t) => {
                    let feet = DVec3::new(t.pos.0, t.pos.1, t.pos.2);
                    player.teleport(feet, DVec3::ZERO, feet);
                }
                _ => {}
            }
        }
        let feet = player.feet();
        session.send_position(
            (feet.x, feet.y, feet.z),
            0.0,
            0.0,
            player.on_ground(),
            false,
        );
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut settled_ticks = 0;
    while settled_ticks < 100 && std::time::Instant::now() < until {
        pump(level, player);
        player.tick(
            MoveInput::default(),
            level,
            20,
            melon_world::player::SPRINT_WINDOW_DEFAULT,
        );
        if player.on_ground() {
            settled_ticks += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        player.on_ground(),
        "never landed, feet at {:?}",
        player.feet()
    );
    let rest = player.feet();
    assert!(
        (rest.y - y).abs() < 3.0,
        "landed at {rest:?}, far from the spawn at y {y}"
    );
    rest
}

/// Walks around a freshly generated world with the real physics: the
#[test]
#[ignore = "generates terrain and writes worlds to disk"]
fn the_player_stands_and_walks_on_generated_terrain() {
    use glam::DVec3;
    use melon_world::player::{MoveInput, PlayerState};

    let settings = WorldSettings {
        seed: "4831".to_owned(),
        ..WorldSettings::default()
    };
    let mut world = TestWorld::open("physics", settings, 2, "Walker");
    let mut level = melon_world::level::Level::default();
    for event in std::mem::take(&mut world.joined) {
        if let WorldEvent::ChunkLoaded(chunk) = event {
            level.insert(chunk);
        }
    }
    let (x, y, z) = world.spawn.pos;
    let session = &mut world.session;
    let mut player = PlayerState::new(DVec3::new(x, y, z));

    let rest = land(session, &mut level, &mut player, y);

    // The server's move checks must not mistake walking for cheating.
    let mut snapped_back = 0;
    for tick in 0..60 {
        for event in session.poll() {
            match event {
                WorldEvent::ChunkLoaded(chunk) => level.insert(chunk),
                WorldEvent::Teleport(t) => {
                    snapped_back += 1;
                    let feet = DVec3::new(t.pos.0, t.pos.1, t.pos.2);
                    player.teleport(feet, DVec3::ZERO, feet);
                }
                _ => {}
            }
        }
        let feet = player.feet();
        session.send_position(
            (feet.x, feet.y, feet.z),
            0.0,
            0.0,
            player.on_ground(),
            false,
        );
        let input = MoveInput {
            forward: 1.0,
            jump: tick % 20 == 0,
            ..MoveInput::default()
        };
        player.tick(
            input,
            &level,
            20,
            melon_world::player::SPRINT_WINDOW_DEFAULT,
        );
        let feet = player.feet() + DVec3::new(0.0, 0.01, 0.0);
        let inside = melon_world::physics::block_boxes(
            &level,
            &melon_world::physics::Aabb::at_feet(feet, 0.5, 1.7),
        );
        assert!(inside.is_empty(), "inside a block at {feet:?}: {inside:?}");
    }
    assert!(
        (player.feet() - rest).length() > 1.0,
        "walking went nowhere from {rest:?}"
    );
    assert_eq!(snapped_back, 0, "the server rejected a walking move");
}

/// `melon:movement`: the server lists what it allows, its "moved too
/// quickly" check snaps a jump back, and a started state's grace lets the
/// same jump through.
#[test]
#[ignore = "starts an integrated server"]
fn a_custom_movement_state_bends_the_move_checks() {
    use pumpkin_mod::proto::movement::{CHANNEL, MovementPayload};
    use pumpkin_mod::registry::movement::{MovementSpec, register_movement};

    register_movement(MovementSpec {
        id: "itest:blink".to_owned(),
        extra_speed: 20.0,
        ..MovementSpec::default()
    })
    .unwrap();
    let mut world = TestWorld::open("movement", WorldSettings::default(), 2, "Blinker");
    let (x, y, z) = world.spawn.pos;
    let session = &mut world.session;
    session.send_register(&[CHANNEL]);

    // Polls for up to `secs`; the first teleport (acked), or `None`.
    let wait = |session: &mut Session, secs: u64, allowed: &mut Option<Vec<String>>| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while std::time::Instant::now() < until {
            for event in session.poll() {
                match event {
                    WorldEvent::Movement(MovementPayload::Allowed(ids)) => *allowed = Some(ids),
                    WorldEvent::Teleport(t) => {
                        session.send_accept_teleport(t.id, t.pos, t.yaw, t.pitch);
                        return Some(t);
                    }
                    _ => {}
                }
            }
            assert!(session.ended().is_none(), "{:?}", session.ended());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        None
    };
    let mut allowed = None;
    for _ in 0..10 {
        wait(session, 1, &mut allowed);
        if allowed.is_some() {
            break;
        }
    }
    assert!(
        allowed
            .expect("no Allowed arrived")
            .iter()
            .any(|id| id == "itest:blink"),
        "the server lists the registered state"
    );

    let up = (x, y + 15.0, z);
    session.send_position(up, 0.0, 0.0, false, false);
    let back = wait(session, 3, &mut None).expect("a 15 block jump snaps back");
    assert!((back.pos.1 - y).abs() < 1.0, "{back:?}");

    let start = MovementPayload::Start {
        id: "itest:blink".to_owned(),
    };
    session.send_custom_payload(CHANNEL, &start.encode());
    session.send_position(up, 0.0, 0.0, false, false);
    assert!(
        wait(session, 2, &mut None).is_none(),
        "the started state's grace lets the jump through"
    );
}

/// The JSON of a command tree, in the shape of vanilla's `commands.json` report.
mod command_dump {
    use melon_net::play::chat::commands::{CommandTree, NodeKind};
    use serde_json::{Map, Value, json};

    /// `command_argument_type` registry, by id.
    const PARSERS: &[&str] = &[
        "angle",
        "block_pos",
        "block_predicate",
        "block_state",
        "bool",
        "column_pos",
        "component",
        "context_float_provider",
        "context_int_provider",
        "dialog",
        "dimension",
        "double",
        "entity",
        "entity_anchor",
        "feature",
        "float",
        "float_range",
        "function",
        "game_profile",
        "gamemode",
        "greedy_string",
        "heightmap",
        "hex_color",
        "int_range",
        "integer",
        "item_predicate",
        "item_slot",
        "item_slots",
        "item_stack",
        "long",
        "loot_modifier",
        "loot_predicate",
        "loot_table",
        "message",
        "nbt_compound_tag",
        "nbt_path",
        "nbt_tag",
        "objective",
        "objective_criteria",
        "operation",
        "particle",
        "pattern",
        "quoted_string",
        "resource",
        "resource_location",
        "resource_or_tag",
        "resource_selector",
        "rotation",
        "score_holder",
        "scoreboard_slot",
        "slot_source",
        "style",
        "swing_animation",
        "swizzle",
        "team",
        "team_color",
        "template_mirror",
        "template_rotation",
        "time",
        "uuid",
        "vec2",
        "vec3",
        "word",
    ];
    pub(super) fn paths(tree: &CommandTree) -> Vec<Option<Vec<String>>> {
        let mut out = vec![None; tree.nodes.len()];
        out[tree.root] = Some(Vec::new());
        let mut queue = std::collections::VecDeque::from([tree.root]);
        while let Some(n) = queue.pop_front() {
            for &c in &tree.nodes[n].children {
                if out[c].is_none() {
                    let mut path = out[n].clone().unwrap();
                    path.push(match &tree.nodes[c].kind {
                        NodeKind::Literal(name) => name.to_string(),
                        NodeKind::Argument(a) => a.name.to_string(),
                        NodeKind::Root => String::new(),
                    });
                    out[c] = Some(path);
                    queue.push_back(c);
                }
            }
        }
        out
    }
    pub(super) fn node(
        tree: &CommandTree,
        paths: &[Option<Vec<String>>],
        n: usize,
        depth: usize,
    ) -> Value {
        let node = &tree.nodes[n];
        let mut out = Map::new();
        match &node.kind {
            NodeKind::Root => out.insert("type".into(), json!("root")),
            NodeKind::Literal(_) => out.insert("type".into(), json!("literal")),
            NodeKind::Argument(a) => {
                out.insert("type".into(), json!("argument"));
                let name = usize::try_from(a.parser_id)
                    .ok()
                    .and_then(|i| PARSERS.get(i))
                    .map_or_else(
                        || a.parser_id.to_string(),
                        |p| {
                            if p.contains(':') {
                                (*p).to_owned()
                            } else {
                                format!("minecraft:{p}")
                            }
                        },
                    );
                out.insert("parser".into(), json!(name));
                if let melon_net::play::chat::commands::Parser::Registry { registry, .. } =
                    &a.parser
                {
                    out.insert("registry".into(), json!(registry));
                }
                out.insert(
                    "suggestions".into(),
                    json!(a.suggestions.as_ref().map(|s| format!("{s:?}"))),
                );
                out.insert("greedy".into(), json!(a.greedy))
            }
        };
        if node.executable {
            out.insert("executable".into(), json!(true));
        }
        if let Some(target) = node.redirect {
            out.insert("redirect".into(), json!(paths[target]));
        }
        if !node.children.is_empty() && depth < 64 {
            let children: Map<String, Value> = node
                .children
                .iter()
                .map(|&c| {
                    let name = match &tree.nodes[c].kind {
                        NodeKind::Literal(name) => name.to_string(),
                        NodeKind::Argument(a) => a.name.to_string(),
                        NodeKind::Root => String::new(),
                    };
                    (name, node_value(tree, paths, c, depth))
                })
                .collect();
            out.insert("children".into(), Value::Object(children));
        }
        Value::Object(out)
    }
    fn node_value(
        tree: &CommandTree,
        paths: &[Option<Vec<String>>],
        n: usize,
        depth: usize,
    ) -> Value {
        node(tree, paths, n, depth + 1)
    }
}

/// Writes the command tree an operator gets, in the shape of vanilla's
#[test]
#[ignore = "starts an integrated server; set MELON_COMMANDS_DUMP"]
fn dump_command_tree() {
    use melon_net::play::game::GameEvent;

    let Ok(path) = std::env::var("MELON_COMMANDS_DUMP") else {
        return;
    };
    let settings = WorldSettings {
        name: "World".to_owned(),
        game_mode: singleplayer::WorldCreationMode::Creative,
        seed: "42".to_owned(),
        difficulty: singleplayer::Difficulty::Easy,
        allow_cheats: true,
        ..Default::default()
    };
    let mut world = TestWorld::open("commands", settings, 2, "Dumper");
    let mut tree = None;
    let mut take = |events: Vec<WorldEvent>| {
        for event in events {
            if let WorldEvent::Game(GameEvent::Commands(t)) = event {
                tree = Some(t);
            }
        }
    };
    take(std::mem::take(&mut world.joined));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < until {
        take(world.session.poll());
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let tree = tree.expect("a command tree");

    let paths = command_dump::paths(&tree);
    let dump = command_dump::node(&tree, &paths, tree.root, 0);
    std::fs::write(&path, serde_json::to_string_pretty(&dump).unwrap()).unwrap();
    println!("wrote {path}");
}

/// What kind of event `event` is, for the log.
fn event_kind(event: &WorldEvent) -> &'static str {
    match event {
        WorldEvent::ChunkLoaded(_) => "chunk",
        WorldEvent::ChunkUnloaded(..) => "unload",
        WorldEvent::LightUpdated { .. } => "light",
        WorldEvent::BiomesChanged(_) => "biomes",
        WorldEvent::Teleport(_) => "teleport",
        WorldEvent::Ping(_) => "ping",
        WorldEvent::PostEffects(_) => "post effects",
        WorldEvent::Movement(_) => "movement",
        WorldEvent::ServerChannels(_) => "channels",
        WorldEvent::Look(_) => "look",
        WorldEvent::ModPacket { .. } => "mod packet",
        WorldEvent::Game(_) => "game",
        WorldEvent::Reconfiguring => "reconfiguring",
        WorldEvent::Rejoined(..) => "rejoined",
    }
}

/// The respawn into dimension `id`, checked to be the nether's, and `level` set to it.
fn enter_nether(level: &mut melon_world::level::Level, session: &Session, id: i32, name: &str) {
    use melon_world::dimension::Height;
    println!("respawn into {name} ({id})");
    assert_eq!(name, "minecraft:the_nether");
    let dimension = session.info.dimension_types.get(id);
    assert_eq!(dimension.height, Height::NETHER);
    assert!(!dimension.has_skylight);
    level.set_dimension(&dimension);
}

/// A nether chunk, checked to be decoded by the nether's height, into `level`.
fn insert_nether_chunk(level: &mut melon_world::level::Level, chunk: melon_world::chunk::Chunk) {
    use melon_world::dimension::Height;
    assert_eq!(
        chunk.height,
        Height::NETHER,
        "decoded by the nether's height"
    );
    assert_eq!(chunk.sections.len(), 16);
    assert_eq!(chunk.biomes.sections.len(), 16);
    level.insert(chunk);
    assert_eq!(level.light_at(0, 100, 0).1, 0, "no sky light in the nether");
}

/// The biome at the nether's origin is one of the nether's.
fn assert_nether_biome(level: &melon_world::level::Level, session: &Session) {
    let biome = level.biome(0, 100, 0).expect("the chunk at the origin");
    let name = session.info.biomes.name(biome).unwrap_or("?").to_owned();
    println!("biome at the nether origin: {name}");
    assert!(
        [
            "nether_wastes",
            "soul_sand_valley",
            "crimson_forest",
            "warped_forest",
            "basalt_deltas"
        ]
        .iter()
        .any(|n| name.ends_with(n)),
        "{name}"
    );
}

/// Another dimension on a real server: a command sends the player to the
#[test]
#[ignore = "starts an integrated server"]
fn the_nether_comes_with_its_own_height() {
    use melon_net::play::game::GameEvent;
    use melon_world::dimension::Height;

    let settings = WorldSettings {
        seed: "42".to_owned(),
        allow_cheats: true,
        ..WorldSettings::default()
    };
    let mut world = TestWorld::open("nether", settings, 2, "Traveller");
    assert_eq!(
        world.session.info.dimension_types.get(0).height,
        Height::OVERWORLD
    );
    assert!(
        !world.session.info.biomes.is_empty(),
        "the biome registry arrives in the configuration phase"
    );
    let overworld = world.session.info.dimension_name.clone();
    assert_eq!(overworld, "minecraft:overworld");
    let Teleport {
        pos, yaw, pitch, ..
    } = world.spawn;

    let mut level = melon_world::level::Level::default();
    let mut op = false;
    for event in std::mem::take(&mut world.joined) {
        match event {
            WorldEvent::ChunkLoaded(chunk) => {
                assert_eq!(chunk.height, Height::OVERWORLD);
                level.insert(chunk);
            }
            WorldEvent::Game(GameEvent::PermissionLevel { level: 4, .. }) => op = true,
            _ => {}
        }
    }
    let session = &mut world.session;
    let started = std::time::Instant::now();
    let until = started + std::time::Duration::from_secs(90);
    let mut sent = false;
    let mut in_nether = false;
    let mut nether_chunks = 0;
    let mut teleported = false;
    while std::time::Instant::now() < until && (nether_chunks < 9 || !teleported) {
        if op && !sent {
            println!("asking for the nether");
            session.send_command("execute in minecraft:the_nether run tp @s 0 100 0");
            sent = true;
        }
        for event in session.poll() {
            match event {
                WorldEvent::Game(GameEvent::PermissionLevel { level: 4, .. }) => op = true,
                WorldEvent::Game(GameEvent::Respawn {
                    dimension_id,
                    dimension_name,
                    ..
                }) => {
                    enter_nether(&mut level, session, dimension_id, &dimension_name);
                    in_nether = true;
                }
                WorldEvent::ChunkLoaded(chunk) if in_nether => {
                    insert_nether_chunk(&mut level, chunk);
                    nether_chunks += 1;
                    println!(
                        "  nether chunk {nether_chunks} after {:.1}s",
                        started.elapsed().as_secs_f32()
                    );
                }
                WorldEvent::Teleport(t) if in_nether => {
                    assert_eq!((t.pos.0, t.pos.1, t.pos.2), (0.5, 100.0, 0.5));
                    println!("  teleport after {:.1}s", started.elapsed().as_secs_f32());
                    teleported = true;
                }
                other if in_nether => {
                    let kind = event_kind(&other);
                    println!("  {kind} after {:.1}s", started.elapsed().as_secs_f32());
                }
                _ => {}
            }
        }
        assert!(session.ended().is_none(), "kicked: {:?}", session.ended());
        if !in_nether {
            session.send_position(pos, yaw, pitch, true, false);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    println!(
        "loop over: sent {sent}, nether {in_nether}, chunks {nether_chunks}, teleported {teleported}"
    );
    assert!(sent, "the operator level never arrived");
    assert!(in_nether, "the server never sent us to the nether");
    assert!(
        nether_chunks >= 9,
        "only {nether_chunks} nether chunks decoded"
    );
    assert!(teleported, "no position in the nether");
    assert_eq!(level.world_height(), Height::NETHER);
    assert!(!level.has_skylight());
    assert!(level.chunk_count() >= 9);
    assert_nether_biome(&level, session);
}

/// Summoned mobs reach the client: each starter kind is tracked with its
#[test]
#[ignore = "starts an integrated server"]
fn summoned_mobs_are_tracked() {
    use melon_net::play::game::GameEvent;
    use melon_world::entity::kind::EntityKind;
    use melon_world::entity::tracker::Entities;

    let settings = WorldSettings {
        name: "World".to_owned(),
        game_mode: singleplayer::WorldCreationMode::Creative,
        seed: "42".to_owned(),
        difficulty: singleplayer::Difficulty::Easy,
        allow_cheats: true,
        ..Default::default()
    };
    let mut world = TestWorld::open("mobs", settings, 4, "Herder");
    let own = world.session.info.entity_id;
    let mut entities = Entities::default();
    let feed = |events: Vec<WorldEvent>, entities: &mut Entities| {
        for event in events {
            if let WorldEvent::Game(GameEvent::Entity(packet)) = event {
                entities.apply(packet, own);
            }
        }
    };
    feed(std::mem::take(&mut world.joined), &mut entities);
    let session = &mut world.session;
    let wait = |session: &mut Session,
                entities: &mut Entities,
                what: &str,
                done: &dyn Fn(&Entities) -> bool| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !done(entities) {
            assert!(std::time::Instant::now() < until, "{what} didn't happen");
            feed(session.poll(), entities);
            entities.tick(true);
            assert!(session.ended().is_none(), "{:?}", session.ended());
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    std::thread::sleep(std::time::Duration::from_secs(1));
    feed(session.poll(), &mut entities);

    let kinds = [
        ("pig", EntityKind::Pig),
        ("cow", EntityKind::Cow),
        ("sheep", EntityKind::Sheep),
        ("chicken", EntityKind::Chicken),
        ("creeper", EntityKind::Creeper),
        ("zombie", EntityKind::Zombie),
        ("skeleton", EntityKind::Skeleton),
        ("spider", EntityKind::Spider),
    ];
    for (i, (name, _)) in kinds.iter().enumerate() {
        session.send_command(&format!(
            "summon minecraft:{name} ~{} ~ ~3",
            i.wrapping_as::<i32>() * 2 - 8
        ));
    }
    wait(session, &mut entities, "all mobs tracked", &|e| {
        kinds
            .iter()
            .all(|(_, kind)| e.iter().any(|entity| entity.kind == *kind))
    });
    let spawn = world.spawn.pos;
    for (name, kind) in kinds {
        let near = entities.iter().filter(|e| e.kind == kind).any(|e| {
            let at = e.pos(1.0);
            (at.x - spawn.0).abs() < 16.0
                && (at.z - spawn.2).abs() < 16.0
                && (at.y - spawn.1).abs() < 4.0
        });
        assert!(near, "no {name} where it was summoned");
    }

    session.send_command("summon minecraft:zombie ~ ~ ~-3 {IsBaby:1b}");
    let babies = |e: &Entities| {
        e.iter()
            .filter(|z| z.kind == EntityKind::Zombie && z.appearance.flags.on(AppearanceFlag::Baby))
            .count()
    };
    wait(session, &mut entities, "a baby zombie", &|e| babies(e) > 0);

    session.send_command("kill @e[type=minecraft:pig]");
    wait(session, &mut entities, "the pig removed", &|e| {
        !e.iter().any(|entity| entity.kind == EntityKind::Pig)
    });
}

/// A creative world with entities tracked as the game does, for tests
struct MobWorld {
    world: TestWorld,
    entities: melon_world::entity::tracker::Entities,
    /// Every `ClientboundMoveVehicle`: where the server put the vehicle back.
    vehicle_resets: Vec<[f64; 3]>,
}

impl MobWorld {
    fn open(label: &str, username: &str) -> Self {
        let settings = WorldSettings {
            name: "World".to_owned(),
            game_mode: singleplayer::WorldCreationMode::Creative,
            seed: "42".to_owned(),
            difficulty: singleplayer::Difficulty::Easy,
            allow_cheats: true,
            ..Default::default()
        };
        let mut world = TestWorld::open(label, settings, 4, username);
        let joined = std::mem::take(&mut world.joined);
        let mut this = Self {
            world,
            entities: melon_world::entity::tracker::Entities::default(),
            vehicle_resets: Vec::new(),
        };
        this.feed(joined);
        std::thread::sleep(std::time::Duration::from_secs(1));
        this.wait("nothing", |_| true);
        this
    }

    fn feed(&mut self, events: Vec<WorldEvent>) {
        use melon_net::play::game::GameEvent;
        let own = self.world.session.info.entity_id;
        for event in events {
            match event {
                WorldEvent::Game(GameEvent::Entity(packet)) => self.entities.apply(packet, own),
                WorldEvent::Game(GameEvent::MoveVehicle { pos, .. }) => {
                    self.vehicle_resets.push(pos);
                }
                // Like the game: `ServerPlayer.startRiding` teleports the rider, and the server
                // drops vehicle moves until that is accepted.
                WorldEvent::Teleport(t) if !t.acked => {
                    self.world
                        .session
                        .send_accept_teleport(t.id, t.pos, t.yaw, t.pitch);
                }
                _ => {}
            }
        }
    }

    /// Polls and ticks until `done`, for at most 30 s.
    fn wait(&mut self, what: &str, done: impl Fn(&melon_world::entity::tracker::Entities) -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let events = self.world.session.poll();
            self.feed(events);
            self.entities.tick(true);
            assert!(
                self.world.session.ended().is_none(),
                "{:?}",
                self.world.session.ended()
            );
            if done(&self.entities) {
                return;
            }
            assert!(std::time::Instant::now() < until, "{what} didn't happen");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Summons a still `name` two blocks south and waits for it. Others
    fn summon(&mut self, name: &str, kind: melon_world::entity::kind::EntityKind) -> i32 {
        let before: std::collections::HashSet<i32> = self.entities.iter().map(|e| e.id).collect();
        self.world
            .session
            .send_command(&format!("summon minecraft:{name} ~ ~ ~2 {{NoAI:1b}}"));
        let find = |e: &melon_world::entity::tracker::Entities| {
            e.iter()
                .find(|m| m.kind == kind && !before.contains(&m.id))
                .map(|m| m.id)
        };
        self.wait(&format!("the {name} tracked"), |e| find(e).is_some());
        find(&self.entities).unwrap()
    }
}

/// An attack packet reaches the mob: a pig two blocks off, hit with a
#[test]
#[ignore = "starts an integrated server"]
fn an_attacked_pig_is_hurt() {
    use melon_world::entity::kind::EntityKind;

    let mut mobs = MobWorld::open("attack", "Hunter");
    let id = mobs.summon("pig", EntityKind::Pig);
    mobs.world.session.send_attack(id);
    mobs.wait("the pig hurt", |e| {
        e.get(id).is_some_and(|p| p.living_state(1.0).hurt)
    });
}

/// An interact packet reaches the mob: flint and steel on a creeper
#[test]
#[ignore = "starts an integrated server"]
fn flint_and_steel_lights_a_creeper() {
    use melon_world::entity::kind::EntityKind;
    use melon_world::player::hands::Hand;

    let mut mobs = MobWorld::open("interact", "Igniter");
    mobs.world
        .session
        .send_command("give @s minecraft:flint_and_steel");
    let id = mobs.summon("creeper", EntityKind::Creeper);
    assert!(
        !mobs
            .entities
            .get(id)
            .unwrap()
            .appearance
            .flags
            .on(AppearanceFlag::Ignited)
    );
    mobs.world
        .session
        .send_interact(id, Hand::Main, [0.0, 1.0, -0.3], false);
    mobs.wait("the creeper lit", |e| {
        e.get(id)
            .is_some_and(|c| c.appearance.flags.on(AppearanceFlag::Ignited))
    });
}

/// Leads reach the tracker: a lead used on a pig ties it to the player,
#[test]
#[ignore = "starts an integrated server"]
fn a_lead_ties_a_pig_to_the_player_and_lets_go() {
    use melon_world::entity::kind::EntityKind;
    use melon_world::player::hands::Hand;

    let mut mobs = MobWorld::open("lead", "Shepherd");
    let own = mobs.world.session.info.entity_id;
    mobs.world.session.send_command("give @s minecraft:lead");
    let id = mobs.summon("pig", EntityKind::Pig);
    assert_eq!(mobs.entities.get(id).unwrap().leash_holder, None);
    mobs.world
        .session
        .send_interact(id, Hand::Main, [0.0, 0.5, 0.0], false);
    mobs.wait("the pig tied", |e| {
        e.get(id).is_some_and(|p| p.leash_holder == Some(own))
    });
    mobs.world
        .session
        .send_interact(id, Hand::Main, [0.0, 0.5, 0.0], false);
    mobs.wait("the pig let go", |e| {
        e.get(id).is_some_and(|p| p.leash_holder != Some(own))
    });
}

/// Riding reaches the tracker: a click boards a boat and a minecart, the
#[test]
#[ignore = "starts an integrated server"]
fn a_click_boards_a_boat_and_sneaking_gets_off() {
    use melon_net::play::game::{InputKey, PlayerInput};
    use melon_world::entity::kind::EntityKind;
    use melon_world::entity::ride::Steering;
    use melon_world::player::hands::Hand;
    use pumpkin_data::item_stack::ItemStack;

    let mut mobs = MobWorld::open("ride", "Skipper");
    for (name, kind) in [
        ("oak_boat", EntityKind::Boat),
        ("minecart", EntityKind::Minecart),
    ] {
        let id = mobs.summon(name, kind);
        assert_eq!(mobs.entities.own_vehicle(), None);
        // Vanilla `boardingCooldown`: 60 ticks after leaving a vehicle before the next one.
        let ready = std::time::Instant::now() + std::time::Duration::from_millis(3_200);
        mobs.wait("the boarding cooldown", |_| {
            std::time::Instant::now() >= ready
        });
        mobs.world
            .session
            .send_interact(id, Hand::Main, [0.0, 0.2, 0.0], false);
        mobs.wait(&format!("the {name} boarded"), |e| {
            e.own_vehicle() == Some(id)
        });
        let vehicle = mobs.entities.get(id).unwrap();
        assert_eq!(vehicle.passengers.len(), 1);
        let seat = mobs.entities.own_seat().unwrap();
        let at = vehicle.tick_pos();
        assert!((seat.x - at.x).abs() < 1e-6 && (seat.z - at.z).abs() < 1e-6);
        assert!(seat.y > at.y - 0.6 && seat.y < at.y + 1.0, "{seat} {at}");
        let steering = mobs
            .entities
            .own_steering(ItemStack::EMPTY, ItemStack::EMPTY)
            .unwrap();
        assert_eq!(
            steering,
            if kind == EntityKind::Boat {
                Steering::Paddles
            } else {
                Steering::Carried
            }
        );
        mobs.world
            .session
            .send_player_input(PlayerInput::default().with(InputKey::Sneak, true));
        mobs.wait(&format!("off the {name}"), |e| e.own_vehicle().is_none());
        mobs.world.session.send_player_input(PlayerInput::default());
        mobs.world
            .session
            .send_command(&format!("kill @e[type=minecraft:{name}]"));
        mobs.wait(&format!("the {name} gone"), |e| e.get(id).is_none());
    }
}

/// The boat the player steers goes where its client says, within what
/// the server's checks allow: a short paddle is taken and seen by the
/// boat's watchers, a jump far off is put back with
/// `ClientboundMoveVehicle`, and the paddles rest once nobody rows.
#[test]
#[ignore = "starts an integrated server"]
fn a_steered_boat_follows_its_client_until_it_jumps() {
    use melon_net::play::game::{InputKey, PlayerInput};
    use melon_world::entity::kind::EntityKind;
    use melon_world::player::hands::Hand;

    let mut mobs = MobWorld::open("boat", "Rower");
    let id = mobs.summon("oak_boat", EntityKind::Boat);
    mobs.world
        .session
        .send_interact(id, Hand::Main, [0.0, 0.2, 0.0], false);
    mobs.wait("the boat boarded", |e| e.own_vehicle() == Some(id));
    // The server takes the boat's moves from the tick after boarding.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let at = mobs.entities.get(id).unwrap().tick_pos();
    let near = [at.x + 0.3, at.y + 0.5, at.z];
    mobs.world.session.send_paddle_boat(true, false);
    mobs.world.session.send_move_vehicle(near, 0.0, 0.0, false);
    mobs.wait("the boat followed", |e| {
        let boat = e.get(id).unwrap();
        (boat.tick_pos().x - near[0]).abs() < 1e-3 && boat.appearance.paddles == (true, false)
    });
    assert!(mobs.vehicle_resets.is_empty(), "{:?}", mobs.vehicle_resets);

    let far = [near[0] + 50.0, near[1], near[2]];
    mobs.world.session.send_move_vehicle(far, 0.0, 0.0, false);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while mobs.vehicle_resets.is_empty() {
        assert!(
            std::time::Instant::now() < until,
            "the jump wasn't put back"
        );
        mobs.wait("a tick", |_| true);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let back = mobs.vehicle_resets[0];
    assert!((back[0] - near[0]).abs() < 1e-3, "{back:?} {near:?}");

    mobs.world
        .session
        .send_player_input(PlayerInput::default().with(InputKey::Sneak, true));
    mobs.wait("off the boat, the paddles at rest", |e| {
        e.own_vehicle().is_none() && e.get(id).unwrap().appearance.paddles == (false, false)
    });
}

/// A creative world and the menu the server has open, kept the way the
struct MenuWorld {
    world: TestWorld,
    menu: Option<melon_world::inventory::OpenContainer>,
    /// Every entity the server added: id and `EntityType` id.
    added: Vec<(i32, i32)>,
    /// Every block change the server sent: position and state id.
    changed: Vec<([i32; 3], u16)>,
    carried: pumpkin_data::item_stack::ItemStack,
    /// The plugin channels the server registered.
    channels: Vec<String>,
}

impl MenuWorld {
    fn open(label: &str, username: &str) -> Self {
        let settings = WorldSettings {
            name: "World".to_owned(),
            game_mode: singleplayer::WorldCreationMode::Creative,
            seed: "42".to_owned(),
            difficulty: singleplayer::Difficulty::Easy,
            allow_cheats: true,
            ..Default::default()
        };
        let mut world = TestWorld::open(label, settings, 4, username);
        let joined = std::mem::take(&mut world.joined);
        let mut this = Self {
            world,
            menu: None,
            added: Vec::new(),
            changed: Vec::new(),
            carried: melon_world::inventory::empty(),
            channels: Vec::new(),
        };
        this.apply(joined);
        std::thread::sleep(std::time::Duration::from_secs(1));
        this.pump();
        this
    }

    fn apply(&mut self, events: Vec<WorldEvent>) {
        use melon_net::play::game::{EntityPacket, GameEvent};
        use melon_world::inventory::{ContainerKind, OpenContainer};
        for event in events {
            let event = match event {
                WorldEvent::Game(event) => event,
                WorldEvent::ServerChannels(channels) => {
                    self.channels.extend(channels);
                    continue;
                }
                _ => continue,
            };
            match event {
                GameEvent::Entity(EntityPacket::Add(add)) => self.added.push((add.id, add.kind)),
                GameEvent::BlocksChanged(changes) => self.changed.extend(changes),
                GameEvent::OpenScreen {
                    container,
                    window_type,
                    ..
                } => {
                    let kind = ContainerKind::from_window_type(window_type);
                    self.menu = Some(OpenContainer::new(container, kind, String::new()));
                }
                GameEvent::ContainerContent {
                    container,
                    state_id,
                    slots,
                    ..
                } => {
                    if let Some(menu) = self.menu.as_mut().filter(|m| m.id == container) {
                        menu.set_all(state_id, slots);
                    }
                }
                GameEvent::ContainerSlot {
                    container,
                    state_id,
                    slot,
                    item,
                } => {
                    if let Some(menu) = self.menu.as_mut().filter(|m| m.id == container) {
                        menu.set_slot(state_id, slot, item);
                    }
                }
                GameEvent::ContainerData {
                    container,
                    id,
                    value,
                } => {
                    if let Some(menu) = self.menu.as_mut().filter(|m| m.id == container) {
                        menu.set_data(id.wrapping_as::<usize>(), value);
                    }
                }
                GameEvent::MerchantOffers { container, offers } => {
                    if let Some(menu) = self.menu.as_mut().filter(|m| m.id == container) {
                        menu.set_offers(offers);
                    }
                }
                _ => {}
            }
        }
    }

    fn pump(&mut self) {
        let events = self.world.session.poll();
        self.apply(events);
        assert!(
            self.world.session.ended().is_none(),
            "{:?}",
            self.world.session.ended()
        );
    }

    /// Polls until `done`, for at most 30 s.
    fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            self.pump();
            if done(self) {
                return;
            }
            assert!(std::time::Instant::now() < until, "{what} didn't happen");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn menu(&self) -> &melon_world::inventory::OpenContainer {
        self.menu.as_ref().expect("a menu is open")
    }

    /// Gives hotbar slot `n` this item.
    fn give(&mut self, hotbar: i16, item: &'static pumpkin_data::item::Item, count: u8) {
        self.world.session.send_creative_slot(
            36 + hotbar,
            &pumpkin_data::item_stack::ItemStack::new(count, item),
        );
        std::thread::sleep(std::time::Duration::from_millis(300));
        self.pump();
    }

    /// Puts a block `~2 ~ ~` from the player and right-clicks it open.
    fn open_block(&mut self, block: &str, kind: melon_world::inventory::ContainerKind) {
        use melon_world::player::hands::Hand;
        self.world
            .session
            .send_command(&format!("setblock ~2 ~ ~ {block}"));
        std::thread::sleep(std::time::Duration::from_millis(500));
        let at = self.world.spawn.pos;
        let pos = [
            at.0.floor().saturating_as::<i32>() + 2,
            at.1.floor().saturating_as::<i32>(),
            at.2.floor().saturating_as::<i32>(),
        ];
        self.world
            .session
            .send_use_item_on(Hand::Main, pos, 1, [0.5, 1.0, 0.5], false, 1);
        self.wait(&format!("the {block} opened"), |w| {
            w.menu.as_ref().is_some_and(|m| {
                !(m.kind != kind
                    || m.slots.iter().all(|s| s.is_empty()) && m.slots.len() != kind.slot_count())
            })
        });
    }

    fn close(&mut self) {
        if let Some(menu) = self.menu.take() {
            self.world.session.send_container_close(menu.id);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        self.pump();
    }

    /// A click as the game sends it: predicted, then with what it changed.
    fn click(&mut self, slot: i16, button: i8, kind: melon_world::inventory::ClickType) {
        let menu = self.menu.as_mut().expect("a menu is open");
        let click = menu.click(
            slot,
            button,
            kind,
            melon_world::inventory::Clicker::default(),
            &mut self.carried,
        );
        let changed: Vec<_> = click
            .changed
            .iter()
            .map(|&i| (i, &*menu.slots[i.wrapping_as::<usize>()]))
            .collect();
        self.world.session.send_container_click(
            menu.id,
            menu.state_id,
            &click,
            &changed,
            &self.carried,
        );
    }

    /// Moves the stack in menu slot `from` to slot `to` (two clicks).
    fn move_stack(&mut self, from: i16, to: i16) {
        use melon_world::inventory::ClickType;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while self.menu().slots[from.wrapping_as::<usize>()].is_empty() {
            self.pump();
            if std::time::Instant::now() > until {
                let all: Vec<_> = self
                    .menu()
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_empty())
                    .map(|(i, s)| (i, s.item.registry_key))
                    .collect();
                panic!(
                    "slot {from} stays empty; kind {:?}, items {all:?}",
                    self.menu().kind
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.click(from, 0, ClickType::Pickup);
        self.click(to, 0, ClickType::Pickup);
        std::thread::sleep(std::time::Duration::from_millis(300));
        self.pump();
    }
}

/// The menus the server opens look the way the client lays them out: the
#[test]
#[ignore = "starts an integrated server"]
fn the_servers_menus_agree_with_the_clients() {
    use melon_world::inventory::{ClickType, ContainerKind, loom, stonecutting};
    use pumpkin_data::item::Item;

    let mut w = MenuWorld::open("menus", "Crafter");

    w.give(0, &Item::STONE, 8);
    w.open_block("minecraft:stonecutter", ContainerKind::Stonecutter);
    w.move_stack(29, 0);
    let input = w.menu().slots[0].clone();
    assert_eq!(input.item.registry_key, "stone", "the stone didn't arrive");
    let options = stonecutting::options(&input);
    assert!(options.len() > 3, "stone cuts into several things");
    for index in [0, options.len() - 1] {
        w.world
            .session
            .send_container_button(w.menu().id, index.wrapping_as::<i32>());
        let wanted = options[index].clone();
        w.wait(&format!("recipe {index} in the result slot"), |w| {
            w.menu().slots[1].item.id == wanted.item.id
        });
        assert_eq!(
            w.menu().slots[1].item_count,
            wanted.item_count,
            "recipe {index} gives another count than the client's list"
        );
    }
    w.close();

    w.give(1, &Item::RAW_IRON, 4);
    w.give(2, &Item::COAL, 4);
    w.open_block("minecraft:furnace", ContainerKind::Furnace);
    w.move_stack(31, 0);
    w.move_stack(32, 1);
    let held: Vec<_> = w.menu().slots[..3]
        .iter()
        .map(|s| (s.item.registry_key, s.item_count))
        .collect();
    assert!(
        !w.menu().slots[0].is_empty() && !w.menu().slots[1].is_empty(),
        "furnace slots {held:?}"
    );
    w.wait("the furnace lit", |w| w.menu().data(0) > 0);
    assert_eq!(w.menu().data(3), 200, "a furnace cooks for 200 ticks");
    w.close();

    w.give(3, &Item::WHITE_BANNER, 1);
    w.give(4, &Item::RED_DYE, 1);
    w.open_block("minecraft:loom", ContainerKind::Loom);
    w.move_stack(4 + 27 + 3, 0);
    w.move_stack(4 + 27 + 4, 1);
    let patterns = loom::selectable_patterns(&melon_world::inventory::empty());
    assert!(patterns.len() > 4);
    assert!(w.menu().slots[3].is_empty());
    w.world.session.send_container_button(w.menu().id, 0);
    w.wait("a banner in the result slot", |w| {
        !w.menu().slots[3].is_empty()
    });
    let _ = ClickType::Pickup;
    w.close();

    w.world
        .session
        .send_command("summon minecraft:villager ~ ~ ~3 {NoAI:1b,VillagerData:{profession:\"minecraft:farmer\",level:1,type:\"minecraft:plains\"}}");
    let villager = i32::from(pumpkin_data::entity::EntityType::VILLAGER.id);
    w.wait("the villager added", |w| {
        w.added.iter().any(|&(_, kind)| kind == villager)
    });
    let id = w
        .added
        .iter()
        .find(|&&(_, kind)| kind == villager)
        .unwrap()
        .0;
    w.world.session.send_interact(
        id,
        melon_world::player::hands::Hand::Main,
        [0.0, 1.0, 0.0],
        false,
    );
    w.wait("the trades open", |w| {
        w.menu
            .as_ref()
            .is_some_and(|m| m.kind == ContainerKind::Merchant && m.trades.is_some())
    });
    let trades = w.menu().trades.as_ref().unwrap();
    assert!(!trades.offers.is_empty(), "a farmer has something to sell");
    assert!(trades.offers.iter().all(|o| !o.result.is_empty()));
    assert!(trades.offers.iter().all(|o| !o.cost_a().is_empty()));
}

/// A block from a zip mod sits after the vanilla ids. Placing it must reach
#[test]
#[ignore = "starts an integrated server"]
fn a_zip_mod_block_can_be_placed() {
    use melon_world::player::hands::Hand;

    let block =
        pumpkin_data::extra::add_copy("melon_test:placed", &pumpkin_data::Block::IRON_BLOCK)
            .unwrap();
    let item = pumpkin_data::item::Item::from_id(block.item_id).unwrap();
    let mut w = MenuWorld::open("modblock", "Mason");
    w.give(0, item, 4);
    w.world
        .session
        .send_command("setblock ~2 ~ ~ minecraft:stone");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let at = w.world.spawn.pos;
    let target = [
        at.0.floor().saturating_as::<i32>() + 2,
        at.1.floor().saturating_as::<i32>(),
        at.2.floor().saturating_as::<i32>(),
    ];
    w.world
        .session
        .send_use_item_on(Hand::Main, target, 1, [0.5, 1.0, 0.5], false, 2);
    let state = block.default_state.id.as_u16();
    w.wait("the mod block placed", |w| {
        w.changed.iter().any(|&(_, id)| id == state)
    });
}

/// `melon:swap`: the stone a wall torch hangs on becomes dirt in one step,
/// and the torch stays.
#[test]
#[ignore = "starts an integrated server"]
fn a_swapped_block_keeps_what_hangs_on_it() {
    use melon_net::play::SWAP_CHANNEL;
    use melon_world::player::hands::Hand;
    use pumpkin_data::{Block, item::Item};

    let mut w = MenuWorld::open("swap", "Swapper");
    w.world.session.send_register(&[SWAP_CHANNEL]);
    w.wait("the server takes swaps", |w| {
        w.channels.iter().any(|c| c == SWAP_CHANNEL)
    });
    w.world
        .session
        .send_command("setblock ~2 ~ ~ minecraft:stone");
    let at = w.world.spawn.pos;
    let stone = [
        at.0.floor().saturating_as::<i32>() + 2,
        at.1.floor().saturating_as::<i32>(),
        at.2.floor().saturating_as::<i32>(),
    ];
    let torch = [stone[0] + 1, stone[1], stone[2]];
    w.wait("the stone stands", |w| {
        w.changed
            .iter()
            .any(|&(pos, id)| pos == stone && block_name(id) == "stone")
    });
    // Up against the stone's east face.
    w.give(0, &Item::TORCH, 4);
    std::thread::sleep(std::time::Duration::from_millis(300));
    w.world
        .session
        .send_use_item_on(Hand::Main, stone, 5, [1.0, 0.5, 0.5], false, 2);
    w.wait("the torch hangs on the stone", |w| {
        w.changed
            .iter()
            .any(|&(pos, id)| pos == torch && block_name(id) == "wall_torch")
    });

    w.give(0, &Item::DIRT, 4);
    std::thread::sleep(std::time::Duration::from_millis(300));
    w.pump();
    w.changed.clear();
    w.world
        .session
        .send_swap_block(Hand::Main, stone, 4, [0.0, 0.5, 0.5], false, 3);
    let dirt = Block::DIRT.default_state.id.as_u16();
    w.wait("the stone became dirt", |w| {
        w.changed.contains(&(stone, dirt))
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    w.pump();
    assert!(
        !w.changed.iter().any(|&(pos, _)| pos == torch),
        "the torch was touched: {:?}",
        w.changed
    );
}

fn block_name(state: u16) -> &'static str {
    pumpkin_data::BlockStateId::new(state)
        .map_or("", |id| pumpkin_data::Block::from_state_id(id).name)
}

/// A local port nothing listens on.
fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

/// World Options' LAN: published, a guest joins over TCP; unpublished, it is
/// sent off, while the host plays on over its pipe.
#[test]
#[ignore = "starts an integrated server and listens on a local port"]
fn a_published_world_takes_a_lan_guest_and_sends_it_off() {
    let mut world = TestWorld::open("integrated-lan", WorldSettings::default(), 2, "Host");
    let port = free_port();
    let server = world.server.as_mut().expect("the server runs");
    server
        .publish(server::Publish {
            port,
            online_mode: false,
            bedrock: None,
        })
        .expect("publishing should work");
    assert!(server.published().is_some());
    // The world is announced on the LAN as vanilla's `LanServerPinger` does.
    let detector = melon_net::lan::LanDetector::start().expect("joins the LAN group");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let heard = loop {
        if let Some(servers) = detector.take_dirty()
            && let Some(server) = servers
                .into_iter()
                .find(|s| s.address.ends_with(&format!(":{port}")))
        {
            break server;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the LAN broadcast was not heard"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert!(heard.motd.starts_with("Host - "), "{}", heard.motd);
    let guest = Identity::Offline {
        username: "Guest".to_owned(),
    };
    let mut session = melon_net::join_server(
        &format!("127.0.0.1:{port}"),
        &guest,
        &melon_net::ClientInfo::default(),
    )
    .expect("the guest should join over the LAN");
    let joined = session.poll();
    assert!(
        joined.iter().any(|e| matches!(e, WorldEvent::Teleport(_))),
        "the guest spawns"
    );

    assert!(world.server.as_mut().unwrap().unpublish());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while session.ended().is_none() && std::time::Instant::now() < deadline {
        let _ = session.poll();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(session.ended().is_some(), "the guest is sent off");
    // The host is still in.
    let _ = world.session.poll();
    assert!(world.session.ended().is_none());
}

/// `/transfer` on a real server sends the guest off to the address it names. The other world
/// turns them away: like vanilla's, an integrated server takes no transfers.
#[test]
#[ignore = "starts two integrated servers and listens on local ports"]
fn a_guest_is_transferred_but_no_world_takes_one() {
    use melon_net::join::{Left, Outcome, Remote, Target, join};
    let settings = || WorldSettings {
        allow_cheats: true,
        ..WorldSettings::default()
    };
    let mut lobby = TestWorld::open("transfer-lobby", settings(), 2, "Lobby");
    let mut game = TestWorld::open("transfer-game", settings(), 2, "Game");
    let [lobby_port, game_port] = [&mut lobby, &mut game].map(|world| {
        let port = free_port();
        let server = world.server.as_mut().unwrap();
        server
            .publish(server::Publish {
                port,
                online_mode: false,
                bedrock: None,
            })
            .expect("publishing should work");
        port
    });
    let guest = Identity::Offline {
        username: "Guest".to_owned(),
    };
    let join_as_guest = |target: Target| join(target, &guest, &melon_net::ClientInfo::default(), 2);
    let address = format!("127.0.0.1:{lobby_port}");
    let Ok(Outcome::Joined(mut joined)) =
        join_as_guest(Target::Remote(Remote::Server(address.clone())))
    else {
        panic!("the guest should join the first world");
    };

    lobby
        .session
        .send_command(&format!("transfer 127.0.0.1 {game_port} Guest"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let left = loop {
        let _ = joined.session.poll();
        let _ = lobby.session.poll();
        if let Some(left) = joined.take_end() {
            break left;
        }
        assert!(std::time::Instant::now() < deadline, "no transfer came");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let Left::Transferred(transfer) = left else {
        panic!("disconnected instead");
    };
    assert_eq!(transfer.from.address(), address);
    drop(joined);

    assert_eq!(transfer.request.host, "127.0.0.1");
    assert_eq!(transfer.request.port, i32::from(game_port));
    let plays_on = |world: &TestWorld| {
        let server = world.server.as_ref().expect("the integrated server");
        server
            .world("minecraft:overworld")
            .is_some_and(|w| w.get_player_by_name("Guest").is_some())
    };
    while plays_on(&lobby) {
        assert!(std::time::Instant::now() < deadline, "still on the first");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(join_as_guest(Target::Transfer(transfer)).is_err());
    assert!(!plays_on(&game));
}

/// The fork's mod host test module (`counter`, built by its
/// `tests/mod_fixture/build.sh`): it answers a `ping` on `counter:echo` with a
/// `pong` of the same fields. `None`, with a note, when it is not built.
fn echo_fixture() -> Option<(PathBuf, PathBuf)> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../Pumpkin-mod-zip/crates/pumpkin-wasm-host/tests/mod_fixture");
    let wasm = fixture.join("target/wasm32-wasip3/release/counter.wasm");
    let spec = fixture.join("data/counter/channels/echo.toml");
    if wasm.is_file() && spec.is_file() {
        Some((wasm, spec))
    } else {
        eprintln!(
            "skipped: no echo module at {} (run its build.sh)",
            wasm.display()
        );
        None
    }
}

/// A mod channel agreed on at login carries a packet to the server's module
/// and its answer back, typed on both ends.
#[test]
#[ignore = "starts an integrated server"]
fn a_mod_channel_packet_goes_to_the_server_module_and_back() {
    use pumpkin_mod::channel::{Field, Packet, Scalar, Value};

    let Some((wasm, spec)) = echo_fixture() else {
        return;
    };
    let mut world = TestWorld::open_with(
        "channels",
        WorldSettings::default(),
        2,
        "Echoer",
        |game_dir| {
            let source = game_dir.join("counter-src");
            std::fs::create_dir_all(source.join("modules/server")).unwrap();
            std::fs::create_dir_all(source.join("data/counter/channels")).unwrap();
            std::fs::write(
                source.join("melon-mod.toml"),
                "[mod]\nid = \"counter\"\nversion = \"0.1.0\"\nname = \"Counter\"\n\
                 side = \"server\"\napi = 2\npermissions = []\n\n\
                 [provides]\ndatapack = true\n\n\
                 [provides.modules]\nserver = [\"counter\"]\n\n\
                 [origin]\nai = \"none\"\nkind = \"original\"\n",
            )
            .unwrap();
            std::fs::copy(&wasm, source.join("modules/server/counter.wasm")).unwrap();
            std::fs::copy(&spec, source.join("data/counter/channels/echo.toml")).unwrap();
            std::fs::create_dir_all(game_dir.join("mods")).unwrap();
            pumpkin_mod::pack_dir(&source, &game_dir.join("mods/counter.zip"), &[])
                .expect("the echo mod packs");
        },
    );
    let session = &mut world.session;
    let agreed = session
        .mod_channels()
        .iter()
        .find(|c| c.agreed.name == "counter:echo")
        .expect("the login agreed on the echo channel")
        .agreed
        .clone();
    assert_eq!(agreed.owner, "counter");
    assert_eq!(agreed.features, ["loud"]);

    let fields = vec![
        Field {
            name: "text".to_owned(),
            value: Value::One(Scalar::Text("hello".to_owned())),
        },
        Field {
            name: "volume".to_owned(),
            value: Value::One(Scalar::Unsigned(7)),
        },
    ];
    let question = Packet {
        name: "ping".to_owned(),
        fields: fields.clone(),
    };
    session
        .send_mod_packet("counter:echo", &question)
        .expect("the ping fits the spec");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut answer = loop {
        let found = session.poll().into_iter().find_map(|event| match event {
            WorldEvent::ModPacket { channel, packet } if channel == "counter:echo" => Some(packet),
            _ => None,
        });
        if let Some(packet) = found {
            break packet;
        }
        assert!(session.ended().is_none(), "{:?}", session.ended());
        assert!(std::time::Instant::now() < until, "no pong arrived");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    answer.fields.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(
        answer,
        Packet {
            name: "pong".to_owned(),
            fields,
        }
    );
}

/// `IntegratedServer.tickServer`: a changed render distance reaches the server and the client
/// hears of it.
#[test]
#[ignore = "starts an integrated server"]
fn a_changed_render_distance_reaches_the_running_server() {
    use melon_net::play::game::GameEvent;
    use melon_world::level_settings::LevelSetting;

    let settings = WorldSettings {
        name: "World".to_owned(),
        seed: "42".to_owned(),
        ..WorldSettings::default()
    };
    let mut world = TestWorld::open("distances", settings, 4, "Watcher");
    assert_eq!(world.session.info.view_distance, 4);
    world.server.as_ref().unwrap().set_distances(6, 5, 2.0);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let (mut view, mut simulation) = (None, None);
    while (view, simulation) != (Some(6), Some(5)) {
        assert!(
            std::time::Instant::now() < until,
            "{view:?}, {simulation:?}"
        );
        for event in world.session.poll() {
            match event {
                WorldEvent::Game(GameEvent::Level(LevelSetting::ChunkRadius(r))) => view = Some(r),
                WorldEvent::Game(GameEvent::Level(LevelSetting::SimulationDistance(d))) => {
                    simulation = Some(d);
                }
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// `FireworkRocketItem.use` while gliding: the rocket comes attached to the
/// player (`DATA_ATTACHED_TO_TARGET`), so it boosts and is never drawn.
#[test]
#[ignore = "starts an integrated server"]
fn a_rocket_used_while_gliding_comes_attached() {
    use melon_net::play::game::PlayerCommand;
    use melon_world::entity::kind::EntityKind;
    use melon_world::player::hands::Hand;

    let mut mobs = MobWorld::open("rocket", "Glider");
    let own = mobs.world.session.info.entity_id;
    let (x, y, z) = mobs.world.spawn.pos;
    let session = &mobs.world.session;
    session.send_command("item replace entity @s armor.chest with minecraft:elytra");
    session.send_command("give @s minecraft:firework_rocket 4");
    session.send_command(&format!("tp @s {x} {} {z}", y + 40.0));
    mobs.wait("the rocket given", |_| true);
    std::thread::sleep(std::time::Duration::from_millis(500));
    mobs.wait("teleported", |_| true);
    let session = &mobs.world.session;
    session.send_position((x, y + 39.5, z), 0.0, 0.0, false, false);
    session.send_player_command(PlayerCommand::StartFallFlying);
    std::thread::sleep(std::time::Duration::from_millis(200));
    mobs.world.session.send_use_item(Hand::Main, 1, 0.0, 0.0);
    let attached = |r: &&melon_world::entity::tracker::ClientEntity| {
        r.kind == EntityKind::FireworkRocket && r.appearance.thing.attached_to == Some(own)
    };
    mobs.wait("a rocket attached to the player", |e| {
        e.iter().any(|r| attached(&r))
    });
    let rocket = mobs.entities.iter().find(attached).unwrap();
    assert!(!rocket.draws_at_sqr_distance(0.0, 1.0));
}
