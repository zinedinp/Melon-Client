//! Entity models on the GPU.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

use glam::{Mat4, Vec3};
use image::RgbaImage;
use pumpkin_data::item_stack::ItemStack;

use crate::render::ActiveRenderer;
use melon_assets::assets::Assets;
use melon_base::auth::skin::ProfileTextures;
use melon_base::gfx::TextureId;
use melon_render::{EntityDraw, Glint, MeshId, RenderLayer};
use melon_world::block_entity::models::SkullType;
use melon_world::entity::cape::{self, BackPose, CapeState, PlayerCapeModel};
use melon_world::entity::humanoid::HumanoidFlag;
use melon_world::entity::mobs::villager::Hat;
use melon_world::entity::mobs::{MobModel, ModelId};
use melon_world::entity::model::Model;
use melon_world::entity::model::ModelPose;
use melon_world::entity::player::{
    AvatarRenderState, DEFAULT_SKINS, PlayerModel, PlayerModelPart, PlayerModelType, default_skin,
    default_skin_texture,
};
use melon_world::entity::skull::SkullModel;
use melon_world::entity::wings::{self, ElytraModel, PlayerTexture, WingLayer, WingTexture};
use melon_world::head_profile::HeadProfile;

/// A model's parts on the GPU, by part index; `None` for parts without boxes.
pub struct ModelMeshes {
    parts: Vec<Option<MeshId>>,
}

impl ModelMeshes {
    /// Uploads `model`'s meshes, front faces only.
    ///
    /// # Errors
    ///
    /// When a mesh can't be uploaded.
    pub fn upload(renderer: &mut ActiveRenderer, model: &Model) -> anyhow::Result<Self> {
        Self::upload_sided(renderer, model, false)
    }

    /// [`Self::upload`], both sides of every face when `two_sided`.
    ///
    /// # Errors
    ///
    /// When a mesh can't be uploaded.
    pub fn upload_sided(
        renderer: &mut ActiveRenderer,
        model: &Model,
        two_sided: bool,
    ) -> anyhow::Result<Self> {
        let parts = (0..model.len())
            .map(|i| {
                let part = melon_world::entity::model::PartId(i);
                let vertices = model.part_vertices_sided(part, two_sided);
                if vertices.is_empty() {
                    Ok(None)
                } else {
                    renderer.upload_mesh(&vertices).map(Some)
                }
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { parts })
    }

    /// A draw for every part with boxes and a matrix.
    pub fn draws(
        &self,
        matrices: &[Option<Mat4>],
        origin: glam::IVec3,
        style: DrawStyle,
        out: &mut Vec<EntityDraw>,
    ) {
        self.draws_filtered(matrices, origin, style, false, None, out);
    }

    /// Overlay parts of a player skin (`entityTranslucent`).
    pub fn draws_overlay(
        &self,
        matrices: &[Option<Mat4>],
        origin: glam::IVec3,
        style: DrawStyle,
        overlay: &[melon_world::entity::model::PartId],
        out: &mut Vec<EntityDraw>,
    ) {
        self.draws_filtered(matrices, origin, style, true, Some(overlay), out);
    }

    fn draws_filtered(
        &self,
        matrices: &[Option<Mat4>],
        origin: glam::IVec3,
        style: DrawStyle,
        translucent: bool,
        only: Option<&[melon_world::entity::model::PartId]>,
        out: &mut Vec<EntityDraw>,
    ) {
        out.extend(
            self.parts
                .iter()
                .enumerate()
                .zip(matrices)
                .filter(|((index, _), _)| {
                    only.is_none_or(|parts| parts.iter().any(|p| p.0 == *index))
                })
                .filter_map(|((_, mesh), matrix)| Some(((*mesh)?, (*matrix)?)))
                .map(|(mesh, model)| EntityDraw {
                    item: "",
                    pack: melon_render::PackId::None,
                    scroll: None,
                    alpha: 1.0,
                    mesh,
                    atlas: style.texture,
                    model,
                    origin,
                    layer: style.layer,
                    blend: melon_render::Blending::of(translucent),
                    light: style.light,
                    overlay: style.overlay,
                    glint: style.glint,
                }),
        );
    }

    /// Inner body: every part except `skip` (the skin's outer layer).
    pub fn draws_inner(
        &self,
        matrices: &[Option<Mat4>],
        origin: glam::IVec3,
        style: DrawStyle,
        skip: &[melon_world::entity::model::PartId],
        out: &mut Vec<EntityDraw>,
    ) {
        out.extend(
            self.parts
                .iter()
                .enumerate()
                .zip(matrices)
                .filter(|((index, _), _)| skip.iter().all(|p| p.0 != *index))
                .filter_map(|((_, mesh), matrix)| Some(((*mesh)?, (*matrix)?)))
                .map(|(mesh, model)| EntityDraw {
                    item: "",
                    pack: melon_render::PackId::None,
                    scroll: None,
                    alpha: 1.0,
                    mesh,
                    atlas: style.texture,
                    model,
                    origin,
                    layer: style.layer,
                    blend: melon_render::Blending::Opaque,
                    light: style.light,
                    overlay: style.overlay,
                    glint: style.glint,
                }),
        );
    }
}

/// How a model's parts are drawn: texture, layer, light and overlay.
#[derive(Clone, Copy, Debug)]
pub struct DrawStyle {
    pub texture: TextureId,
    pub layer: RenderLayer,
    /// `None`: the scene's ambient light.
    pub light: Option<[f32; 3]>,
    pub overlay: f32,
    pub glint: Glint,
}

impl DrawStyle {
    #[must_use]
    pub fn new(texture: TextureId, layer: RenderLayer) -> Self {
        Self {
            texture,
            layer,
            light: None,
            overlay: 0.0,
            glint: Glint::None,
        }
    }
}

/// A player model and its meshes.
pub struct PlayerModelMeshes {
    pub model: PlayerModel,
    pub meshes: ModelMeshes,
}

impl PlayerModelMeshes {
    fn load(renderer: &mut ActiveRenderer, kind: PlayerModelType) -> anyhow::Result<Self> {
        let model = PlayerModel::new(kind);
        let meshes = ModelMeshes::upload(renderer, &model.model)?;
        Ok(Self { model, meshes })
    }
}

/// Both player models, the eighteen default skins, and the skins fetched for profiles.
pub struct PlayerModels {
    pub wide: PlayerModelMeshes,
    pub slim: PlayerModelMeshes,
    /// A player head's model (`SkullModel.createHumanoidHeadLayer`).
    pub head: HeadMeshes,
    /// [`DEFAULT_SKINS`]' textures and images, in its order.
    skins: Vec<(TextureId, RgbaImage)>,
    /// Skins of profiles asked for.
    fetched: HashMap<uuid::Uuid, Option<FetchedSkin>>,
    /// The capes and elytras of the profiles that have one (`PlayerSkin.cape`, `elytra`).
    capes: HashMap<uuid::Uuid, ProfileCape>,
    /// `ElytraModel`, adult and baby.
    pub wings: WingsMeshes,
    /// `PlayerCapeModel`.
    pub cape: CapeMeshes,
    sender: Sender<(uuid::Uuid, Option<ProfileTextures>)>,
    arrived: Receiver<(uuid::Uuid, Option<ProfileTextures>)>,
}

/// A profile's cape and elytra textures on the GPU.
#[derive(Clone, Copy, Default)]
pub struct ProfileCape {
    pub cape: Option<TextureId>,
    pub elytra: Option<TextureId>,
}

struct FetchedSkin {
    texture: TextureId,
    image: RgbaImage,
    model: PlayerModelType,
}

/// What a player is drawn with.
#[derive(Clone, Copy)]
pub struct PlayerLook<'a> {
    pub texture: TextureId,
    pub image: &'a RgbaImage,
    pub model: &'a PlayerModelMeshes,
    pub cape: ProfileCape,
}

impl PlayerModels {
    /// The player models, every default skin's texture uploaded.
    ///
    /// # Errors
    ///
    /// When a skin is missing from the packs or a mesh can't be uploaded.
    pub fn load(renderer: &mut ActiveRenderer, assets: &Assets) -> anyhow::Result<Self> {
        let skins = (0..DEFAULT_SKINS.len())
            .map(|i| {
                let image = assets.image(&default_skin_texture(i))?;
                Ok((renderer.load_texture(&image)?, image))
            })
            .collect::<anyhow::Result<_>>()?;
        let (sender, arrived) = mpsc::channel();
        Ok(Self {
            wide: PlayerModelMeshes::load(renderer, PlayerModelType::Wide)?,
            slim: PlayerModelMeshes::load(renderer, PlayerModelType::Slim)?,
            head: HeadMeshes::load(renderer)?,
            skins,
            fetched: HashMap::new(),
            capes: HashMap::new(),
            wings: WingsMeshes::load(renderer)?,
            cape: CapeMeshes::load(renderer)?,
            sender,
            arrived,
        })
    }

    /// Keeps the skins `old` fetched, so a reload doesn't ask Mojang again.
    pub fn adopt_fetched(&mut self, old: &mut PlayerModels) {
        self.fetched = std::mem::take(&mut old.fetched);
        self.fetched.retain(|_, skin| skin.is_some());
        self.capes = std::mem::take(&mut old.capes);
    }

    /// Frees the fetched skins and capes (the default ones are the caller's).
    pub fn release_fetched(&mut self, renderer: &mut ActiveRenderer) {
        for skin in self.fetched.drain().filter_map(|(_, s)| s) {
            renderer.free_texture(skin.texture);
        }
        for cape in self.capes.drain().map(|(_, c)| c) {
            for texture in [cape.cape, cape.elytra].into_iter().flatten() {
                renderer.free_texture(texture);
            }
        }
    }

    fn model(&self, kind: PlayerModelType) -> &PlayerModelMeshes {
        match kind {
            PlayerModelType::Wide => &self.wide,
            PlayerModelType::Slim => &self.slim,
        }
    }

    /// Fetches `uuid`'s own skin in the background, once.
    pub fn request(&mut self, uuid: uuid::Uuid, textures: Option<&str>) {
        if (textures.is_none() && uuid.get_version_num() != 4) || self.fetched.contains_key(&uuid) {
            return;
        }
        self.fetched.insert(uuid, None);
        let sender = self.sender.clone();
        let textures = textures.map(str::to_owned);
        std::thread::spawn(move || {
            let found = match textures {
                Some(textures) => melon_base::auth::skin::textures_from_property(&textures),
                None => melon_base::auth::skin::fetch_textures(&uuid.simple().to_string()),
            };
            let found = found
                .map_err(|e| melon_base::warn!("Skin of {uuid} not loaded: {e:#}"))
                .ok();
            let _ = sender.send((uuid, found));
        });
    }

    /// Uploads the skins that arrived since the last call.
    pub fn poll(&mut self, renderer: &mut ActiveRenderer) {
        while let Ok((uuid, found)) = self.arrived.try_recv() {
            let Some(found) = found else {
                continue;
            };
            let mut upload = |image: Option<RgbaImage>| {
                renderer
                    .load_texture(&image?)
                    .map_err(|e| melon_base::warn!("Cape of {uuid} not uploaded: {e:#}"))
                    .ok()
            };
            let cape = ProfileCape {
                cape: upload(found.cape),
                elytra: upload(found.elytra),
            };
            if cape.cape.is_some() || cape.elytra.is_some() {
                self.capes.insert(uuid, cape);
            }
            let Some(skin) = found.skin else {
                continue;
            };
            match renderer.load_texture(&skin.image) {
                Ok(texture) => {
                    let model = if skin.slim {
                        PlayerModelType::Slim
                    } else {
                        PlayerModelType::Wide
                    };
                    self.fetched.insert(
                        uuid,
                        Some(FetchedSkin {
                            texture,
                            image: skin.image,
                            model,
                        }),
                    );
                }
                Err(e) => melon_base::warn!("Skin of {uuid} not uploaded: {e:#}"),
            }
        }
    }

    /// Fetches the skin a player head's profile names, once.
    pub fn request_head(&mut self, profile: &HeadProfile) {
        let key = profile.skin_key();
        match (&profile.textures, profile.id, &profile.name) {
            (Some(textures), ..) => self.request(key, Some(textures)),
            (None, Some(id), _) => self.request(id, None),
            (None, None, Some(name)) => {
                if self.fetched.contains_key(&key) {
                    return;
                }
                self.fetched.insert(key, None);
                let sender = self.sender.clone();
                let name = name.to_string();
                std::thread::spawn(move || {
                    let skin = melon_base::auth::skin::fetch_skin_by_name(&name)
                        .map_err(|e| melon_base::warn!("Skin of {name} not loaded: {e:#}"))
                        .ok()
                        .map(|skin| ProfileTextures {
                            skin: Some(skin),
                            cape: None,
                            elytra: None,
                        });
                    let _ = sender.send((key, skin));
                });
            }
            (None, None, None) => {}
        }
    }

    /// The skin a player head shows.
    #[must_use]
    pub fn for_head(&self, profile: Option<&HeadProfile>) -> PlayerLook<'_> {
        let Some(profile) = profile else {
            return self.default_look(STEVE);
        };
        let key = profile.skin_key();
        if let Some(Some(_)) = self.fetched.get(&key) {
            return self.for_profile(key);
        }
        match profile.id {
            Some(id) => self.for_profile(id),
            None => self.default_look(STEVE),
        }
    }

    /// Whether `profile`'s own skin has arrived.
    #[must_use]
    pub fn has_head_skin(&self, profile: &HeadProfile) -> bool {
        matches!(self.fetched.get(&profile.skin_key()), Some(Some(_)))
    }

    fn default_look(&self, index: usize) -> PlayerLook<'_> {
        let (texture, image) = &self.skins[index];
        PlayerLook {
            texture: *texture,
            image,
            model: self.model(DEFAULT_SKINS[index].1),
            cape: ProfileCape::default(),
        }
    }

    /// The profile's own skin once fetched, else the default skin it gets by UUID; its cape
    /// and elytra either way.
    #[must_use]
    pub fn for_profile(&self, uuid: uuid::Uuid) -> PlayerLook<'_> {
        let cape = self.capes.get(&uuid).copied().unwrap_or_default();
        if let Some(Some(skin)) = self.fetched.get(&uuid) {
            return PlayerLook {
                texture: skin.texture,
                image: &skin.image,
                model: self.model(skin.model),
                cape,
            };
        }
        PlayerLook {
            cape,
            ..self.default_look(default_skin(uuid))
        }
    }
}

impl PlayerModels {
    /// `ClientMannequin.getSkin`: its profile's skin once fetched, else the
    /// default one by the profile's id, with the patch's body and arms.
    #[must_use]
    pub fn for_avatar(&self, avatar: &melon_world::head_profile::AvatarProfile) -> PlayerLook<'_> {
        let mut look = match &avatar.profile {
            Some(profile) if self.has_head_skin(profile) => self.for_profile(profile.skin_key()),
            _ => self.default_look(default_skin(avatar.default_skin_id())),
        };
        // `PlayerSkin.Patch.body`: a default skin's texture is all this
        // draws; another asset keeps the profile's.
        if let Some(body) = avatar.patch.body.as_deref() {
            let path = body.strip_prefix("minecraft:").unwrap_or(body);
            if let Some(index) = (0..DEFAULT_SKINS.len()).find(|&i| {
                let (name, model) = DEFAULT_SKINS[i];
                path.strip_prefix("entity/player/")
                    .and_then(|rest| rest.strip_prefix(model.folder()))
                    .and_then(|rest| rest.strip_prefix('/'))
                    == Some(name)
            }) {
                let (texture, image) = &self.skins[index];
                look.texture = *texture;
                look.image = image;
            }
        }
        if let Some(slim) = avatar.patch.slim {
            look.model = self.model(if slim {
                PlayerModelType::Slim
            } else {
                PlayerModelType::Wide
            });
        }
        look
    }
}

/// `ElytraModel`, adult and baby, on the GPU: both sides drawn (`armorCutoutNoCull`).
pub struct WingsMeshes {
    adult: (ElytraModel, ModelMeshes),
    baby: (ElytraModel, ModelMeshes),
}

/// How a wearer holds its wings this frame.
#[derive(Clone, Copy, Debug)]
pub struct WingsPose {
    pub baby: bool,
    pub crouching: bool,
    /// `elytraRotX/Y/Z`.
    pub rot: Vec3,
}

impl WingsMeshes {
    fn load(renderer: &mut ActiveRenderer) -> anyhow::Result<Self> {
        let mut load = |baby| {
            let model = ElytraModel::new(baby);
            let meshes = ModelMeshes::upload_sided(renderer, model.model(), true)?;
            anyhow::Ok((model, meshes))
        };
        Ok(Self {
            adult: load(false)?,
            baby: load(true)?,
        })
    }

    /// `WingsLayer.submit` of `chest`; `own` names the player's elytra and cape textures
    /// and whether its cape shows; `root` is the wearer's model space.
    pub fn draws(
        &self,
        (mobs, chest): (&MobModels, &ItemStack),
        own: Option<(ProfileCape, bool)>,
        pose: WingsPose,
        (root, origin): (Mat4, glam::IVec3),
        (layer, light): (RenderLayer, Option<[f32; 3]>),
        out: &mut Vec<EntityDraw>,
    ) {
        let player = own.and_then(|(cape, shown)| {
            PlayerTexture::of(cape.elytra.is_some(), cape.cape.is_some(), shown)
        });
        let mut layers: Vec<WingLayer> = Vec::new();
        wings::wing_layers(chest, player, &mut layers);
        if layers.is_empty() {
            return;
        }
        let (model, meshes) = if pose.baby { &self.baby } else { &self.adult };
        let at = root * Mat4::from_translation(Vec3::new(0.0, 0.0, wings::BACK_OFFSET));
        let matrices = model
            .model()
            .part_matrices(&model.pose(pose.rot, pose.crouching), at);
        let cape = own.map_or_default(|(cape, _)| cape);
        for wing in layers {
            let texture = match &wing.texture {
                WingTexture::Asset(id) => mobs.texture(id),
                WingTexture::Player(PlayerTexture::Elytra) => cape.elytra,
                WingTexture::Player(PlayerTexture::Cape) => cape.cape,
            };
            let Some(texture) = texture else {
                continue;
            };
            let tint = wing.tint;
            let light = light.map(|light| std::array::from_fn(|i| light[i] * tint[i]));
            let style = DrawStyle {
                light,
                glint: Glint::armor(wing.foil),
                ..DrawStyle::new(texture, layer)
            };
            meshes.draws(&matrices, origin, style, out);
        }
    }
}

/// `PlayerCapeModel` on the GPU.
pub struct CapeMeshes {
    model: PlayerCapeModel,
    meshes: ModelMeshes,
}

impl CapeMeshes {
    fn load(renderer: &mut ActiveRenderer) -> anyhow::Result<Self> {
        let model = PlayerCapeModel::new();
        let meshes = ModelMeshes::upload(renderer, model.model())?;
        Ok(Self { model, meshes })
    }

    /// The cape swung by `cape`, hung from the body's matrix `body`.
    pub fn draws(
        &self,
        cape: CapeState,
        body: Mat4,
        origin: glam::IVec3,
        style: DrawStyle,
        out: &mut Vec<EntityDraw>,
    ) {
        let matrices = self
            .model
            .model()
            .part_matrices(&self.model.pose(cape), body);
        self.meshes.draws(&matrices, origin, style, out);
    }
}

/// An avatar as its back layers see it.
pub struct BackWearer<'a> {
    pub player: &'a PlayerModel,
    pub pose: &'a ModelPose,
    pub root: Mat4,
    pub state: &'a AvatarRenderState,
    pub back: BackPose,
    pub look: PlayerLook<'a>,
    pub chest: &'a ItemStack,
}

impl PlayerModels {
    /// `CapeLayer` and `WingsLayer` of an avatar; `style` gives the layer and light.
    pub fn back_draws(
        &self,
        mobs: &MobModels,
        wearer: &BackWearer<'_>,
        origin: glam::IVec3,
        style: DrawStyle,
        out: &mut Vec<EntityDraw>,
    ) {
        let shown = wearer.state.shown.shows(PlayerModelPart::Cape);
        let cape = wearer.look.cape;
        if let Some(texture) = cape.cape
            && shown
            && !wearer.back.invisible
            && !wings::chest_has_layers(wearer.chest, "wings")
        {
            let shift = if wings::chest_has_layers(wearer.chest, "humanoid") {
                cape::OVER_ARMOR
            } else {
                Vec3::ZERO
            };
            let body = wearer.player.model.part_transform(
                wearer.pose,
                wearer.player.humanoid.body,
                wearer.root * Mat4::from_translation(shift),
            );
            let style = DrawStyle {
                texture,
                overlay: 0.0,
                glint: Glint::None,
                ..style
            };
            self.cape.draws(wearer.back.cape, body, origin, style, out);
        }
        let pose = WingsPose {
            baby: false,
            crouching: wearer.state.humanoid.flags.on(HumanoidFlag::Crouching),
            rot: wearer.back.elytra_rot,
        };
        self.wings.draws(
            (mobs, wearer.chest),
            Some((cape, shown)),
            pose,
            (wearer.root, origin),
            (style.layer, style.light),
            out,
        );
    }
}

/// Steve with wide arms, in [`DEFAULT_SKINS`].
const STEVE: usize = 15;

/// Every kind of head on the GPU ([`SkullModel`]).
pub struct HeadMeshes {
    /// By [`SkullType::ALL`].
    skulls: Vec<(SkullModel, ModelMeshes)>,
}

impl HeadMeshes {
    fn load(renderer: &mut ActiveRenderer) -> anyhow::Result<Self> {
        let skulls = SkullType::ALL
            .into_iter()
            .map(|kind| {
                let skull = SkullModel::new(kind);
                let meshes = ModelMeshes::upload(renderer, skull.model())?;
                Ok((skull, meshes))
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { skulls })
    }

    /// The model of head `kind`, for a picture drawn on the CPU.
    #[must_use]
    pub fn model(&self, kind: SkullType) -> &SkullModel {
        &self.get(kind).0
    }

    fn get(&self, kind: SkullType) -> &(SkullModel, ModelMeshes) {
        let index = SkullType::ALL.iter().position(|&k| k == kind).unwrap_or(0);
        &self.skulls[index]
    }

    /// Head `kind` at `animation` ([`melon_world::entity::skull::joints`]), placed by `at`
    pub fn draws(
        &self,
        kind: SkullType,
        animation: f32,
        at: Mat4,
        origin: glam::IVec3,
        style: DrawStyle,
        out: &mut Vec<EntityDraw>,
    ) {
        let (skull, meshes) = self.get(kind);
        let matrices = skull.matrices(animation, at);
        match skull.overlay() {
            Some(hat) => {
                let hat = [hat];
                meshes.draws_inner(&matrices, origin, style, &hat, out);
                meshes.draws_overlay(&matrices, origin, style, &hat, out);
            }
            None => meshes.draws(&matrices, origin, style, out),
        }
    }
}

/// Every mob model ([`ModelId::ALL`]) baked and uploaded, and the textures they use.
pub struct MobModels {
    assets_root: std::path::PathBuf,
    models: Vec<(MobModel, ModelMeshes)>,
    /// By asset id; `None` for one that isn't there.
    textures: rustc_hash::FxHashMap<String, Option<TextureId>>,
    /// The `villager.hat` of the textures that say one.
    hats: rustc_hash::FxHashMap<String, Hat>,
}

impl MobModels {
    /// Every mob's model and texture, uploaded.
    ///
    /// # Errors
    ///
    /// When a texture is missing from the packs or a mesh can't be uploaded.
    pub fn load(renderer: &mut ActiveRenderer, assets: &Assets) -> anyhow::Result<Self> {
        let models = ModelId::ALL
            .into_iter()
            .map(|id| {
                let mob = MobModel::new(id);
                let meshes = ModelMeshes::upload_sided(renderer, &mob.model, id.two_sided())?;
                Ok((mob, meshes))
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            assets_root: assets.root().to_path_buf(),
            models,
            textures: HashMap::default(),
            hats: HashMap::default(),
        })
    }

    #[must_use]
    pub fn get(&self, id: ModelId) -> (&MobModel, &ModelMeshes) {
        let (mob, meshes) = &self.models[id.index()];
        (mob, meshes)
    }

    /// Loads the texture `id` (an asset id without `.png`) if it hasn't been yet.
    pub fn prepare_texture(&mut self, renderer: &mut ActiveRenderer, id: &str) {
        if self.textures.contains_key(id) {
            return;
        }
        let found = melon_assets::assets::texture_with_meta(&self.assets_root, id);
        if let Some(hat) = found
            .as_ref()
            .and_then(|(_, meta)| meta.as_ref())
            .map(Hat::from_meta)
            && hat != Hat::None
        {
            self.hats.insert(id.to_owned(), hat);
        }
        let image = found
            .and_then(|(bytes, _)| melon_assets::assets::decode_png(&bytes))
            .or_else(|| melon_assets::assets::palette::resolve(&self.assets_root, id));
        let texture = image.and_then(|image| {
            renderer
                .load_texture(&image)
                .map_err(|e| melon_base::warn!("Texture {id} not uploaded: {e:#}"))
                .ok()
        });
        self.textures.insert(id.to_owned(), texture);
    }

    /// The texture `id`, decoded, for a picture drawn on the CPU.
    #[must_use]
    pub fn image(&self, id: &str) -> Option<RgbaImage> {
        melon_assets::assets::texture_image(&self.assets_root, id)
    }

    /// How much of the hat the clothes texture `id` covers.
    #[must_use]
    pub fn hat(&self, id: &str) -> Hat {
        self.hats.get(id).copied().unwrap_or_default()
    }

    /// The texture `id`, once [`Self::prepare_texture`] loaded it.
    #[must_use]
    pub fn texture(&self, id: &str) -> Option<TextureId> {
        self.textures.get(id).copied().flatten()
    }

    /// Frees the textures loaded so far (the meshes are the caller's).
    pub fn release(&mut self, renderer: &mut ActiveRenderer) {
        self.hats.clear();
        for texture in self.textures.drain().filter_map(|(_, t)| t) {
            renderer.free_texture(texture);
        }
    }
}
