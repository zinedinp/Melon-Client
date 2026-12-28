//! The game client. The launcher is the separate `melon-launcher` binary.

use melon::app::{self, cli};
use melon_assets::assets::Assets;
use melon_assets::i18n::languages::Language;
use melon_assets::text::Format;
use melon_net::join::{Joined, Left};
use melon_settings::options::Config;
use miraculix::cast::Cast;
use std::fmt::Write as _;
use std::sync::Arc;

/// Counts the heap by side, the game's and its integrated server's, for F3.
#[global_allocator]
static HEAP: melon_base::heap::SideCounting = melon_base::heap::SideCounting;

fn main() -> anyhow::Result<()> {
    melon_base::platform::tune_malloc();
    melon_base::platform::drop_cargo_stack();
    melon_base::gfx::vulkan::loader::driver_defaults();
    melon_base::platform::name_main_thread();
    // The frame is drawn here: ahead of the meshers and the server's generation.
    melon_base::platform::raise_frame_thread_priority();
    // The CPU's vector unit, probed once: every SIMD kernel runs on it.
    melon_core::math::simd::init();
    let args: Vec<String> = std::env::args().collect();
    let command = cli::parse(&args).unwrap_or_else(|message| {
        eprintln!("{message}");
        std::process::exit(1);
    });
    if let cli::Command::Apis = command {
        for &api in melon::render::ActiveRenderer::APIS {
            println!("{}", cli::api_flag(api));
        }
        return Ok(());
    }
    if let Err(e) = run_game(command) {
        melon_base::diagnose::fatal(&e);
        return Err(e);
    }
    // A lost device or a failed start ended the game: the launcher then shows why.
    if melon_base::diagnose::failed() {
        std::process::exit(1);
    }
    Ok(())
}

fn run_game(command: cli::Command) -> anyhow::Result<()> {
    if let cli::Command::Packets(file) = &command {
        return melon_net::play::debug::replay(std::path::Path::new(file));
    }
    let mut assets = Assets::discover()?;
    let args: Vec<String> = std::env::args().collect();
    let instance = cli::instance(&std::env::args().collect::<Vec<_>>())
        .unwrap_or_else(|| melon_core::instances::MELON.to_owned());
    assets = assets.with_instance(&instance)?;
    melon_core::instances::ensure_dirs(assets.game_dir());
    melon_net::login::write_reports_to(assets.game_dir());
    let logs = melon_core::instances::logs_dir(assets.game_dir());
    if let Err(e) = melon_base::util::log::to_file(&logs) {
        melon_base::warn!("no log file in {}: {e}", logs.display());
    }
    melon_base::util::log::log_panics();
    let _probe = start_probe(&args, &assets);

    let options = match command {
        cli::Command::Connect(address) => {
            connect(&address, &assets);
            return Ok(());
        }
        cli::Command::Packets(_) | cli::Command::Apis => unreachable!("handled above"),
        cli::Command::Play(options) => options,
    };
    melon_base::gfx::switches::set(options.switches.clone());
    if options.crash_diagnostic {
        melon_base::gfx::vulkan::instance::crash_diagnostic_to(&logs.join("crash-diagnostic"));
    }

    let mut config = Config::load(assets.game_dir());
    if let Some(language) = std::env::var("MELON_LANG")
        .ok()
        .and_then(|code| Language::from_code(&code))
    {
        config.lang = language;
    }
    // `Minecraft.services()`: the keys that vouch for chat sessions, fetched early.
    melon_net::services::prefetch();
    app::run(options, assets, config)
}

/// `--connect`: joins a server and logs what it sent, no GUI.
fn connect(address: &str, assets: &Assets) {
    use melon_assets::assets::packs::server as packs;
    use melon_net::join::{self, Outcome, Remote, Target};
    let identity = Arc::new(melon_net::Identity::saved(assets.launcher_dir()));
    let config = Config::load(assets.game_dir());
    let client = melon_net::ClientInfo::from_config(&config);
    packs::begin(
        assets.game_dir(),
        None,
        packs::Policy::Enabled,
        packs::User {
            name: identity.username().to_owned(),
            uuid: identity.uuid(),
        },
    );
    let answer_packs = || {
        while let Some(action) = packs::poll() {
            match action {
                packs::Action::Prompt(prompt) => {
                    println!(
                        "Server resource pack requested (required: {})",
                        prompt.required
                    );
                    // No server list here to note the policy in.
                    let _ = packs::answer_prompt(true);
                }
                packs::Action::Reload => {
                    let loaded = packs::active_packs();
                    println!("Server resource packs loaded: {}", loaded.len());
                    packs::reload_finished(true);
                }
                packs::Action::Disconnect(reason) => println!("Disconnect: {reason}"),
            }
        }
    };
    let lang = melon_assets::i18n::Lang::load(assets, config.lang);
    let mut command = std::env::var("MELON_CONNECT_COMMAND").ok();
    let mut target = Target::Remote(Remote::Server(address.to_owned()));
    for _ in 0..MAX_CONNECTIONS {
        let joining = {
            let identity = Arc::clone(&identity);
            let client = client.clone();
            let distance = config.simulation_distance;
            std::thread::spawn(move || join::join(target, &identity, &client, distance))
        };
        while !joining.is_finished() {
            answer_packs();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let left = match joining.join().expect("join thread") {
            Ok(Outcome::Joined(mut joined)) => {
                println!(
                    "Connected as {}: {:#?}",
                    identity.username(),
                    joined.session.info
                );
                listen(&mut joined, &mut command, &answer_packs, &lang)
            }
            Ok(Outcome::Transferred(transfer)) => Some(Left::Transferred(transfer)),
            Err(e) => {
                eprintln!("Connection failed: {e:#}");
                std::process::exit(1);
            }
        };
        match left {
            Some(Left::Transferred(transfer)) => {
                let request = &transfer.request;
                println!("Transferred to {}:{}", request.host, request.port);
                packs::transfer();
                target = Target::Transfer(transfer);
            }
            Some(Left::Disconnected(details)) => {
                println!("Connection ended: {}", details.reason.plain_text());
                return;
            }
            None => return,
        }
    }
    println!("Stopped after {MAX_CONNECTIONS} connections");
}

/// How many servers `--connect` follows transfers to before it stops.
const MAX_CONNECTIONS: usize = 8;

/// `--connect` in the world: logs what comes for `MELON_CONNECT_SECS` seconds and sends
/// `command` once; how the connection ended, if it did before.
fn listen(
    joined: &mut Joined,
    command: &mut Option<String>,
    answer_packs: &impl Fn(),
    lang: &melon_assets::i18n::Lang,
) -> Option<Left> {
    let seconds = std::env::var("MELON_CONNECT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let command_at = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < until {
        answer_packs();
        for event in joined.session.poll() {
            log_event(&event, lang);
        }
        if std::time::Instant::now() >= command_at
            && let Some(command) = command.take()
        {
            println!("Sending /{command}");
            joined.session.send_command(&command);
        }
        if let Some(left) = joined.take_end() {
            return Some(left);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    None
}

fn log_event(event: &melon_net::WorldEvent, lang: &melon_assets::i18n::Lang) {
    use melon_net::play::chat::ChatEvent;
    use melon_net::play::game::GameEvent;
    use melon_net::play::game::scores::ScorePacket;
    use melon_world::scoreboard::{ScoreUpdate, TeamAction};
    let item = |slot: String, stack: &pumpkin_data::item_stack::ItemStack| {
        if stack.is_empty() {
            return;
        }
        let name = melon_gui::hud::item_slot::styled_hover_name(lang, stack);
        let components: Vec<String> = stack
            .patch
            .iter()
            .map(|(id, data)| match data {
                Some(_) => format!("{id:?}"),
                None => format!("-{id:?}"),
            })
            .collect();
        println!(
            "  {slot}: {} x{} \"{}\" [{}]",
            stack.item.registry_key,
            stack.item_count,
            name.to_plain(),
            components.join(", ")
        );
    };
    let text = |component: &melon_protocol::component::Component| {
        styled(&melon_gui::text::StyledText::from_component(
            component, lang,
        ))
    };
    match event {
        melon_net::WorldEvent::Game(GameEvent::Chat(ChatEvent::ActionBar(component))) => {
            println!("Actionbar: {}", text(component));
        }
        melon_net::WorldEvent::Game(GameEvent::Chat(ChatEvent::System {
            content,
            overlay: true,
        })) => println!("Actionbar: {}", text(content)),
        melon_net::WorldEvent::Game(GameEvent::Scores(ScorePacket::TabList { header, footer })) => {
            println!("Tab header: {}\nTab footer: {}", text(header), text(footer));
        }
        melon_net::WorldEvent::Game(GameEvent::Scores(ScorePacket::Scoreboard(update))) => {
            match update {
                ScoreUpdate::SetObjective {
                    name, objective, ..
                } => println!("Objective {name}: {}", text(&objective.display_name)),
                ScoreUpdate::SetScore {
                    holder,
                    objective,
                    score,
                } => println!(
                    "Score {objective}/{holder} = {}{}",
                    score.value,
                    score
                        .display
                        .as_ref()
                        .map_or_default(|d| format!(" as {}", text(d)))
                ),
                ScoreUpdate::Team {
                    name,
                    action: TeamAction::Add { look, .. } | TeamAction::Change(look),
                } => println!(
                    "Team {name}: prefix {} suffix {}",
                    text(&look.prefix),
                    text(&look.suffix)
                ),
                _ => {}
            }
        }
        melon_net::WorldEvent::Reconfiguring => println!("Server: back to configuration"),
        melon_net::WorldEvent::Rejoined(info, events) => {
            println!("New world: {info:#?}");
            for event in events {
                log_event(event, lang);
            }
        }
        melon_net::WorldEvent::Teleport(teleport) => println!("Spawn: {teleport:?}"),
        melon_net::WorldEvent::ChunkLoaded(chunk) => println!("Chunk ({}, {})", chunk.x, chunk.z),
        melon_net::WorldEvent::Game(GameEvent::ContainerContent {
            container, slots, ..
        }) => {
            println!("Contents of container {container}:");
            for (i, stack) in slots.iter().enumerate() {
                item(format!("Slot {i}"), stack);
            }
        }
        melon_net::WorldEvent::Game(GameEvent::ContainerSlot {
            container,
            slot,
            item: stack,
            ..
        }) => item(format!("Container {container} Slot {slot}"), stack),
        _ => {}
    }
}

/// A styled text as its runs.
fn styled(text: &melon_gui::text::StyledText) -> String {
    text.spans.iter().fold(String::new(), |mut out, span| {
        let style = &span.style;
        let mut marks = Vec::new();
        if let Some([r, g, b]) = style.color {
            let byte = |c: f32| (c * 255.0).round().saturating_as::<u8>();
            marks.push(format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)));
        }
        for (format, mark) in [
            (Format::Bold, "bold"),
            (Format::Italic, "italic"),
            (Format::Underlined, "underlined"),
            (Format::Strikethrough, "strikethrough"),
            (Format::Obfuscated, "obfuscated"),
        ] {
            if style.formats.on(format) {
                marks.push(mark.to_owned());
            }
        }
        if let Some(font) = &style.font {
            marks.push(format!("font {font}"));
        }
        let _ = write!(out, "«{}»{{{}}}", span.text, marks.join(" "));
        out
    })
}

/// Starts the tester when asked to; the report is written when the guard drops.
fn start_probe(args: &[String], assets: &Assets) -> Option<ProbeGuard> {
    if !args.iter().any(|a| a == "--probe") && std::env::var_os("MELON_PROBE").is_none() {
        return None;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = melon_core::instances::logs_dir(assets.game_dir()).join(format!("probe-{stamp}.md"));
    eprintln!("Tester on: report in {}", path.display());
    melon_core::probe::enable(path);
    Some(ProbeGuard)
}

struct ProbeGuard;

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        melon_core::probe::write_report();
        if let Some(path) = melon_core::probe::report_path() {
            eprintln!("Tester: report in {}", path.display());
        }
    }
}
