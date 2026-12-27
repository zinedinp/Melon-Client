use super::*;
use crate::flags::{Flag, Flags};
use crate::input::InputToggle;

/// Vanilla's defaults with `pairs` set.
fn toggled<T: Flag>(pairs: &[(T, bool)]) -> Flags<T> {
    let mut flags = Flags::default();
    for &(flag, on) in pairs {
        flags.set(flag, on);
    }
    flags
}

#[test]
fn reads_back_what_it_writes() {
    let config = Config {
        toggles: toggled(&[
            (Toggle::SmoothLighting, false),
            (Toggle::CutoutLeaves, false),
            (Toggle::Vignette, false),
            (Toggle::HideLightningFlash, true),
            (Toggle::Fullscreen, true),
            (Toggle::Vsync, false),
            (Toggle::PauseOnLostFocus, false),
            (Toggle::ShowSubtitles, true),
            (Toggle::DirectionalAudio, true),
            (Toggle::BobView, false),
            (Toggle::HighContrastBlockOutline, true),
            (Toggle::HideSplashTexts, true),
            (Toggle::DarkMojangStudiosBackground, true),
            (Toggle::NarratorHotkey, false),
            (Toggle::RotateWithMinecart, true),
            (Toggle::EntityShadows, false),
            (Toggle::ChatSigning, true),
            (Toggle::InGameNotification, true),
            (Toggle::OperatorItemsTab, true),
        ]),
        lang: Language::from_code("de_de").unwrap_or(Language::EnUs),
        fov: 95,
        render_distance: 20,
        simulation_distance: 8,
        cull: CullSettings {
            frustum: true,
            occlusion: false,
            entity_distance: 2.25,
        },
        graphics_preset: GraphicsPreset::Custom,
        chunk_builder: ChunkBuilder::Nearby,
        biome_blend: 5,
        clouds: CloudStatus::Fast,
        cloud_range: 32,
        weather_radius: 5,
        fog_start: 4,
        screen_effect_scale: 0.5,
        fov_effect_scale: 0.25,
        damage_tilt_strength: 0.5,
        darkness_effect_scale: 0.25,
        menu_blur: 8,
        panorama_speed: 0.3,
        glint_speed: 0.1,
        glint_strength: 0.2,
        gui_scale: 3,
        debug_gui_scale: 2,
        present_mode: PresentMode::Mailbox,
        anti_aliasing: AntiAliasing::Fxaa,
        anti_aliasing_level: AntiAliasingLevel::X8,
        hdr: sample_hdr(),
        max_fps: 60,
        inactivity_fps_limit: InactivityFpsLimit::Minimized,
        gamma: 1.0,
        chat: ChatSettings {
            toggles: toggled(&[(ChatToggle::Colors, false), (ChatToggle::SaveDrafts, true)]),
            visibility: ChatVisibility::System,
            opacity: 0.25,
            delay: 1.5,
            ..ChatSettings::default()
        },
        sound_volumes: {
            let mut volumes = Volumes::default();
            volumes.set(SoundSource::Master, 0.5);
            volumes.set(SoundSource::Records, 0.0);
            volumes.set(SoundSource::Ui, 0.25);
            volumes
        },
        sound_device: "Built-in \"Audio\"".to_owned(),
        speaker_layout: SpeakerLayout::Surround51,
        shader_pack: ShaderPackSettings {
            pack: Some("Pack v2.zip".into()),
            aperture: true,
        },
        music_frequency: MusicFrequency::Constant,
        music_toast: MusicToast::PauseAndToast,
        toasts: ToastSetting::All,
        notification_display_time: 2.5,
        tutorial_step: TutorialStep::PunchTree,
        joined_first_server: true,
        share_presence: PresenceSharing::Limited,
        input: sample_input(),
        model_parts: {
            let mut parts = ShownParts::default();
            parts.set(PlayerModelPart::Cape, false);
            parts.set(PlayerModelPart::RightPantsLeg, false);
            parts
        },
        main_hand: Arm::Left,
        attack_indicator: AttackIndicator::Hotbar,
        particles: ParticleStatus::Decreased,
        resource_packs: vec!["vanilla".to_owned(), "file/Faithful 32x.zip".to_owned()],
        incompatible_resource_packs: vec!["file/Old \"Pack\"".to_owned()],
    };
    assert_eq!(Config::parse(&config.serialize()), config);
}

fn sample_hdr() -> HdrSettings {
    HdrSettings {
        output: HdrOutput::Hdr10,
        mode: HdrMode::Full,
        depth: OutputDepth::Float16,
        peak: 1400,
        paper_white: 240,
        ui_brightness: 90,
        gamut: Gamut::Expanded,
        tone_map: ToneMapping::Hgig,
        expansion: Expansion::Strong,
        metadata: false,
        gains: LightGroups {
            sky: 300,
            celestial: 500,
            block: 250,
            glow: 100,
            particles: 125,
        },
        screenshots: ScreenshotFiles {
            hdr_png: false,
            sdr_png: true,
            exr: true,
        },
    }
}

fn sample_input() -> InputSettings {
    InputSettings {
        toggles: toggled(&[
            (InputToggle::InvertY, true),
            (InputToggle::ToggleCrouch, true),
            (InputToggle::ToggleSprint, true),
            (InputToggle::AutoJump, true),
        ]),
        sensitivity: 0.75,
        sprint_window: 3,
        binds: {
            let mut binds = crate::input::KeyBinds::default();
            binds.set(Action::Forward, InputBind::parse("key.keyboard.up"));
            binds
        },
        pad: crate::input::pad::PadSettings::default(),
    }
}

#[test]
fn sound_volumes_use_vanillas_keys() {
    let config =
        Config::parse("soundCategory_music:0.3\nsoundCategory_record:9\nsoundCategory_bogus:0.1\n");
    assert_eq!(config.sound_volumes.get(SoundSource::Music), 0.3);
    assert_eq!(config.sound_volumes.get(SoundSource::Records), 1.0);
    assert_eq!(config.sound_volumes.get(SoundSource::Master), 1.0);
    let text = Config::default().serialize();
    assert!(text.contains("soundCategory_master:1.0\n"));
    assert!(text.contains("soundCategory_record:1.0\n"));
}

#[test]
fn an_unlocked_render_distance_goes_past_32_in_any_order() {
    let unlocked = Config::parse("renderDistance:100\nmelon.unlockRenderDistance:true\n");
    assert_eq!(unlocked.render_distance, 100);
    let widest = Config::parse("renderDistance:200\nmelon.unlockRenderDistance:true\n");
    assert_eq!(widest.render_distance, 128);
    assert_eq!(Config::parse("renderDistance:100\n").render_distance, 32);
}

#[test]
fn the_unlock_lets_the_clouds_past_128_and_locking_takes_them_back() {
    let unlocked = Config::parse("cloudRange:200\nmelon.unlockRenderDistance:true\n");
    assert_eq!(unlocked.cloud_range, 200);
    let widest = Config::parse("melon.unlockRenderDistance:true\ncloudRange:999\n");
    assert_eq!(widest.cloud_range, 256);
    assert_eq!(Config::parse("cloudRange:200\n").cloud_range, 128);
    let mut locked = unlocked;
    locked.toggles.flip(Toggle::UnlockRenderDistance);
    locked.clamp_render_distance();
    assert_eq!(locked.cloud_range, 128);
}

#[test]
fn reads_vanillas_encoding_and_clamps() {
    let config = Config::parse(
        "fov:1.0\nrenderDistance:99\nentityDistanceScaling:0.1\nchatOpacity:7\nchatVisibility:2\nbogus\n",
    );
    assert_eq!(config.fov, 110);
    assert_eq!(config.render_distance, 32);
    assert_eq!(Config::parse("simulationDistance:2").simulation_distance, 5);
    assert_eq!(Config::parse("").simulation_distance, 12);
    assert_eq!(config.cull.entity_distance, 0.5);
    assert_eq!(config.chat.opacity, 1.0);
    assert_eq!(config.chat.visibility, ChatVisibility::Hidden);
    assert_eq!(Config::parse("fov:0.0").fov, 70);
    assert_eq!(Config::parse("").render_distance, 12);
    assert_eq!(Config::parse("").chat.height_unfocused, 0.4375);
    assert_eq!(Config::parse("maxFps:1000").framerate_limit(), None);
    assert_eq!(Config::parse("maxFps:3").framerate_limit(), Some(10));
    assert!(Config::parse("").toggles.on(Toggle::Vsync));
    assert_eq!(Config::parse("").present_mode, PresentMode::Auto);
    assert_eq!(Config::parse("").hdr, HdrSettings::default());
    assert_eq!(Config::parse("").hdr.output, HdrOutput::Sdr);
    assert_eq!(Config::parse("hdrPeak:99999").hdr.peak, 10_000);
    assert_eq!(Config::parse("hdrOutput:bogus").hdr.output, HdrOutput::Sdr);
    assert_eq!(
        Config::parse("presentMode:mailbox").present_mode,
        PresentMode::Mailbox
    );
    assert_eq!(
        Config::parse("presentMode:bogus").present_mode,
        PresentMode::Auto
    );
    assert_eq!(Config::parse("").gamma, GAMMA_DEFAULT);
    assert_eq!(Config::parse("gamma:0").gamma, 0.0);
    assert_eq!(Config::parse("gamma:2").gamma, 1.0);
    assert_eq!(Config::parse("gamma:0.5").gamma, 0.5);
    assert_eq!(
        Config::parse("").input.sensitivity,
        input::SENSITIVITY_DEFAULT
    );
    assert_eq!(
        Config::parse("mouseSensitivity:0.25").input.sensitivity,
        0.25
    );
    assert!(
        Config::parse("invertYMouse:true")
            .input
            .toggles
            .on(InputToggle::InvertY)
    );
    assert_eq!(Config::parse("sprintWindow:99").input.sprint_window, 10);
    assert_eq!(
        Config::parse("key_key.forward:key.keyboard.up")
            .input
            .binds
            .get(Action::Forward)
            .name(),
        "key.keyboard.up"
    );
    assert_eq!(
        Config::parse("").input.binds.get(Action::Attack).name(),
        "key.mouse.left"
    );
    assert!(Config::parse("").toggles.on(Toggle::SmoothLighting));
    assert!(!Config::parse("ao:false").toggles.on(Toggle::SmoothLighting));
    assert_eq!(Config::parse("").graphics_preset, GraphicsPreset::Fancy);
    assert_eq!(
        Config::parse("graphicsPreset:\"fast\"").graphics_preset,
        GraphicsPreset::Fast
    );
    assert_eq!(
        Config::parse("graphicsPreset:bogus").graphics_preset,
        GraphicsPreset::Fancy
    );
    assert_eq!(Config::parse("").chunk_builder, ChunkBuilder::None);
    assert_eq!(
        Config::parse("prioritizeChunkUpdates:1").chunk_builder,
        ChunkBuilder::PlayerAffected
    );
    assert_eq!(
        Config::parse("prioritizeChunkUpdates:5").chunk_builder,
        ChunkBuilder::Nearby
    );
    assert_eq!(
        Config::parse("prioritizeChunkUpdates:-1").chunk_builder,
        ChunkBuilder::Nearby
    );
}

#[test]
fn presets_set_vanillas_values() {
    let mut config = Config::default();
    GraphicsPreset::Fast.apply(&mut config);
    assert_eq!(
        (
            config.render_distance,
            config.chunk_builder,
            config.simulation_distance,
            config.toggles.on(Toggle::SmoothLighting),
            config.cull.entity_distance
        ),
        (8, ChunkBuilder::None, 6, false, 0.75)
    );
    assert_eq!(config.biome_blend, 1);
    assert_eq!(config.clouds, CloudStatus::Fast);
    assert_eq!(config.cloud_range, 32);
    assert_eq!(config.weather_radius, 5);
    assert!(!config.toggles.on(Toggle::EntityShadows));
    assert!(!config.toggles.on(Toggle::ImprovedFog));
    assert!(!config.toggles.on(Toggle::ImprovedTransparency));
    GraphicsPreset::Fancy.apply(&mut config);
    assert!(config.toggles.on(Toggle::ImprovedFog));
    assert!(!config.toggles.on(Toggle::ImprovedTransparency));
    GraphicsPreset::Fabulous.apply(&mut config);
    assert!(config.toggles.on(Toggle::ImprovedFog));
    assert!(config.toggles.on(Toggle::ImprovedTransparency));
    assert_eq!(
        (
            config.render_distance,
            config.chunk_builder,
            config.toggles.on(Toggle::SmoothLighting),
            config.cull.entity_distance
        ),
        (32, ChunkBuilder::PlayerAffected, true, 1.25)
    );
    assert_eq!(config.biome_blend, 2);
    assert_eq!(config.clouds, CloudStatus::Fancy);
    assert_eq!(config.cloud_range, 128);
    assert_eq!(config.weather_radius, 10);
    assert!(config.toggles.on(Toggle::EntityShadows));
    // No preset turns the order-independent transparency on, or off again.
    for preset in [
        GraphicsPreset::Fast,
        GraphicsPreset::Fancy,
        GraphicsPreset::Fabulous,
    ] {
        preset.apply(&mut config);
        assert!(!config.toggles.on(Toggle::Oit), "{preset:?}");
    }
    config.toggles.set(Toggle::Oit, true);
    GraphicsPreset::Fabulous.apply(&mut config);
    assert!(
        config.toggles.on(Toggle::Oit),
        "a preset leaves it as it was"
    );
    config.toggles.set(Toggle::Oit, false);
    let before = config.clone();
    GraphicsPreset::Custom.apply(&mut config);
    assert_eq!(config, before);
}

/// `Options.improvedFog` and `improvedTransparency` under vanilla's keys:
/// on and off by default (`OptionInstance.createBoolean`'s defaults).
#[test]
fn the_improved_options_read_and_write() {
    let defaults = Config::parse("");
    assert!(defaults.toggles.on(Toggle::ImprovedFog));
    assert!(!defaults.toggles.on(Toggle::ImprovedTransparency));
    let config = Config::parse("improvedFog:false\nimprovedTransparency:true");
    assert!(!config.toggles.on(Toggle::ImprovedFog));
    assert!(config.toggles.on(Toggle::ImprovedTransparency));
    let text = config.serialize();
    assert!(text.contains("improvedFog:false\n"));
    assert!(text.contains("improvedTransparency:true\n"));
    assert_eq!(Config::parse(&text), config);
}

/// Melon's own order-independent transparency: off by default, kept
/// under its own key.
#[test]
fn the_oit_option_reads_and_writes() {
    assert!(!Config::parse("").toggles.on(Toggle::Oit));
    let config = Config::parse("melon.oit:true");
    assert!(config.toggles.on(Toggle::Oit));
    assert!(config.serialize().contains("melon.oit:true\n"));
}

#[test]
fn the_screen_options_read_and_write() {
    let config = Config::parse(
        "biomeBlendRadius:9\nvignette:false\nscreenEffectScale:0.25\nfovEffectScale:0",
    );
    assert_eq!(config.biome_blend, 7);
    assert!(!config.toggles.on(Toggle::Vignette));
    assert_eq!(config.screen_effect_scale, 0.25);
    assert_eq!(config.fov_effect_scale, 0.0);
    let defaults = Config::parse("");
    assert_eq!(defaults.biome_blend, 2);
    assert!(defaults.toggles.on(Toggle::Vignette));
    assert_eq!(defaults.screen_effect_scale, 1.0);
    let text = config.serialize();
    assert!(text.contains("biomeBlendRadius:7\n"));
    let clouds = Config::parse("renderClouds:\"fast\"\ncloudRange:40\nweatherRadius:4");
    assert_eq!(clouds.clouds, melon_world::clouds::CloudStatus::Fast);
    assert_eq!(clouds.cloud_range, 40);
    assert_eq!(clouds.weather_radius, 4);
    assert!(text.contains("vignette:false\n"));
}

#[test]
fn melon_toast_and_chat_defaults() {
    let config = Config::default();
    assert!(!config.toggles.on(Toggle::ChatSigning));
    assert_eq!(config.toasts, ToastSetting::Restricted);
    assert_eq!(config.tutorial_step, TutorialStep::Movement);
    assert!(!config.joined_first_server);
    let parsed = Config::parse(
        "melon.chatSigning:true
melon.toasts:off
tutorialStep:none
joinedFirstServer:true
",
    );
    assert!(parsed.joined_first_server);
    assert!(parsed.toggles.on(Toggle::ChatSigning));
    assert_eq!(parsed.toasts, ToastSetting::Off);
    assert_eq!(parsed.tutorial_step, TutorialStep::None);
}

#[test]
fn anti_aliasing_is_off_until_asked_for_and_ignores_what_it_doesnt_know() {
    let read = |text| {
        let config = Config::parse(text);
        (config.anti_aliasing, config.anti_aliasing_level)
    };
    assert_eq!(read(""), (AntiAliasing::Off, AntiAliasingLevel::X4));
    assert_eq!(
        read("antiAliasing:fxaa\nantiAliasingLevel:8"),
        (AntiAliasing::Fxaa, AntiAliasingLevel::X8)
    );
    assert_eq!(
        read("antiAliasing:bogus\nantiAliasingLevel:3"),
        (AntiAliasing::Off, AntiAliasingLevel::X4)
    );
}

#[test]
fn an_anti_aliasing_level_steps_and_clamps_within_its_methods_levels() {
    use AntiAliasingLevel::{X2, X4, X8, X16};
    let levels = AntiAliasing::Fxaa.levels();
    assert_eq!(levels, [X2, X4, X8]);
    assert_eq!(X2.next_of(levels), X4);
    assert_eq!(X8.next_of(levels), X2, "round to the first");
    assert_eq!(X16.next_of(levels), X2);
    assert_eq!(X16.within(levels), X8, "the highest below");
    assert_eq!(X4.within(levels), X4);
    assert_eq!(X2.within(&[X4, X8]), X4, "the lowest there is");
    assert_eq!(X4.next_of(&[]), X4);
    assert_eq!(X4.within(&[]), X4);
    assert!(AntiAliasing::Off.levels().is_empty());
    assert_eq!(AntiAliasing::Ssaa.levels(), [X2, X4, X8, X16]);
    assert_eq!(X16.next_of(AntiAliasing::Ssaa.levels()), X2);
    assert_eq!(AntiAliasing::from_id("ssaa"), AntiAliasing::Ssaa);
    assert_eq!(AntiAliasing::from_id("taa"), AntiAliasing::Taa);
    assert_eq!(AntiAliasing::from_id("msaa"), AntiAliasing::Msaa);
    assert_eq!(AntiAliasing::Msaa.levels(), [X2, X4, X8]);
    assert_eq!(X16.within(AntiAliasing::Msaa.levels()), X8);
    assert_eq!(X16.within(AntiAliasing::Taa.levels()), X8);
}
