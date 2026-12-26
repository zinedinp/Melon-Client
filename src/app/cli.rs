//! The game's command line. `--game` is accepted and ignored: the launcher passes it.

/// What the command line asks for.
pub enum Command {
    /// The game, with these options.
    Play(LaunchOptions),
    /// `--connect <address>`: join, print what the server sent, exit.
    Connect(String),
    /// `--packets <file>`.
    Packets(String),
    /// `--apis`: the graphics APIs of this build, one per line, for the
    /// launcher.
    Apis,
}

pub struct LaunchOptions {
    /// `--api vulkan|directx12|directx11|opengl` (DirectX on Windows): the
    /// graphics API; without it Vulkan, and the others where it doesn't come up.
    pub api: Option<melon_base::gfx::renderer2d::Api>,
    /// `--validation` (or `--vulkan-validation`): Vulkan's validation
    /// layers, Direct3D's debug layer, GL's debug output.
    pub validation: bool,
    /// The driver switches: `--gpu <index|name>`, `--vulkan-version 1.x`,
    /// `--gl-floor`, `--dx-floor`, `--occlusion`, `--disable <path,...>`,
    /// over the `MELON_*` variables.
    pub switches: melon_base::gfx::switches::Switches,
    /// `--vulkan-crash-diagnostic`: the SDK's crash diagnostic layer,
    /// dumping into `logs/crash-diagnostic`.
    pub crash_diagnostic: bool,
    /// `--join <address>`: connecting instead of the title screen.
    pub join: Option<String>,
    /// `--bench`: the benchmark instead of playing.
    pub bench: Option<crate::game::bench::BenchOptions>,
    /// `--mods-prepared`: the launcher extracted and built the zip mods;
    /// without it the game does before the title screen.
    pub mods_prepared: bool,
}

/// What `--api` takes, in this build or not: DirectX on Windows only.
const SELECTABLE: &[melon_base::gfx::renderer2d::Api] = &[
    melon_base::gfx::renderer2d::Api::Vulkan,
    #[cfg(windows)]
    melon_base::gfx::renderer2d::Api::DirectX12,
    #[cfg(windows)]
    melon_base::gfx::renderer2d::Api::DirectX11,
    melon_base::gfx::renderer2d::Api::OpenGl,
];

/// `api` as `--api` and `--apis` name it.
#[must_use]
pub const fn api_flag(api: melon_base::gfx::renderer2d::Api) -> &'static str {
    match api {
        melon_base::gfx::renderer2d::Api::Vulkan => "vulkan",
        melon_base::gfx::renderer2d::Api::DirectX12 => "directx12",
        melon_base::gfx::renderer2d::Api::DirectX11 => "directx11",
        melon_base::gfx::renderer2d::Api::OpenGl => "opengl",
    }
}

/// `--instance <name>`: the instance to play in, if given.
#[must_use]
pub fn instance(args: &[String]) -> Option<String> {
    let pos = args.iter().position(|a| a == "--instance")?;
    args.get(pos + 1).cloned()
}

/// Reads the command line. A flag missing its address is an error.
///
/// # Errors
///
/// When a flag misses its address or the address doesn't parse.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let value_of = |flag: &str| -> Result<Option<String>, String> {
        match args.iter().position(|a| a == flag) {
            None => Ok(None),
            Some(pos) => args
                .get(pos + 1)
                .cloned()
                .map(Some)
                .ok_or_else(|| format!("{flag} needs an address, e.g. {flag} 127.0.0.1:25565")),
        }
    };
    // Ahead of every check: the launcher asks with a `--connect` that lacks
    // its address, which clients without `--apis` stop at.
    if args.iter().any(|a| a == "--apis") {
        return Ok(Command::Apis);
    }
    if let Some(address) = value_of("--connect")? {
        return Ok(Command::Connect(address));
    }
    if let Some(file) = args.iter().position(|a| a == "--packets") {
        return args
            .get(file + 1)
            .cloned()
            .map(Command::Packets)
            .ok_or_else(|| "--packets needs a file".to_owned());
    }
    let api = match args.iter().position(|a| a == "--api") {
        None => None,
        Some(pos) => {
            let given = args.get(pos + 1).map_or("nothing", String::as_str);
            let api = SELECTABLE.iter().find(|&&api| api_flag(api) == given);
            Some(*api.ok_or_else(|| {
                let flags: Vec<_> = SELECTABLE.iter().map(|&api| api_flag(api)).collect();
                format!("--api needs one of {}, not {given}", flags.join(", "))
            })?)
        }
    };
    Ok(Command::Play(LaunchOptions {
        api,
        validation: args
            .iter()
            .any(|a| a == "--validation" || a == "--vulkan-validation"),
        switches: switches(args)?,
        crash_diagnostic: args.iter().any(|a| a == "--vulkan-crash-diagnostic"),
        join: value_of("--join")?,
        bench: bench_options(args)?,
        mods_prepared: args.iter().any(|a| a == "--mods-prepared"),
    }))
}

/// The driver switches the flags set, over the variables'.
fn switches(args: &[String]) -> Result<melon_base::gfx::switches::Switches, String> {
    use melon_base::gfx::switches::{Off, Switches};
    let mut switches = Switches::from_env();
    let mut flags = args.iter().enumerate();
    while let Some((at, flag)) = flags.next() {
        let value = || {
            args.get(at + 1)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--gpu" => switches.gpu = Some(value()?),
            "--vulkan-version" => {
                let version = value()?;
                if !melon_base::gfx::vulkan::api::is_version(&version) {
                    return Err(format!(
                        "--vulkan-version needs a version like 1.0, not {version}"
                    ));
                }
                switches.vulkan = Some(version);
            }
            "--gl-floor" => switches.gl_floor = true,
            "--dx-floor" => switches.dx_floor = true,
            "--occlusion" => switches.occlusion = true,
            "--disable" => {
                for name in value()?.split(',') {
                    let off = Off::parse(name).ok_or_else(|| {
                        let names: Vec<_> = Off::ALL.iter().map(|o| o.name()).collect();
                        format!("--disable takes {}, not {name}", names.join(", "))
                    })?;
                    if !switches.is_off(off) {
                        switches.off.push(off);
                    }
                }
            }
            _ => continue,
        }
        if !matches!(flag.as_str(), "--gl-floor" | "--dx-floor" | "--occlusion") {
            flags.next();
        }
    }
    Ok(switches)
}

/// `--bench` and the flags that go with it.
fn bench_options(args: &[String]) -> Result<Option<crate::game::bench::BenchOptions>, String> {
    if !args.iter().any(|a| a == "--bench") {
        return Ok(None);
    }
    let value_of = |flag: &str| -> Result<Option<&String>, String> {
        match args.iter().position(|a| a == flag) {
            None => Ok(None),
            Some(pos) => args
                .get(pos + 1)
                .map(Some)
                .ok_or_else(|| format!("{flag} needs a value")),
        }
    };
    let fps_cap = match value_of("--fps-cap")? {
        None => None,
        Some(value) => Some(
            value
                .parse::<u32>()
                .ok()
                .filter(|&fps| fps > 0)
                .ok_or_else(|| format!("--fps-cap needs a number above 0, not {value}"))?,
        ),
    };
    let render_distance = match value_of("--render-distance")? {
        None => None,
        Some(value) => Some(
            value
                .parse::<u8>()
                .ok()
                .filter(|chunks| (2..=32).contains(chunks))
                .ok_or_else(|| format!("--render-distance needs 2 to 32, not {value}"))?,
        ),
    };
    Ok(Some(crate::game::bench::BenchOptions {
        render_distance,
        label: value_of("--label")?
            .cloned()
            .unwrap_or_else(|| "bench".to_owned()),
        fps_cap,
        compare: value_of("--compare")?.map(std::path::PathBuf::from),
        scene: match value_of("--scene")? {
            None => crate::game::bench::Scene::Calm,
            Some(name) => crate::game::bench::Scene::parse(name)
                .ok_or_else(|| format!("--scene needs calm or active, not {name}"))?,
        },
        out: value_of("--out")?.map(std::path::PathBuf::from),
        hdr: match value_of("--hdr")? {
            None => None,
            Some(name) => Some(crate::game::bench::HdrRun {
                output: <melon_settings::options::HdrOutput as melon_core::cycle::Cycle>::ALL
                    .iter()
                    .copied()
                    .find(|o| o.id() == name)
                    .ok_or_else(|| format!("--hdr needs sdr, auto, display_p3, hdr10, scrgb, hlg, bt2020_linear or freesync2, not {name}"))?,
                mode: match value_of("--hdr-mode")?.map(String::as_str) {
                    None | Some("light") => melon_settings::options::HdrMode::Light,
                    Some("full") => melon_settings::options::HdrMode::Full,
                    Some(other) => return Err(format!("--hdr-mode needs light or full, not {other}")),
                },
            }),
        },
        oit: match value_of("--oit")?.map(String::as_str) {
            None => None,
            Some("on") => Some(true),
            Some("off") => Some(false),
            Some(other) => return Err(format!("--oit needs on or off, not {other}")),
        },
        hold: match value_of("--hold")? {
            None => None,
            Some(name) => Some(crate::game::bench::Phase::parse_holdable(name).ok_or_else(
                || format!("--hold needs crowd, rise, turn, fly, sound or idle, not {name}"),
            )?),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn reads_the_flags() {
        let Ok(Command::Play(options)) = parse(&args(&["melon", "--join", "a:1"])) else {
            panic!("expected Play");
        };
        assert_eq!(options.join.as_deref(), Some("a:1"));
        assert!(!options.validation);
        assert_eq!(options.api, None);
        let Ok(Command::Play(gl)) = parse(&args(&["melon", "--api", "opengl"])) else {
            panic!("expected Play");
        };
        assert_eq!(gl.api, Some(melon_base::gfx::renderer2d::Api::OpenGl));
        for (flag, here) in [
            ("vulkan", true),
            ("directx12", cfg!(windows)),
            ("directx11", cfg!(windows)),
            ("opengl", true),
        ] {
            match parse(&args(&["melon", "--api", flag])) {
                Ok(Command::Play(on)) => assert_eq!(on.api.map(api_flag), here.then_some(flag)),
                Ok(_) => panic!("expected Play"),
                Err(_) => assert!(!here, "{flag}"),
            }
        }
        assert!(matches!(
            parse(&args(&["melon", "--apis", "--connect"])),
            Ok(Command::Apis)
        ));
        assert!(parse(&args(&["melon", "--api", "metal"])).is_err());
        assert!(matches!(
            parse(&args(&["melon", "--connect", "b"])),
            Ok(Command::Connect(a)) if a == "b"
        ));
        assert!(parse(&args(&["melon", "--join"])).is_err());
    }

    #[test]
    fn reads_the_driver_switches() {
        use melon_base::gfx::switches::Off;
        let Ok(Command::Play(options)) = parse(&args(&[
            "melon",
            "--gpu",
            "1",
            "--gl-floor",
            "--dx-floor",
            "--disable",
            "multi-draw,expand",
            "--vulkan-version",
            "1.0",
            "--disable",
            "expand",
            "--validation",
        ])) else {
            panic!("expected Play");
        };
        let switches = options.switches;
        assert_eq!(switches.gpu.as_deref(), Some("1"));
        assert_eq!(switches.vulkan.as_deref(), Some("1.0"));
        assert!(switches.gl_floor && switches.dx_floor && options.validation);
        assert!(switches.is_off(Off::MultiDraw) && switches.is_off(Off::Expand));
        assert_eq!(
            switches.off.iter().filter(|&&o| o == Off::Expand).count(),
            1
        );
        assert!(parse(&args(&["melon", "--disable", "compute"])).is_err());
        assert!(parse(&args(&["melon", "--vulkan-version", "one"])).is_err());
        assert!(parse(&args(&["melon", "--gpu"])).is_err());
    }

    #[test]
    fn reads_the_bench_flags() {
        let Ok(Command::Play(options)) = parse(&args(&[
            "melon",
            "--bench",
            "--label",
            "base",
            "--fps-cap",
            "144",
        ])) else {
            panic!("expected Play");
        };
        let bench = options.bench.expect("bench");
        assert_eq!(bench.label, "base");
        assert_eq!(bench.fps_cap, Some(144));
        assert!(bench.compare.is_none());
        assert!(parse(&args(&["melon", "--bench", "--fps-cap", "x"])).is_err());
        assert!(bench.hold.is_none());
        assert!(bench.render_distance.is_none());
        assert!(bench.hdr.is_none());
        let Ok(Command::Play(hdr)) = parse(&args(&[
            "melon",
            "--bench",
            "--hdr",
            "hdr10",
            "--hdr-mode",
            "full",
        ])) else {
            panic!("expected Play");
        };
        let run = hdr.bench.and_then(|b| b.hdr).expect("hdr");
        assert_eq!(
            (run.output, run.mode),
            (
                melon_settings::options::HdrOutput::Hdr10,
                melon_settings::options::HdrMode::Full
            )
        );
        assert!(parse(&args(&["melon", "--bench", "--hdr", "dolby"])).is_err());
        assert!(
            parse(&args(&[
                "melon",
                "--bench",
                "--hdr",
                "hdr10",
                "--hdr-mode",
                "x"
            ]))
            .is_err()
        );
        let Ok(Command::Play(near)) =
            parse(&args(&["melon", "--bench", "--render-distance", "10"]))
        else {
            panic!("expected Play");
        };
        assert_eq!(near.bench.and_then(|b| b.render_distance), Some(10));
        assert!(parse(&args(&["melon", "--bench", "--render-distance", "40"])).is_err());
        let Ok(Command::Play(held)) = parse(&args(&["melon", "--bench", "--hold", "turn"])) else {
            panic!("expected Play");
        };
        assert_eq!(
            held.bench.and_then(|b| b.hold),
            Some(crate::game::bench::Phase::Turn)
        );
        assert!(parse(&args(&["melon", "--bench", "--hold", "load"])).is_err());
        let Ok(Command::Play(off)) = parse(&args(&["melon", "--bench", "--oit", "off"])) else {
            panic!("expected Play");
        };
        assert_eq!(off.bench.and_then(|b| b.oit), Some(false));
        assert!(parse(&args(&["melon", "--bench", "--oit", "maybe"])).is_err());
        let Ok(Command::Play(plain)) = parse(&args(&["melon", "--game"])) else {
            panic!("expected Play");
        };
        assert!(plain.bench.is_none());
    }
}
