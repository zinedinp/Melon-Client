//! The format's standard uniforms from a frame's world, as its
//! documentation defines them, and the pack's own (`uniform.*` /
//! `variable.*` in `shaders.properties`) on top.
//!
//! Spaces: `gbufferModelView` takes player space (the world relative to
//! the eye) to view space, with the view bobbing and the nausea warp in
//! it; `gbufferProjection` is GL's perspective (near 0.05, Melon's far).
//! `far` is the render distance in blocks (a quarter of that far).

use std::f32::consts::TAU;

use glam::{DVec3, Mat4, Vec3, Vec4};
use melon_shaderpack::expr::{self, Env, Expr};
use melon_shaderpack::ir::CustomUniform;
use melon_world::projection::{WORLD_Z_NEAR, world_projection};
use rustc_hash::FxHashMap;

use super::prelude::{FrameBlock, HAND_DEPTH};
use super::shadow::ShadowCamera;
use super::uniforms::Value;
use crate::PlayerState;
use crate::WorldDraw;
use miraculix::cast::Cast;

/// The unit of the packs' half-lives (`eyeBrightnessHalflife`,
/// `wetnessHalflife`), in seconds: Iris's `SmoothedFloat` counts tenths
/// of a second.
const HALF_LIFE_UNIT: f32 = 0.1;

/// The pack's projection for a field of view of `fov_y_degrees`.
pub(crate) fn projection(fov_y_degrees: f32, aspect: f32, far: f32) -> Mat4 {
    glam::camera::rh::proj::opengl::perspective(
        fov_y_degrees.to_radians(),
        aspect,
        WORLD_Z_NEAR,
        far,
    )
}

/// `value` moved toward `target` with half-lives in [`HALF_LIFE_UNIT`]s, over `dt`
/// seconds: `up` while it rises, `down` while it falls.
fn ease(value: f32, target: f32, (up, down): (f32, f32), dt: f32) -> f32 {
    let half_life = if target > value { up } else { down };
    if half_life <= 0.0 {
        return target;
    }
    let keep = 0.5f32.powf(dt / HALF_LIFE_UNIT / half_life);
    target + (value - target) * keep
}

/// `SkyRenderer.renderEndFlash`: the flash 100 blocks up its turn, in
/// player space.
fn end_flash(x_angle: f32, y_angle: f32) -> Vec4 {
    Mat4::from_rotation_y((180.0 - y_angle).to_radians())
        * Mat4::from_rotation_x((-90.0 - x_angle).to_radians())
        * Vec4::new(0.0, 100.0, 0.0, 0.0)
}

/// What carries from frame to frame: the last frame's matrices and
/// camera, the smoothed values, and the custom uniforms' `smooth` state.
#[derive(Debug)]
pub(crate) struct History {
    model_view: Mat4,
    projection: Mat4,
    camera: DVec3,
    eye_light: [f32; 2],
    wetness: f32,
    smooth: Vec<f64>,
    random: u32,
    first: bool,
}

impl Default for History {
    fn default() -> Self {
        Self {
            model_view: Mat4::IDENTITY,
            projection: Mat4::IDENTITY,
            camera: DVec3::ZERO,
            eye_light: [0.0; 2],
            wetness: 0.0,
            smooth: Vec::new(),
            random: 0x2545_F491,
            first: true,
        }
    }
}

/// The half-lives the pack sets, in ticks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HalfLives {
    pub eye_brightness: f32,
    pub wetness: f32,
    pub dryness: f32,
}

/// A frame's standard uniforms by name, and Melon's frame block for the
/// preludes.
pub(crate) fn standard(
    world: &WorldDraw,
    (aspect, sun_path_rotation, shadow): (f32, f32, &ShadowCamera),
    (history, half): (&mut History, HalfLives),
    dt: f32,
) -> (FxHashMap<&'static str, Value>, FrameBlock) {
    let mut rotation = world.view;
    rotation.w_axis = Vec4::W;
    let model_view = world.bob * world.distortion * rotation;
    let projection = projection(world.fov_y_degrees, aspect, world.far);
    let block = frame_block(world, aspect, (projection, shadow.projection));
    if history.first {
        history.model_view = model_view;
        history.projection = projection;
        history.camera = world.eye;
        history.first = false;
    }
    let pack = &world.pack;
    let eye_light = [
        f32::from(pack.eye_light[0]) * 16.0,
        f32::from(pack.eye_light[1]) * 16.0,
    ];
    let eye_half = (half.eye_brightness, half.eye_brightness);
    history.eye_light = [
        ease(history.eye_light[0], eye_light[0], eye_half, dt),
        ease(history.eye_light[1], eye_light[1], eye_half, dt),
    ];
    history.wetness = ease(history.wetness, pack.rain, (half.wetness, half.dryness), dt);

    let mut v: FxHashMap<&'static str, Value> = FxHashMap::default();
    matrices(&mut v, (model_view, projection), shadow, history);
    camera(&mut v, world, history);
    sky(&mut v, pack, model_view, sun_path_rotation);
    v.insert("far", Value::Float(world.far / 4.0));
    distant_horizons(&mut v, world.far, (projection, history.projection));
    v.insert("wetness", Value::Float(history.wetness));
    v.insert(
        "eyeBrightness",
        Value::IVec2([
            eye_light[0].saturating_as::<i32>(),
            eye_light[1].saturating_as::<i32>(),
        ]),
    );
    v.insert(
        "eyeBrightnessSmooth",
        Value::IVec2([
            // Truncated, as Iris's `(int)`.
            history.eye_light[0].saturating_as::<i32>(),
            history.eye_light[1].saturating_as::<i32>(),
        ]),
    );
    surroundings(&mut v, world, model_view);
    player(&mut v, &pack.player);
    v.insert("lightningBoltPosition", lightning(pack.lightning));

    history.model_view = model_view;
    history.projection = projection;
    history.camera = world.eye;
    (v, block)
}

/// Melon's frame block: the world's and the hand's projections, the fog,
/// the shadow's projection.
fn frame_block(world: &WorldDraw, aspect: f32, (projection, shadow): (Mat4, Mat4)) -> FrameBlock {
    let hand_projection = self::projection(world.hand_fov_y_degrees, aspect, world.far);
    FrameBlock::new(
        (
            world_projection(world.fov_y_degrees, aspect, world.far),
            projection,
        ),
        (
            world_projection(world.hand_fov_y_degrees, aspect, world.far),
            hand_projection,
        ),
        [
            world.fog.color[0],
            world.fog.color[1],
            world.fog.color[2],
            1.0,
        ],
        {
            let (start, end) = (world.fog.environmental_start, world.fog.environmental_end);
            [0.0, start, end, 1.0 / (end - start).max(1e-3)]
        },
        shadow,
    )
}

/// `f64`s as a `vec3`.
fn dvec3(x: DVec3) -> Value {
    Value::Vec3([
        x.x.nearest_as::<f32>(),
        x.y.nearest_as::<f32>(),
        x.z.nearest_as::<f32>(),
    ])
}

/// `f64`s as an `ivec3`.
fn ivec3(x: DVec3) -> Value {
    Value::IVec3([
        x.x.saturating_as::<i32>(),
        x.y.saturating_as::<i32>(),
        x.z.saturating_as::<i32>(),
    ])
}

/// The world's, the shadow's and last frame's matrices.
fn matrices(
    v: &mut FxHashMap<&'static str, Value>,
    (model_view, projection): (Mat4, Mat4),
    shadow: &ShadowCamera,
    history: &History,
) {
    v.insert("gbufferModelView", Value::Mat4(model_view));
    v.insert("gbufferModelViewInverse", Value::Mat4(model_view.inverse()));
    v.insert("gbufferProjection", Value::Mat4(projection));
    v.insert(
        "gbufferProjectionInverse",
        Value::Mat4(projection.inverse()),
    );
    v.insert("shadowModelView", Value::Mat4(shadow.model_view));
    v.insert(
        "shadowModelViewInverse",
        Value::Mat4(shadow.model_view.inverse()),
    );
    v.insert("shadowProjection", Value::Mat4(shadow.projection));
    v.insert(
        "shadowProjectionInverse",
        Value::Mat4(shadow.projection.inverse()),
    );
    v.insert("gbufferPreviousModelView", Value::Mat4(history.model_view));
    v.insert("gbufferPreviousProjection", Value::Mat4(history.projection));
}

/// Iris's `dh*` without Distant Horizons (`DHCompat`): its planes at
/// 0.01, its distance the render distance in chunks, its projection the
/// world's.
fn distant_horizons(
    v: &mut FxHashMap<&'static str, Value>,
    far: f32,
    (projection, previous): (Mat4, Mat4),
) {
    v.insert("dhNearPlane", Value::Float(0.01));
    v.insert("dhFarPlane", Value::Float(0.01));
    // `depthFar` is four times the render distance in blocks.
    let chunks = (far / 64.0).round().saturating_as::<i32>();
    v.insert("dhRenderDistance", Value::Int(chunks));
    v.insert("dhProjection", Value::Mat4(projection));
    v.insert("dhProjectionInverse", Value::Mat4(projection.inverse()));
    v.insert("dhPreviousProjection", Value::Mat4(previous));
}

/// Where the camera and the eye are, and were last frame.
fn camera(v: &mut FxHashMap<&'static str, Value>, world: &WorldDraw, history: &History) {
    let camera = world.eye;
    let int = camera.floor();
    v.insert("cameraPosition", dvec3(camera));
    v.insert("previousCameraPosition", dvec3(history.camera));
    v.insert("cameraPositionInt", ivec3(int));
    v.insert("cameraPositionFract", dvec3(camera - int));
    let previous_int = history.camera.floor();
    v.insert("previousCameraPositionInt", ivec3(previous_int));
    v.insert(
        "previousCameraPositionFract",
        dvec3(history.camera - previous_int),
    );
    v.insert("eyeAltitude", Value::Float(camera.y.nearest_as::<f32>()));
    v.insert("near", Value::Float(WORLD_Z_NEAR));
    let pack = &world.pack;
    v.insert("eyePosition", dvec3(pack.eye));
    v.insert("relativeEyePosition", dvec3(camera - pack.eye));
}

/// The sun, the moon, the time and the weather.
fn sky(
    v: &mut FxHashMap<&'static str, Value>,
    pack: &crate::PackWorld,
    model_view: Mat4,
    sun_path_rotation: f32,
) {
    let vec3 = |x: Vec3| Value::Vec3(x.to_array());
    // The sun 100 blocks up the sky's turn.
    let sky = super::shadow::sky(pack.sun_angle, sun_path_rotation);
    let sun = (model_view * sky * Vec4::new(0.0, 100.0, 0.0, 0.0)).truncate();
    let up = (model_view * Vec4::new(0.0, 100.0, 0.0, 0.0)).truncate();
    let sun_angle = (pack.sun_angle / TAU + 0.25).rem_euclid(1.0);
    let day = sun_angle < 0.5;
    let shadow_angle = if day { sun_angle } else { sun_angle - 0.5 };
    v.insert("sunPosition", vec3(sun));
    v.insert("moonPosition", vec3(-sun));
    v.insert("shadowLightPosition", vec3(if day { sun } else { -sun }));
    v.insert("upPosition", vec3(up));
    v.insert("sunAngle", Value::Float(sun_angle));
    v.insert("shadowAngle", Value::Float(shadow_angle));
    v.insert("worldTime", Value::Int(pack.world_time));
    v.insert("worldDay", Value::Int(pack.world_day));
    v.insert("moonPhase", Value::Int(pack.moon_phase));
    v.insert("rainStrength", Value::Float(pack.rain));
    v.insert("thunderStrength", Value::Float(pack.thunder));
    v.insert("skyColor", Value::Vec3(pack.sky_color));
    v.insert("cloudHeight", Value::Float(pack.cloud_height));
}

/// The fog, the effects on the view, the screen, and the level and biome
/// around the player.
fn surroundings(v: &mut FxHashMap<&'static str, Value>, world: &WorldDraw, model_view: Mat4) {
    let pack = &world.pack;
    v.insert("isEyeInWater", Value::Int(pack.eye_in));
    v.insert(
        "fogColor",
        Value::Vec3([world.fog.color[0], world.fog.color[1], world.fog.color[2]]),
    );
    v.insert("fogStart", Value::Float(world.fog.environmental_start));
    v.insert("fogEnd", Value::Float(world.fog.environmental_end));
    // A full-screen pass's `gl_Fog` (the translator's `FOG_UNIFORMS`).
    v.insert(
        "_m_fogColor",
        Value::Vec3([world.fog.color[0], world.fog.color[1], world.fog.color[2]]),
    );
    v.insert("_m_fogStart", Value::Float(world.fog.environmental_start));
    v.insert("_m_fogEnd", Value::Float(world.fog.environmental_end));
    // GL_LINEAR.
    v.insert("fogMode", Value::Int(9729));
    v.insert("nightVision", Value::Float(pack.night_vision));
    v.insert("blindness", Value::Float(pack.blindness));
    v.insert("darknessFactor", Value::Float(pack.darkness));
    v.insert("darknessLightFactor", Value::Float(pack.darkness_light));
    v.insert("endFlashIntensity", Value::Float(pack.end_flash));
    let [x_angle, y_angle] = pack.end_flash_angles;
    let flash = end_flash(x_angle, y_angle);
    v.insert(
        "endFlashPosition",
        Value::Vec3((model_view * flash).truncate().to_array()),
    );
    v.insert("screenBrightness", Value::Float(pack.screen_brightness));
    v.insert("hideGUI", Value::Int(i32::from(pack.hide_gui)));
    v.insert("handDepth", Value::Float(HAND_DEPTH));
    v.insert("playerLookVector", Value::Vec3(pack.look.to_array()));
    v.insert("bedrockLevel", Value::Int(pack.bedrock_level));
    v.insert("heightLimit", Value::Int(pack.height_limit));
    v.insert("logicalHeightLimit", Value::Int(pack.height_limit));
    v.insert("biome", Value::Int(pack.biome.id));
    v.insert("biome_precipitation", Value::Int(pack.biome.precipitation));
    v.insert("biome_category", Value::Int(pack.biome.category));
    v.insert("temperature", Value::Float(pack.biome.temperature));
    v.insert("rainfall", Value::Float(pack.biome.rainfall));
}

// The custom uniforms, parsed once, each with where its calls' state
/// starts in [`History`]'s (`smooth` keeps one per call).
pub(crate) struct Customs {
    list: Vec<(CustomUniform, Option<Expr>, usize)>,
}

impl Customs {
    pub(super) fn new(list: &[CustomUniform]) -> Self {
        let mut calls = 0;
        Self {
            list: list
                .iter()
                .map(|u| {
                    let expr = expr::parse(&u.expression)
                        .inspect_err(|e| {
                            melon_base::warn!("Shader pack: {} {}: {e:#}", u.ty, u.name);
                        })
                        .ok();
                    let first = calls;
                    calls += expr.as_ref().map_or(0, Expr::calls);
                    (u.clone(), expr, first)
                })
                .collect(),
        }
    }

    /// Evaluates each in order into `values`, which they read (and the
    /// ones before them); `dt` drives `smooth`.
    pub(super) fn evaluate(
        &self,
        values: &FxHashMap<&'static str, Value>,
        names: &mut FxHashMap<String, Value>,
        (history, dt): (&mut History, f32),
    ) {
        for (uniform, expr, first) in &self.list {
            let Some(expr) = expr else {
                continue;
            };
            let mut env = Lookup {
                values,
                names,
                history: &mut *history,
                dt,
                first: *first,
            };
            let Ok(result) = expr::eval(expr, &mut env) else {
                continue;
            };
            names.insert(uniform.name.clone(), typed(&uniform.ty, &result));
        }
    }
}

/// An expression's result as uniform type `ty`.
fn typed(ty: &str, value: &expr::Value) -> Value {
    let all: Vec<f32> = match value {
        expr::Value::Scalar(v) => vec![(*v).nearest_as::<f32>()],
        expr::Value::Vector(v) => v.iter().map(|&c| c.nearest_as::<f32>()).collect(),
    };
    let at = |i: usize| all.get(i).copied().unwrap_or(0.0);
    match ty {
        "int" => Value::Int(at(0).saturating_as::<i32>()),
        "bool" => Value::Int(i32::from(at(0) != 0.0)),
        "vec2" => Value::Vec2([at(0), at(1)]),
        "vec3" => Value::Vec3([at(0), at(1), at(2)]),
        "vec4" => Value::Vec4([at(0), at(1), at(2), at(3)]),
        "ivec2" => Value::IVec2([at(0).saturating_as::<i32>(), at(1).saturating_as::<i32>()]),
        "ivec3" => Value::IVec3([
            at(0).saturating_as::<i32>(),
            at(1).saturating_as::<i32>(),
            at(2).saturating_as::<i32>(),
        ]),
        _ => Value::Float(at(0)),
    }
}

/// A uniform's value as an expression reads it.
fn readable(value: Value) -> expr::Value {
    let f = |v: &[f32]| expr::Value::Vector(v.iter().map(|&c| f64::from(c)).collect());
    match value {
        Value::Float(v) => expr::Value::Scalar(f64::from(v)),
        Value::Int(v) => expr::Value::Scalar(f64::from(v)),
        Value::Vec2(v) => f(&v),
        Value::Vec3(v) => f(&v),
        Value::Vec4(v) => f(&v),
        Value::IVec2(v) => f(&v.map(miraculix::cast::Cast::nearest_as::<f32>)),
        Value::IVec3(v) => f(&v.map(miraculix::cast::Cast::nearest_as::<f32>)),
        Value::Mat4(m) => f(&m.to_cols_array()),
    }
}

/// What an expression reads: the standard uniforms, the custom ones so
/// far, and the frame's state.
struct Lookup<'a> {
    values: &'a FxHashMap<&'static str, Value>,
    names: &'a FxHashMap<String, Value>,
    history: &'a mut History,
    dt: f32,
    /// Where this uniform's calls' state starts.
    first: usize,
}

impl Env for Lookup<'_> {
    fn var(&mut self, name: &str) -> Option<expr::Value> {
        let value = self
            .names
            .get(name)
            .or_else(|| self.values.get(name))
            .copied();
        match value {
            Some(value) => Some(readable(value)),
            None => melon_shaderpack::biomes::constant(name).map(expr::Value::Scalar),
        }
    }

    fn smooth(&mut self, index: usize, value: f64, up: f64, down: f64) -> f64 {
        let index = self.first + index;
        let smooth = &mut self.history.smooth;
        if smooth.len() <= index {
            smooth.resize(index + 1, value);
        }
        let new = fade(smooth[index], value, (up, down), f64::from(self.dt));
        smooth[index] = new;
        new
    }

    fn random(&mut self) -> f64 {
        let r = &mut self.history.random;
        *r ^= *r << 13;
        *r ^= *r >> 17;
        *r ^= *r << 5;
        f64::from(*r) / f64::from(u32::MAX)
    }
}

/// What's left of the way from `old` to `value` after a fade's time.
const FADE_LEFT: f64 = 0.01;

/// `smooth`: `old` toward `value` over `dt` seconds, rising in `up` and
/// falling in `down` seconds; a fade's time leaves [`FADE_LEFT`] of the
/// way (Bliss ends its water effect below 0.01 of `smooth(.., 0, 5)`:
/// after 5 s).
fn fade(old: f64, value: f64, (up, down): (f64, f64), dt: f64) -> f64 {
    let time = if value > old { up } else { down };
    if time <= 0.0 {
        return value;
    }
    value + (old - value) * FADE_LEFT.powf(dt / time)
}

/// The player's status uniforms, as the Iris documentation's "Player
/// Status" page has them.
fn player(v: &mut FxHashMap<&'static str, Value>, p: &crate::PackPlayer) {
    for (current, max, [value, most]) in [
        ("currentPlayerHealth", "maxPlayerHealth", p.health),
        ("currentPlayerHunger", "maxPlayerHunger", p.hunger),
        ("currentPlayerAir", "maxPlayerAir", p.air),
        ("currentPlayerArmor", "maxPlayerArmor", p.armor),
    ] {
        v.insert(current, Value::Float(value));
        v.insert(max, Value::Float(most));
    }
    for (name, on) in [
        ("is_sneaking", p.state.on(PlayerState::Sneaking)),
        ("is_sprinting", p.state.on(PlayerState::Sprinting)),
        ("is_hurt", p.state.on(PlayerState::Hurt)),
        ("is_invisible", p.state.on(PlayerState::Invisible)),
        ("is_burning", p.state.on(PlayerState::Burning)),
        ("is_on_ground", p.state.on(PlayerState::OnGround)),
        ("isSpectator", p.state.on(PlayerState::Spectator)),
        ("isRightHanded", p.state.on(PlayerState::RightHanded)),
    ] {
        v.insert(name, Value::Int(i32::from(on)));
    }
    v.insert("playerMood", Value::Float(p.mood));
}

/// `lightningBoltPosition`: a bolt's place from the camera, `w` 1;
/// none, `vec4(0.0)`.
fn lightning(bolt: Option<Vec3>) -> Value {
    Value::Vec4(bolt.map_or([0.0; 4], |from| from.extend(1.0).to_array()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A living player isn't dead to a pack: Bliss's `isDead` is
    /// `currentPlayerHealth * maxPlayerHealth <= 0 && currentPlayerHealth > -1`.
    #[test]
    fn the_player_lives_unless_its_health_is_gone() {
        let health = |p: &crate::PackPlayer| {
            let mut v = FxHashMap::default();
            player(&mut v, p);
            let (Some(Value::Float(current)), Some(Value::Float(max))) =
                (v.get("currentPlayerHealth"), v.get("maxPlayerHealth"))
            else {
                panic!("both are floats");
            };
            current * max <= 0.0 && *current > -1.0
        };
        assert!(!health(&crate::PackPlayer::default()));
        let creative = crate::PackPlayer {
            health: [-1.0, -1.0],
            ..Default::default()
        };
        assert!(!health(&creative), "creative: -1, not dead");
        let gone = crate::PackPlayer {
            health: [0.0, 20.0],
            ..Default::default()
        };
        assert!(health(&gone));
    }
    /// Without Distant Horizons a pack's `dh*` read as Iris gives them:
    /// a 12 chunk world's distance, the world's projection.
    #[test]
    fn distant_horizons_reads_as_iris_without_it() {
        let mut v = FxHashMap::default();
        let projection = Mat4::from_scale(Vec3::splat(2.0));
        distant_horizons(&mut v, 12.0 * 64.0, (projection, Mat4::IDENTITY));
        assert_eq!(v.get("dhRenderDistance"), Some(&Value::Int(12)));
        assert_eq!(v.get("dhFarPlane"), Some(&Value::Float(0.01)));
        assert_eq!(v.get("dhProjection"), Some(&Value::Mat4(projection)));
        assert_eq!(
            v.get("dhPreviousProjection"),
            Some(&Value::Mat4(Mat4::IDENTITY))
        );
    }

    #[test]
    fn the_sun_is_up_at_noon_and_sets_in_the_west() {
        let sky = |angle: f32| {
            (Mat4::from_rotation_y(-90f32.to_radians())
                * Mat4::from_rotation_x(angle)
                * Vec4::new(0.0, 100.0, 0.0, 0.0))
            .truncate()
        };
        assert!((sky(0.0) - Vec3::new(0.0, 100.0, 0.0)).length() < 1e-3);
        let sunset = sky(TAU / 4.0);
        assert!(sunset.x < -99.0, "west: {sunset}");
    }

    #[test]
    fn a_bolt_is_there_or_all_zero() {
        assert_eq!(lightning(None), Value::Vec4([0.0; 4]));
        let bolt = lightning(Some(Vec3::new(10.0, -4.0, 0.0)));
        assert_eq!(bolt, Value::Vec4([10.0, -4.0, 0.0, 1.0]));
    }

    /// At x angle 0 the flash sits on the horizon; -90 lifts it overhead.
    #[test]
    fn the_end_flash_sits_where_the_sky_draws_it() {
        let level = end_flash(0.0, 180.0).truncate();
        assert!(
            level.y.abs() < 1e-3 && (level.length() - 100.0).abs() < 1e-3,
            "{level}"
        );
        let up = end_flash(-90.0, 0.0).truncate();
        assert!((up - Vec3::new(0.0, 100.0, 0.0)).length() < 1e-3, "{up}");
    }

    #[test]
    fn easing_halves_per_half_life() {
        // Iris's default eye half-life, 10: a second.
        let after = ease(0.0, 1.0, (10.0, 10.0), 1.0);
        assert!((after - 0.5).abs() < 1e-5);
        assert_eq!(ease(0.3, 1.0, (0.0, 0.0), 1.0), 1.0);
    }

    #[test]
    fn custom_uniforms_read_the_standard_ones_and_each_other() {
        let customs = Customs::new(&[
            CustomUniform {
                ty: "float".into(),
                name: "half".into(),
                expression: "viewWidth / 2".into(),
                variable: false,
            },
            CustomUniform {
                ty: "int".into(),
                name: "twice".into(),
                expression: "half * 4".into(),
                variable: false,
            },
        ]);
        let mut values = FxHashMap::default();
        values.insert("viewWidth", Value::Float(100.0));
        let mut names = FxHashMap::default();
        customs.evaluate(&values, &mut names, (&mut History::default(), 0.05));
        assert_eq!(names["half"], Value::Float(50.0));
        assert_eq!(names["twice"], Value::Int(200));
    }

    /// BSL's and Complementary's biome checks: `BIOME_*` constants, one
    /// that 26.3 lacks among them.
    #[test]
    fn custom_uniforms_read_biome_constants() {
        let customs = Customs::new(&[CustomUniform {
            ty: "float".into(),
            name: "isSwamp".into(),
            expression: "if(in(biome, BIOME_SWAMP, BIOME_ICE_CAVES), 1, 0)".into(),
            variable: false,
        }]);
        let mut values = FxHashMap::default();
        values.insert("biome", Value::Int(6));
        let mut names = FxHashMap::default();
        customs.evaluate(&values, &mut names, (&mut History::default(), 0.05));
        assert_eq!(names["isSwamp"], Value::Float(1.0));
    }

    /// Each uniform's `smooth` keeps its own state: Bliss's health (20)
    /// leaked into its damage and water flags when they shared one.
    #[test]
    fn smooth_calls_keep_their_own_state() {
        let custom = |name: &str, expression: &str| CustomUniform {
            ty: "float".into(),
            name: name.into(),
            expression: expression.into(),
            variable: false,
        };
        let customs = Customs::new(&[
            custom("health", "smooth(20, 0, 1)"),
            custom("water", "smooth(if(true, 0, 1), 0, 5)"),
        ]);
        let mut history = History::default();
        for _ in 0..3 {
            let mut names = FxHashMap::default();
            customs.evaluate(&FxHashMap::default(), &mut names, (&mut history, 0.05));
            assert_eq!(names["health"], Value::Float(20.0));
            assert_eq!(names["water"], Value::Float(0.0));
        }
    }

    /// A fade's time takes all but 1 % of the way, in any steps.
    #[test]
    fn smooth_fades_in_its_time() {
        let mut v = 1.0;
        for _ in 0..100 {
            v = fade(v, 0.0, (0.0, 5.0), 0.05);
        }
        assert!((v - FADE_LEFT).abs() < 1e-9, "{v}");
        assert_eq!(fade(0.0, 1.0, (0.0, 5.0), 0.05), 1.0, "rises at once");
    }

    /// Matrices read as `matrix.<column>.<row>` (Bliss's `cosFov` and
    /// shadow vectors).
    #[test]
    fn custom_uniforms_read_matrices() {
        let customs = Customs::new(&[CustomUniform {
            ty: "float".into(),
            name: "x".into(),
            expression: "inverse.3.0 + inverse.1.1".into(),
            variable: false,
        }]);
        let mut values = FxHashMap::default();
        values.insert(
            "inverse",
            Value::Mat4(Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0))),
        );
        let mut names = FxHashMap::default();
        customs.evaluate(&values, &mut names, (&mut History::default(), 0.05));
        assert_eq!(names["x"], Value::Float(6.0));
    }
}
