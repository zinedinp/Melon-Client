//! Item icons for the hotbar and inventory, baked on the CPU from the item models.

use melon_world::item_model::StackKey;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use glam::{Mat3, Vec2, Vec3};
use image::RgbaImage;
use pumpkin_data::item_stack::ItemStack;

use crate::hud::icon_atlas::{IconAtlas, Slot};
use crate::sprite::GuiSprite;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::math::angle::Rotation;
use melon_render::Resources;
use melon_world::block_entity::models::SkullType;
use melon_world::glint::GlintUv;
use melon_world::head_profile::HeadProfile;
use melon_world::item_model::{self, Count, ItemKey, ItemModel, ItemQuad};
use melon_world::json_model::{Display, TextureCache};
use melon_world::texture_animation;
use miraculix::cast::Cast;

/// An icon's edge in GUI pixels.
const ICON_SIDE: u32 = 16;
/// `ItemTransform`'s default for block models (`block/block.json`'s `gui`).
const DEFAULT_BLOCK_GUI: Display = Display {
    rotation: Vec3::new(30.0, 225.0, 0.0),
    translation: Vec3::ZERO,
    scale: Vec3::splat(0.625),
};
/// The item atlas the flat icons are drawn from: its texture and its
/// sprites (`[u0, v0, u1, v1]` and whether partly see-through) by
/// `namespace:path`.
#[derive(Clone)]
pub struct ItemSheet {
    pub texture: TextureId,
    pub sprites: Arc<HashMap<String, ([f32; 4], melon_world::transparency::AlphaMap)>>,
}

/// One item's icon, ready to draw.
pub struct Icon {
    look: Look,
    home: Home,
}

enum Look {
    /// A flat item's layers in the item atlas, bottom first, each with its
    /// tint (a potion's liquid over its bottle).
    Layers(TextureId, Vec<([f32; 4], [f32; 4])>),
    /// A baked image.
    Sprite(GuiSprite),
}

/// What an icon's pixels take up, to give back when it goes.
enum Home {
    /// Only sprites of the item atlas, which stays.
    Sheet,
    Atlas(Slot),
    /// A texture of its own: too big for an atlas page.
    Own(TextureId),
}

impl Icon {
    /// Over `x, y, w, h`.
    pub fn draw(&self, list: &mut DrawList, x: f32, y: f32, w: f32, h: f32) {
        match &self.look {
            Look::Sprite(sprite) => sprite.draw(list, x, y, w, h),
            Look::Layers(texture, layers) => {
                for &(uv, color) in layers {
                    list.push_rect(*texture, [x, y, w, h], uv, color);
                }
            }
        }
    }
}

/// Icons by item and tint, made on first use and kept.
pub struct ItemIcons {
    assets_root: PathBuf,
    sheet: ItemSheet,
    atlas: IconAtlas,
    /// `GuiItemAtlas.slotTextureSize`: the edge of a baked block icon, in screen pixels.
    /// 0 until [`Self::set_gui_scale`].
    side: u32,
    icons: rustc_hash::FxHashMap<ItemKey, Option<Icon>>,
    /// Player heads with a profile, by [`HeadProfile::skin_key`]: whether
    /// the skin was the owner's own, and the icon.
    heads: HashMap<uuid::Uuid, (bool, Option<Icon>)>,
    /// Icons being made ahead ([`Self::warm`]).
    warming: Vec<Warming>,
}

/// One [`ItemIcons::warm`] run: icons arrive as they are made.
struct Warming {
    made: mpsc::Receiver<(ItemKey, &'static str, Option<Made>)>,
    stop: Arc<AtomicBool>,
}

/// The most time a frame spends uploading icons made ahead.
const WARM_UPLOAD_BUDGET: Duration = Duration::from_millis(2);

impl ItemIcons {
    #[must_use]
    pub fn new(assets_root: &Path, sheet: ItemSheet, max_texture_side: u32) -> Self {
        Self {
            assets_root: assets_root.to_path_buf(),
            sheet,
            atlas: IconAtlas::new(max_texture_side),
            side: 0,
            icons: HashMap::default(),
            heads: HashMap::new(),
            warming: Vec::new(),
        }
    }

    /// `GuiRenderer.getGuiScaleInvalidatingItemAtlasIfChanged`: bakes for `gui_scale`
    /// from now on. Whether that dropped the icons made so far.
    pub fn set_gui_scale(&mut self, renderer: &mut dyn Resources, gui_scale: u32) -> bool {
        let side = ICON_SIDE * gui_scale.max(1);
        if side == self.side {
            return false;
        }
        self.release(renderer);
        self.side = side;
        true
    }

    /// Makes the icons of `stacks` ahead, on low-priority threads; each
    /// frame's [`Self::prepare_batch`] uploads a few. Air and repeats are
    /// skipped.
    pub fn warm(&mut self, stacks: impl FnOnce() -> Vec<ItemStack> + Send + 'static) {
        let (send, made) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (root, sheet, halt) = (self.assets_root.clone(), self.sheet.clone(), stop.clone());
        let side = self.side;
        let started = std::thread::Builder::new()
            .name("icons".to_owned())
            .spawn(move || {
                melon_base::platform::lower_thread_priority();
                warm_all((&root, &sheet, side), &stacks(), &send, &halt);
            });
        match started {
            Ok(_) => self.warming.push(Warming { made, stop }),
            Err(e) => melon_base::warn!("Item icons not made ahead: {e}"),
        }
    }

    /// Uploads icons made ahead, for at most [`WARM_UPLOAD_BUDGET`].
    fn take_warmed(&mut self, renderer: &mut dyn Resources) {
        let start = Instant::now();
        let mut warming = std::mem::take(&mut self.warming);
        warming.retain(|run| {
            loop {
                if start.elapsed() > WARM_UPLOAD_BUDGET {
                    return true;
                }
                match run.made.try_recv() {
                    Ok((key, name, made)) => {
                        if !self.icons.contains_key(&key) {
                            let icon = made.and_then(|made| self.upload(renderer, name, made));
                            self.icons.insert(key, icon);
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => return false,
                }
            }
        });
        warming.append(&mut self.warming);
        self.warming = warming;
    }

    /// Makes sure `stack`'s icon exists, making it on first sight. Whether
    /// it had to.
    pub fn prepare(&mut self, renderer: &mut dyn Resources, stack: &ItemStack) -> bool {
        let Some((key, name)) = self.missing(stack) else {
            return false;
        };
        let made = make(
            &self.assets_root,
            name,
            Some(&key),
            None,
            (&self.sheet, self.side),
        );
        let icon = made.and_then(|made| self.upload(renderer, name, made));
        self.icons.insert(key, icon);
        true
    }

    fn missing(&self, stack: &dyn StackKey) -> Option<(ItemKey, &'static str)> {
        // Air (most slots) needs no key: it takes a lock and a hash.
        if stack.stack().item.id == 0 {
            return None;
        }
        let key = stack.item_key(&self.assets_root);
        if self.icons.contains_key(&key) {
            None
        } else {
            Some((key, stack.stack().item.registry_key))
        }
    }

    /// Makes a parallel batch of missing icons from `stacks` on the CPU,
    /// then uploads them.
    ///
    /// # Panics
    ///
    /// When a baking thread panics.
    pub fn prepare_batch(
        &mut self,
        renderer: &mut dyn Resources,
        stacks: impl FnOnce(&mut dyn FnMut(&dyn StackKey)),
    ) {
        self.take_warmed(renderer);
        let mut jobs = Vec::new();
        let mut seen = HashSet::new();
        stacks(&mut |stack| {
            if let Some((key, name)) = self.missing(stack)
                && seen.insert(key.clone())
            {
                jobs.push((key, name));
            }
        });
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .max(1);
        jobs.truncate(threads.saturating_mul(8).max(8));
        if jobs.is_empty() {
            return;
        }
        let root = &self.assets_root;
        let sheet = (&self.sheet, self.side);
        let made: Vec<_> = std::thread::scope(|scope| {
            let size = jobs.len().div_ceil(threads).max(1);
            let mut joins = Vec::new();
            for chunk in jobs.chunks(size) {
                joins.push(scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|(key, name)| {
                            (key.clone(), *name, make(root, name, Some(key), None, sheet))
                        })
                        .collect::<Vec<_>>()
                }));
            }
            joins
                .into_iter()
                .flat_map(|job| job.join().expect("item icon bake"))
                .collect()
        });
        for (key, name, made) in made {
            let icon = made.and_then(|made| self.upload(renderer, name, made));
            self.icons.insert(key, icon);
        }
    }

    /// The icon of a player head with `profile`, drawn with `skin` (its
    /// owner's when `own_skin`, else a default one to replace later).
    pub fn prepare_head(
        &mut self,
        renderer: &mut dyn Resources,
        stack: &ItemStack,
        profile: &HeadProfile,
        skin: &RgbaImage,
        own_skin: bool,
    ) -> bool {
        let key = profile.skin_key();
        if let Some(&(baked_own, _)) = self.heads.get(&key)
            && (baked_own || !own_skin)
        {
            return false;
        }
        let name = stack.item.registry_key;
        let made = make(
            &self.assets_root,
            name,
            None,
            Some(skin),
            (&self.sheet, self.side),
        );
        let icon = made.and_then(|made| self.upload(renderer, name, made));
        if let Some((_, Some(old))) = self.heads.insert(key, (own_skin, icon)) {
            self.free(renderer, &old);
        }
        true
    }

    /// Frees every icon and the atlas pages.
    pub fn release(&mut self, renderer: &mut dyn Resources) {
        for run in self.warming.drain(..) {
            run.stop.store(true, Ordering::Relaxed);
        }
        item_model::forget_count_cuts();
        let heads: Vec<_> = self.heads.drain().filter_map(|(_, (_, i))| i).collect();
        let icons: Vec<_> = self.icons.drain().filter_map(|(_, i)| i).collect();
        for icon in icons.into_iter().chain(heads) {
            self.free(renderer, &icon);
        }
        self.atlas.release(renderer);
    }

    /// The icon, if [`Self::prepare`] managed to make it; a player head's
    /// own when [`Self::prepare_head`] made one.
    pub fn get(&self, keyed: &(impl StackKey + ?Sized)) -> Option<&Icon> {
        if keyed.has_head()
            && let Some(profile) = HeadProfile::of_stack(keyed.stack())
            && let Some((_, Some(icon))) = self.heads.get(&profile.skin_key())
        {
            return Some(icon);
        }
        self.icons
            .get(&keyed.item_key(&self.assets_root))
            .and_then(Option::as_ref)
    }

    fn free(&mut self, renderer: &mut dyn Resources, icon: &Icon) {
        match &icon.home {
            Home::Sheet => {}
            Home::Atlas(slot) => self.atlas.free(*slot),
            Home::Own(texture) => renderer.free_texture(*texture),
        }
    }

    /// Puts a made icon on the GPU: layers need nothing, a baked image
    /// takes an atlas slot (a texture of its own only when too big).
    fn upload(&mut self, renderer: &mut dyn Resources, name: &str, made: Made) -> Option<Icon> {
        let mut icon = match made {
            Made::Layers(layers) => {
                return Some(Icon {
                    look: Look::Layers(self.sheet.texture, layers),
                    home: Home::Sheet,
                });
            }
            Made::Baked(icon) => icon,
        };
        let strip = icon.strip();
        if let Some((texture, slot, uv)) = self.atlas.place(renderer, &strip) {
            let sprite = GuiSprite::with_meta(texture, strip.dimensions(), &icon.meta()).within(uv);
            return Some(Icon {
                look: Look::Sprite(sprite),
                home: Home::Atlas(slot),
            });
        }
        if icon.frames[0].height() * icon.frames.len().wrapping_as::<u32>() > MAX_STRIP_HEIGHT {
            icon.frames.truncate(1);
            icon.schedule = vec![(0, 1)];
        }
        let strip = icon.strip();
        let texture = renderer
            .load_texture(&strip)
            .map_err(|e| melon_base::warn!("Item icon {name} not uploaded: {e:#}"))
            .ok()?;
        Some(Icon {
            look: Look::Sprite(GuiSprite::with_meta(
                texture,
                strip.dimensions(),
                &icon.meta(),
            )),
            home: Home::Own(texture),
        })
    }
}

/// Makes the icons of `stacks` on every core but one and sends them,
/// until `stop` or nobody listens.
fn warm_all(
    (root, sheet, side): (&Path, &ItemSheet, u32),
    stacks: &[ItemStack],
    send: &mpsc::Sender<(ItemKey, &'static str, Option<Made>)>,
    stop: &AtomicBool,
) {
    let mut seen = HashSet::new();
    let jobs: Vec<(ItemKey, &'static str)> = stacks
        .iter()
        .filter(|stack| stack.item.id != 0)
        .map(|stack| (stack.item_key(root), stack.item.registry_key))
        .filter(|(key, _)| seen.insert(key.clone()))
        .collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .saturating_sub(1)
        .max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let send = send.clone();
            let (jobs, next) = (&jobs, &next);
            scope.spawn(move || {
                melon_base::platform::lower_thread_priority();
                while !stop.load(Ordering::Relaxed) {
                    let Some((key, name)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        return;
                    };
                    let made = make(root, name, Some(key), None, (sheet, side));
                    if send.send((key.clone(), name, made)).is_err() {
                        return;
                    }
                }
            });
        }
    });
}

/// An icon made on the CPU, before upload.
enum Made {
    Layers(Vec<([f32; 4], [f32; 4])>),
    Baked(BakedIcon),
}

/// The icon of item `name`: a flat item whose layers all are in the item
/// atlas as its layers, anything else baked, models `side` pixels wide.
fn make(
    assets_root: &Path,
    name: &str,
    key: Option<&ItemKey>,
    skin: Option<&RgbaImage>,
    (sheet, side): (&ItemSheet, u32),
) -> Option<Made> {
    let item = resolve(assets_root, name, key)?;
    if skin.is_none()
        && let Some(layers) = atlas_layers(&item, sheet)
    {
        return Some(Made::Layers(layers));
    }
    bake_item(assets_root, &item, skin, side).map(Made::Baked)
}

/// A flat item's layers as item atlas sprites with their tints; `None`
/// when it is not flat or some layer is not in the atlas.
fn atlas_layers(item: &ItemModel, sheet: &ItemSheet) -> Option<Vec<([f32; 4], [f32; 4])>> {
    if !item.is_flat() {
        return None;
    }
    let layers = item.flat_layers();
    if layers.is_empty() {
        return None;
    }
    layers
        .into_iter()
        .map(|(texture, tint)| {
            let &(uv, _) = sheet
                .sprites
                .get(&melon_world::item_atlas::canonical(&texture))?;
            let [r, g, b] = tint.map(|c| f32::from(c) / 255.0);
            Some((uv, [r, g, b, 1.0]))
        })
        .collect()
}

/// Bakes the icon for the item with registry key `key` (e.g. `oak_stairs`), a model's
/// `side` pixels wide.
#[must_use]
pub fn bake(assets_root: &Path, key: &str, side: u32) -> Option<RgbaImage> {
    let item = resolve(assets_root, key, None)?;
    bake_item(assets_root, &item, None, side).map(|mut icon| icon.frames.swap_remove(0))
}

/// The tallest strip of frames an animated icon is uploaded as.
const MAX_STRIP_HEIGHT: u32 = 8192;
/// A baked icon.
struct BakedIcon {
    frames: Vec<RgbaImage>,
    /// `(frame, ticks)` in play order.
    schedule: Vec<(usize, u32)>,
}

impl BakedIcon {
    /// The frames stacked top to bottom, as an animated sprite is.
    fn strip(&self) -> RgbaImage {
        let (w, h) = self.frames[0].dimensions();
        let mut strip = RgbaImage::new(w, h * self.frames.len().wrapping_as::<u32>());
        for (i, frame) in self.frames.iter().enumerate() {
            image::imageops::replace(&mut strip, frame, 0, i64::from(h) * i.wrapping_as::<i64>());
        }
        strip
    }

    /// The `.mcmeta` [`Self::strip`] would have.
    fn meta(&self) -> serde_json::Value {
        let (w, h) = self.frames[0].dimensions();
        let frames: Vec<_> = self
            .schedule
            .iter()
            .map(|&(index, time)| serde_json::json!({"index": index, "time": time}))
            .collect();
        serde_json::json!({"animation": {"width": w, "height": h, "frames": frames}})
    }
}

/// The model of item `name` as `key` (its potion colour, count and
/// variant) says, not in use.
fn resolve(assets_root: &Path, name: &str, key: Option<&ItemKey>) -> Option<ItemModel> {
    let (potion, count) = key.map_or((None, Count::ONE), |k| (k.potion_color, k.count()));
    let variant = key.and_then(|k| k.variant.as_deref());
    ItemModel::resolve_in_use(assets_root, name, potion, (false, count), variant)
}

/// `item` drawn on the CPU (with `skin` for a player head), every frame
/// of its animated textures.
fn bake_item(
    assets_root: &Path,
    item: &ItemModel,
    skin: Option<&RgbaImage>,
    side: u32,
) -> Option<BakedIcon> {
    let mut textures = TextureCache::new(assets_root);
    if let Some(skin) = skin {
        textures.insert(SkullType::Player.texture(), skin.clone());
    }
    let quads = if item.is_flat() {
        Vec::new()
    } else {
        item.quads(assets_root, &mut textures)
    };
    let first = bake_frame(item, &quads, &mut textures, side)?;
    let changes = texture_animation::frame_changes(textures.animations());
    let mut icon = BakedIcon {
        frames: vec![first],
        schedule: Vec::new(),
    };
    let Some((starts, period)) = changes else {
        icon.schedule.push((0, 1));
        return Some(icon);
    };
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(period);
        let time = (end - start).wrapping_as::<u32>();
        if i > 0 {
            textures.set_tick(start);
            let Some(image) = bake_frame(item, &quads, &mut textures, side) else {
                continue;
            };
            if *icon.frames.last().unwrap_or(&image) == image {
                if let Some(last) = icon.schedule.last_mut() {
                    last.1 += time;
                    continue;
                }
            } else {
                icon.frames.push(image);
            }
        }
        icon.schedule.push((icon.frames.len() - 1, time));
    }
    Some(icon)
}

/// The icon with `textures` as they show now.
fn bake_frame(
    item: &ItemModel,
    quads: &[ItemQuad],
    textures: &mut TextureCache,
    side: u32,
) -> Option<RgbaImage> {
    if item.is_flat() {
        let mut out: Option<RgbaImage> = None;
        for (texture, tint) in item.flat_layers() {
            let Some(img) = textures.get(&texture) else {
                continue;
            };
            let mut img = img.clone();
            melon_assets::assets::tint(&mut img, tint);
            match &mut out {
                None => out = Some(img),
                Some(base) => image::imageops::overlay(base, &img, 0, 0),
            }
        }
        return out;
    }
    if quads.is_empty() {
        let texture = item.model.texture("particle")?;
        return textures.get(&texture).cloned();
    }
    let display = item.model.gui.unwrap_or(DEFAULT_BLOCK_GUI);
    Some(rasterize(
        quads,
        display,
        item.model.front_light,
        textures,
        side,
    ))
}

/// Draws the faces orthographically through the GUI display transform.
fn rasterize(
    quads: &[ItemQuad],
    display: Display,
    front_light: bool,
    textures: &mut TextureCache,
    size: u32,
) -> RgbaImage {
    let rotation = Mat3::rot_x_deg(display.rotation.x)
        * Mat3::rot_y_deg(display.rotation.y)
        * Mat3::rot_z_deg(display.rotation.z);
    let to_view = |p: Vec3| -> Vec3 {
        let centred = p - Vec3::splat(0.5);
        rotation * (centred * display.scale) + display.translation / 16.0
    };

    let mut out = RgbaImage::new(size, size);
    let mut depth = vec![f32::NEG_INFINITY; (size * size) as usize];
    // Translucent faces last (`MaterialInfo.itemRenderType`).
    let mut faces: Vec<(&ItemQuad, bool)> = quads
        .iter()
        .filter_map(|quad| {
            let alpha = textures.alpha(&quad.texture)?;
            Some((quad, quad.alpha.judge(&alpha).translucent))
        })
        .collect();
    faces.sort_by_key(|&(_, see_through)| see_through);
    for (quad, _) in faces {
        let Some(texture) = textures.get(&quad.texture) else {
            continue;
        };
        let normal = (rotation * quad.normal).normalize_or_zero();
        if normal.z < -1.0e-4 {
            continue;
        }
        let shade = gui_light(normal, front_light);
        let view = quad.corners.map(to_view);
        let screen = view.map(|v| {
            Vec3::new(
                (v.x + 0.5) * size.nearest_as::<f32>(),
                (0.5 - v.y) * size.nearest_as::<f32>(),
                v.z,
            )
        });
        for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
            draw_triangle(
                &mut out,
                &mut depth,
                [screen[a], screen[b], screen[c]],
                [quad.uvs[a], quad.uvs[b], quad.uvs[c]],
                Surface {
                    texture,
                    tint: quad.tint,
                    glint: None,
                },
                shade,
            );
        }
    }
    out
}

/// `Lighting.setupFor3DItems`.
fn gui_light(normal: Vec3, front: bool) -> f32 {
    let mut l0 = Vec3::new(0.2, 1.0, -0.7).normalize();
    let mut l1 = Vec3::new(-0.2, 1.0, 0.7).normalize();
    if front {
        let turn = Mat3::rot_y(-22.5f32.to_radians()) * Mat3::rot_x_deg(135.0f32);
        l0 = turn * l0;
        l1 = turn * l1;
    }
    (0.4 + 0.6 * (normal.dot(l0).max(0.0) + normal.dot(l1).max(0.0))).min(1.0)
}

/// What a triangle is painted with: a texture, tinted, maybe with a glint.
#[derive(Clone, Copy)]
pub(crate) struct Surface<'a> {
    pub texture: &'a RgbaImage,
    pub tint: [u8; 3],
    pub glint: Option<&'a RgbaImage>,
}

/// Fills one triangle with the nearest texel, keeping the nearest surface
/// (`depth`, larger is nearer) and blending see-through texels over what is
/// there.
///
/// Each barycentric weight is a linear function of the pixel, worked out
/// once per triangle; pixels are read and written in the buffers directly.
pub(crate) fn draw_triangle(
    out: &mut RgbaImage,
    depth: &mut [f32],
    corners: [Vec3; 3],
    uv: [Vec2; 3],
    surface: Surface,
    shade: f32,
) {
    let Surface {
        texture,
        tint,
        glint,
    } = surface;
    let [c0, c1, c2] = corners;
    let area = (c1.x - c0.x) * (c2.y - c0.y) - (c2.x - c0.x) * (c1.y - c0.y);
    if area.abs() < 1.0e-6 || texture.width() == 0 || texture.height() == 0 {
        return;
    }
    let Some((min_x, max_x, min_y, max_y)) = pixel_bounds(corners, out.dimensions()) else {
        return;
    };
    // Weight `i` at `(px, py)` is `c[i] + a[i] * px + b[i] * py`: the edge
    // opposite corner `i` over the area.
    let inv = 1.0 / area;
    let edge = |j: usize, k: usize| {
        (
            (corners[j].y - corners[k].y) * inv,
            (corners[k].x - corners[j].x) * inv,
            (corners[j].x * corners[k].y - corners[k].x * corners[j].y) * inv,
        )
    };
    let (a0, b0, row_c0) = edge(1, 2);
    let (a1, b1, row_c1) = edge(2, 0);
    let glint = glint.map(|image| {
        let millis = melon_world::glint::millis();
        let uv = GlintUv::new(melon_world::glint::ARMOR_SCALE, millis);
        (image, uv, melon_world::glint::strength())
    });
    let lit = tint.map(|channel| f32::from(channel) / 255.0 * shade);
    let width = out.width() as usize;
    let pixels: &mut [u8] = out;
    for y in min_y..max_y {
        let py = y.nearest_as::<f32>() + 0.5;
        let (row0, row1) = (row_c0 + b0 * py, row_c1 + b1 * py);
        let Some((from, to)) = row_span(
            [(row0, a0), (row1, a1), (1.0 - row0 - row1, -a0 - a1)],
            (min_x, max_x),
        ) else {
            continue;
        };
        for x in from..to {
            let px = x.nearest_as::<f32>() + 0.5;
            let w0 = row0 + a0 * px;
            let w1 = row1 + a1 * px;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1.0e-4 || w1 < -1.0e-4 || w2 < -1.0e-4 {
                continue;
            }
            let near = w0 * c0.z + w1 * c1.z + w2 * c2.z;
            let index = y.wrapping_as::<usize>() * width + x.wrapping_as::<usize>();
            // `GL_LEQUAL`: a layer at the same depth (an armor trim on its
            // armor, the leather overlay) draws over the one before.
            if near < depth[index] {
                continue;
            }
            let at = uv[0] * w0 + uv[1] * w1 + uv[2] * w2;
            let texel = nearest_texel(texture, at);
            if texel[3] < 26 {
                continue;
            }
            let color = [0, 1, 2].map(|i| f32::from(texel[i]) * lit[i]);
            let pixel = &mut pixels[index * 4..index * 4 + 4];
            if texel[3] == 255 {
                depth[index] = near;
            }
            blend(pixel, color, texel[3]);
            if let Some((glint, glint_uv, strength)) = &glint {
                add_glint(pixel, glint_uv.at(at), glint, *strength);
            }
        }
    }
}

/// The pixels `min_x..max_x`, `min_y..max_y` of a `size` image the
/// triangle's box covers; `None` when it covers none.
#[inline]
fn pixel_bounds(corners: [Vec3; 3], size: (u32, u32)) -> Option<(i32, i32, i32, i32)> {
    let xs = corners.map(|c| c.x);
    let ys = corners.map(|c| c.y);
    let low = |values: [f32; 3]| {
        values
            .into_iter()
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0)
            .saturating_as::<i32>()
    };
    let high = |values: [f32; 3], limit: u32| {
        values
            .into_iter()
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(limit.wrapping_as::<i32>().nearest_as::<f32>())
            .saturating_as::<i32>()
    };
    let (min_x, max_x) = (low(xs), high(xs, size.0));
    let (min_y, max_y) = (low(ys), high(ys, size.1));
    (min_x < max_x && min_y < max_y).then_some((min_x, max_x, min_y, max_y))
}

/// The texel of `texture` nearest `uv`, clamped to its edges.
#[inline]
fn nearest_texel(texture: &RgbaImage, uv: Vec2) -> &[u8] {
    let (tw, th) = (texture.width() as usize, texture.height() as usize);
    let tx = ((uv.x * tw.nearest_as::<f32>()).saturating_as::<i32>())
        .clamp(0, tw.wrapping_as::<i32>() - 1)
        .wrapping_as::<usize>();
    let ty = ((uv.y * th.nearest_as::<f32>()).saturating_as::<i32>())
        .clamp(0, th.wrapping_as::<i32>() - 1)
        .wrapping_as::<usize>();
    let at = (ty * tw + tx) * 4;
    &texture.as_raw()[at..at + 4]
}

/// `color` with alpha `alpha` over `pixel`: written as it is when opaque.
#[inline]
fn blend(pixel: &mut [u8], color: [f32; 3], alpha: u8) {
    if alpha == 255 {
        for i in 0..3 {
            pixel[i] = to_byte(color[i]);
        }
        pixel[3] = 255;
    } else {
        let alpha = f32::from(alpha) / 255.0;
        let below_alpha = f32::from(pixel[3]) / 255.0;
        let total = alpha + below_alpha * (1.0 - alpha);
        for i in 0..3 {
            let below = f32::from(pixel[i]) * below_alpha * (1.0 - alpha);
            pixel[i] = to_byte((color[i] * alpha + below) / total);
        }
        pixel[3] = to_byte(total * 255.0);
    }
}

/// The pixels `from..to` of `bounds` a row may cover: where every weight,
/// `row + step * (x + 0.5)`, can still be at least the inside tolerance.
/// A pixel wider each side, so the exact test per pixel decides.
fn row_span(weights: [(f32, f32); 3], (min_x, max_x): (i32, i32)) -> Option<(i32, i32)> {
    let (mut lo, mut hi) = (min_x.nearest_as::<f32>(), max_x.nearest_as::<f32>());
    for (row, step) in weights {
        // `row + step * px >= -1e-4`.
        let edge = (-1.0e-4 - row) / step;
        if step > 0.0 {
            lo = lo.max(edge - 0.5);
        } else if step < 0.0 {
            hi = hi.min(edge - 0.5);
        } else if row < -1.0e-4 {
            return None;
        }
    }
    let from = (lo.floor().saturating_as::<i32>() - 1).max(min_x);
    let to = (hi.ceil().saturating_as::<i32>() + 2).min(max_x);
    (from < to).then_some((from, to))
}

/// `v.round() as u8` for `v >= 0`, without the `roundf` call `round`
/// becomes on CPUs before SSE 4.1. Saturates at 255 as the cast does.
#[inline]
fn to_byte(v: f32) -> u8 {
    (v + 0.5).saturating_as::<u8>()
}

/// `BlendFunction.GLINT`: `dst + src * src` of the scrolling armor glint.
fn add_glint(pixel: &mut [u8], uv: Vec2, glint: &RgbaImage, strength: f32) {
    let sample = melon_world::glint::sample(glint, uv);
    if sample[3] < 26 {
        return;
    }
    for i in 0..3 {
        let src = f32::from(sample[i]) / 255.0 * strength;
        pixel[i] = to_byte(f32::from(pixel[i]) + src * src * 255.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> Option<PathBuf> {
        let root = melon_assets::assets::default_root();
        root.join("minecraft/items/stone.json")
            .is_file()
            .then_some(root)
    }

    #[test]
    fn bakes_a_block_and_a_flat_item() {
        let Some(root) = assets() else {
            eprintln!("no extracted assets, skipping");
            return;
        };
        let stone = bake(&root, "stone", 48).expect("stone icon");
        assert_eq!(stone.width(), 48);
        assert_eq!(stone.get_pixel(24, 24)[3], 255);
        assert_eq!(stone.get_pixel(0, 0)[3], 0);
        let diamond = bake(&root, "diamond", 48).expect("diamond icon");
        assert_eq!(diamond.width(), 16);
        for key in [
            "grass_block",
            "oak_stairs",
            "oak_fence",
            "torch",
            "chest",
            "compass",
        ] {
            assert!(bake(&root, key, 48).is_some(), "{key} has no icon");
        }
    }

    /// Flat items draw their item atlas layers, tinted: a potion is its
    /// bottle plus the liquid in its colour, no image of its own. A block
    /// is baked.
    #[test]
    fn flat_icons_are_atlas_layers_and_blocks_are_baked() {
        let Some(root) = assets() else {
            eprintln!("no extracted assets, skipping");
            return;
        };
        let ids = melon_world::item_atlas::texture_ids(&root);
        let packed = melon_world::block_models::pack_sprites(&root, ids, 4096);
        let sheet = ItemSheet {
            texture: TextureId(0),
            sprites: Arc::new(packed.sprites),
        };
        let key = |potion: Option<[u8; 3]>| ItemKey {
            item: 1,
            variant: None,
            potion_color: potion,
            count: 1,
            max_stack: 1,
        };
        let potion = make(
            &root,
            "potion",
            Some(&key(Some([255, 0, 0]))),
            None,
            (&sheet, 48),
        );
        let Some(Made::Layers(layers)) = potion else {
            panic!("a potion is drawn from the atlas");
        };
        assert_eq!(layers.len(), 2, "overlay and bottle");
        assert!(
            layers
                .iter()
                .any(|&(_, c)| c.map(f32::to_bits) == [1.0f32, 0.0, 0.0, 1.0].map(f32::to_bits)),
            "{layers:?}"
        );
        assert!(matches!(
            make(&root, "diamond", None, None, (&sheet, 48)),
            Some(Made::Layers(l)) if l.len() == 1
        ));
        assert!(matches!(
            make(&root, "stone", None, None, (&sheet, 48)),
            Some(Made::Baked(_))
        ));
    }

    #[test]
    fn block_entity_items_are_drawn_as_models() {
        let Some(root) = assets() else {
            eprintln!("no extracted assets, skipping");
            return;
        };
        for key in [
            "chest",
            "ender_chest",
            "red_shulker_box",
            "blue_banner",
            "creeper_head",
            "player_head",
            "decorated_pot",
            "conduit",
            "white_bed",
            "shield",
        ] {
            let icon = bake(&root, key, 48).unwrap_or_else(|| panic!("{key} has no icon"));
            assert_eq!(icon.width(), 48, "{key}");
            assert!(icon.pixels().any(|p| p[3] == 255), "{key} is empty");
        }
        assert_eq!(bake(&root, "trident", 48).expect("trident").width(), 16);
    }
}
