//! `Entity.isInvisibleTo` and what of an invisible body `LivingEntityRenderer` still draws.

use super::InWorld;
use melon_render::{Blending, EntityDraw, RenderLayer};
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;

/// `forceTransparent`'s colour `654311423`: alpha `0x26`.
const TRANSLUCENT_ALPHA: f32 = 38.0 / 255.0;

/// `LivingEntityRenderer.submit`'s body: drawn, see-through (`forceTransparent`), only
/// outlined, or left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BodyLook {
    Shown,
    /// Invisible, yet not to the viewer: a teammate who sees friendly invisibles, or a spectator.
    Translucent,
    /// Invisible and glowing: `RenderTypes.outline`, nothing but the outline.
    Outline,
    Hidden,
}

impl BodyLook {
    /// `isBodyVisible`, `isInvisibleToPlayer` and `appearsGlowing`.
    pub(super) const fn of(invisible: bool, invisible_to_viewer: bool, glowing: bool) -> Self {
        match (invisible, invisible_to_viewer, glowing) {
            (false, ..) => Self::Shown,
            (true, false, _) => Self::Translucent,
            (true, true, true) => Self::Outline,
            (true, true, false) => Self::Hidden,
        }
    }

    /// A layer of an invisible body that `SheepWoolLayer` and its like still outline.
    pub(super) const fn outlined(glowing: bool) -> Self {
        if glowing { Self::Outline } else { Self::Hidden }
    }

    /// The body's `draws` as `entityTranslucentCull` at alpha `0x26` when see-through, or
    /// into the outline alone.
    pub(super) fn restyle(self, draws: &mut [EntityDraw]) {
        for draw in draws {
            match self {
                Self::Translucent => {
                    draw.blend = Blending::Translucent;
                    draw.alpha *= TRANSLUCENT_ALPHA;
                }
                Self::Outline => draw.layer = RenderLayer::OutlineOnly,
                Self::Shown | Self::Hidden => return,
            }
        }
    }
}

impl InWorld {
    /// `Entity.isInvisibleTo(minecraft.player)` of the invisible score holder `holder`: not to
    /// a spectator, nor to a teammate when the team `canSeeFriendlyInvisibles`.
    fn invisible_to_viewer(&self, holder: &str) -> bool {
        if self.game_mode.current.is_spectator() {
            return false;
        }
        let own = self
            .players
            .get(&self.uuid)
            .and_then(|p| self.scoreboard.team_of(&p.name));
        let theirs = self.scoreboard.team_of(holder);
        !matches!(
            (own, theirs),
            (Some((a, _)), Some((b, team))) if a == b && team.look.sees_friendly_invisibles()
        )
    }

    /// How a tracked entity's body is drawn; only a living one's shows while invisible.
    pub(super) fn body_look(&self, entity: &ClientEntity) -> BodyLook {
        // `IllusionerRenderer.isBodyVisible`: it shows its images instead.
        if !entity.appearance.invisible() || entity.kind == EntityKind::Illusioner {
            return BodyLook::Shown;
        }
        if !entity.is_living() {
            return BodyLook::Hidden;
        }
        BodyLook::of(
            true,
            self.invisible_to_viewer(&self.score_holder(entity)),
            self.appears_glowing(entity),
        )
    }

    /// `Minecraft.shouldEntityAppearGlowing`: glowing, or a player while a spectator holds
    /// `keySpectatorOutlines`.
    pub(super) fn appears_glowing(&self, entity: &ClientEntity) -> bool {
        entity.appearance.glowing()
            || (entity.kind == EntityKind::Player
                && self.game_mode.current.is_spectator()
                && self.keys.flags.on(super::keys::KeyFlag::SpectatorOutlines))
    }

    /// How the local player's own body is drawn, in third person and in the inventory.
    pub(super) fn own_body_look(&self) -> BodyLook {
        let invisible = self.effects.invisible();
        let holder = self.players.get(&self.uuid).map(|p| &*p.name);
        BodyLook::of(
            invisible,
            invisible && holder.is_none_or(|name| self.invisible_to_viewer(name)),
            self.effects.glowing(),
        )
    }

    /// What culling keeps of the tracked entities this frame.
    pub(super) fn drawn_entities(&self) -> DrawnEntities {
        let first_person = self.camera_mode == super::camera::CameraMode::FirstPerson;
        DrawnEntities {
            hidden: self.camera_entity_id().filter(|_| first_person),
            bodies: self
                .entities
                .iter()
                .filter(|e| e.appearance.invisible())
                .filter(|e| self.body_look(e) != BodyLook::Hidden)
                .map(|e| e.id)
                .collect(),
        }
    }
}

/// [`InWorld::drawn_entities`].
pub(super) struct DrawnEntities {
    /// The camera entity, left out of a first-person view (`LevelExtractor`).
    hidden: Option<i32>,
    /// Invisible bodies that still show, see-through or outlined.
    bodies: Vec<i32>,
}

impl DrawnEntities {
    /// Whether `entity` is drawn: an invisible one only with something still showing.
    pub(super) fn keeps(&self, entity: &ClientEntity) -> bool {
        self.hidden != Some(entity.id)
            && (super::entities::shows_when_invisible(entity) || self.bodies.contains(&entity.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use melon_world::entity::wire::{AddEntity, DataValue, EquipmentSlot};
    use pumpkin_data::entity::EntityType;
    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;

    /// An invisible player as the tracker has it.
    fn invisible_player() -> ClientEntity {
        let mut entity = ClientEntity::spawn(&AddEntity {
            id: 7,
            uuid: uuid::Uuid::nil(),
            kind: i32::from(EntityType::PLAYER.id),
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        })
        .unwrap();
        let kind = (entity.kind, entity.is_living());
        entity.appearance.apply(kind, 0, &DataValue::Byte(1 << 5));
        entity
    }

    #[test]
    fn an_invisible_avatar_hides_its_body_and_keeps_its_armor() {
        let mut entity = invisible_player();
        assert!(entity.appearance.invisible());
        let drawn = DrawnEntities {
            hidden: None,
            bodies: Vec::new(),
        };
        assert!(!drawn.keeps(&entity), "nothing of it shows");
        entity.equipment.set(
            EquipmentSlot::Chest,
            ItemStack::new(1, &Item::IRON_CHESTPLATE),
        );
        assert!(drawn.keeps(&entity), "its armor still shows");
        assert_eq!(BodyLook::of(true, true, false), BodyLook::Hidden);
        let teammate = DrawnEntities {
            hidden: None,
            bodies: vec![7],
        };
        assert!(teammate.keeps(&invisible_player()));
        let camera = DrawnEntities {
            hidden: Some(7),
            bodies: Vec::new(),
        };
        assert!(!camera.keeps(&entity), "the camera entity in first person");
    }

    #[test]
    fn an_invisible_body_is_see_through_only_to_who_sees_it() {
        assert_eq!(BodyLook::of(false, false, true), BodyLook::Shown);
        assert_eq!(BodyLook::of(true, true, false), BodyLook::Hidden);
        assert_eq!(BodyLook::of(true, false, true), BodyLook::Translucent);
        assert_eq!(BodyLook::of(true, true, true), BodyLook::Outline, "glowing");
    }
}
