//! `Entity.isInvisibleTo` and what of an invisible body `LivingEntityRenderer` still draws.

use super::InWorld;
use melon_render::{Blending, EntityDraw};
use melon_world::entity::tracker::ClientEntity;

/// `forceTransparent`'s colour `654311423`: alpha `0x26`.
const TRANSLUCENT_ALPHA: f32 = 38.0 / 255.0;

/// `LivingEntityRenderer.submit`'s body: drawn, see-through (`forceTransparent`), or left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BodyLook {
    Shown,
    /// Invisible, yet not to the viewer: a teammate who sees friendly invisibles, or a spectator.
    Translucent,
    Hidden,
}

impl BodyLook {
    /// `isBodyVisible` and `isInvisibleToPlayer`.
    pub(super) const fn of(invisible: bool, invisible_to_viewer: bool) -> Self {
        match (invisible, invisible_to_viewer) {
            (false, _) => Self::Shown,
            (true, false) => Self::Translucent,
            (true, true) => Self::Hidden,
        }
    }

    /// The body's `draws` as `entityTranslucentCull` at alpha `0x26` when see-through.
    pub(super) fn restyle(self, draws: &mut [EntityDraw]) {
        if self == Self::Translucent {
            for draw in draws {
                draw.blend = Blending::Translucent;
                draw.alpha *= TRANSLUCENT_ALPHA;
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

    /// How a tracked entity's body is drawn.
    pub(super) fn body_look(&self, entity: &ClientEntity) -> BodyLook {
        let invisible = entity.appearance.invisible();
        BodyLook::of(
            invisible,
            invisible && self.invisible_to_viewer(&self.score_holder(entity)),
        )
    }

    /// How the local player's own body is drawn, in third person and in the inventory.
    pub(super) fn own_body_look(&self) -> BodyLook {
        let invisible = self.effects.invisible();
        let holder = self.players.get(&self.uuid).map(|p| &*p.name);
        BodyLook::of(
            invisible,
            invisible && holder.is_none_or(|name| self.invisible_to_viewer(name)),
        )
    }

    /// What culling keeps of the tracked entities this frame.
    pub(super) fn drawn_entities(&self) -> DrawnEntities {
        let first_person = self.camera_mode == super::camera::CameraMode::FirstPerson;
        DrawnEntities {
            hidden: self.camera_entity.filter(|_| first_person),
            translucent: self
                .entities
                .iter()
                // Avatars alone draw a see-through body yet.
                .filter(|e| e.kind.is_avatar() && e.appearance.invisible())
                .filter(|e| self.body_look(e) == BodyLook::Translucent)
                .map(|e| e.id)
                .collect(),
        }
    }
}

/// [`InWorld::drawn_entities`].
pub(super) struct DrawnEntities {
    /// The camera entity, left out of a first-person view (`LevelExtractor`).
    hidden: Option<i32>,
    /// Invisible avatars whose body the viewer sees through.
    translucent: Vec<i32>,
}

impl DrawnEntities {
    /// Whether `entity` is drawn: an invisible one only with something still showing.
    pub(super) fn keeps(&self, entity: &ClientEntity) -> bool {
        self.hidden != Some(entity.id)
            && (super::entities::shows_when_invisible(entity)
                || self.translucent.contains(&entity.id))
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
        let kind = entity.kind;
        entity.appearance.apply(kind, 0, &DataValue::Byte(1 << 5));
        entity
    }

    #[test]
    fn an_invisible_avatar_hides_its_body_and_keeps_its_armor() {
        let mut entity = invisible_player();
        assert!(entity.appearance.invisible());
        let drawn = DrawnEntities {
            hidden: None,
            translucent: Vec::new(),
        };
        assert!(!drawn.keeps(&entity), "nothing of it shows");
        entity.equipment.set(
            EquipmentSlot::Chest,
            ItemStack::new(1, &Item::IRON_CHESTPLATE),
        );
        assert!(drawn.keeps(&entity), "its armor still shows");
        assert_eq!(BodyLook::of(true, true), BodyLook::Hidden);
        let teammate = DrawnEntities {
            hidden: None,
            translucent: vec![7],
        };
        assert!(teammate.keeps(&invisible_player()));
        let camera = DrawnEntities {
            hidden: Some(7),
            translucent: Vec::new(),
        };
        assert!(!camera.keeps(&entity), "the camera entity in first person");
    }

    #[test]
    fn an_invisible_body_is_see_through_only_to_who_sees_it() {
        assert_eq!(BodyLook::of(false, false), BodyLook::Shown);
        assert_eq!(BodyLook::of(true, true), BodyLook::Hidden);
        assert_eq!(BodyLook::of(true, false), BodyLook::Translucent);
    }
}
