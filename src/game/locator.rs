//! What the locator bar shows this frame (`LocatorBar.extractRenderState`).

use std::collections::HashMap;

use super::InWorld;
use super::nametags::NameView;
use glam::DVec3;
use melon_gui::hud::contextual::locator::{Arrow, Dot, shows};
use melon_world::waypoint::{Target, Waypoint, WaypointId, center};
use miraculix::cast::Cast;
use uuid::Uuid;

/// `pitchDirectionToCamera`. Vanilla also asks whether the point is behind the camera
/// (`z > 1`), which its reversed depth never gives.
fn arrow(view: &NameView, waypoint: &Waypoint, entity: Option<DVec3>) -> Option<Arrow> {
    let height = match waypoint.target {
        Target::Empty => return None,
        Target::Block(block) => view.screen_height(entity.unwrap_or_else(|| center(block))),
        Target::Chunk { .. } | Target::Azimuth(_) => view.horizon_height(),
    };
    if height < -1.0 {
        Some(Arrow::Down)
    } else {
        (height > 1.0).then_some(Arrow::Up)
    }
}

impl InWorld {
    /// The waypoints on the locator bar, the farthest first; `None` when the server tracks none.
    pub(super) fn locator_dots(&self) -> Option<Vec<Dot<'_>>> {
        if self.waypoints.is_empty() {
            return None;
        }
        let Some(view) = &self.name_view else {
            return Some(Vec::new());
        };
        let partial = self.partial_tick();
        let eyes: HashMap<Uuid, DVec3> = self
            .entities
            .iter()
            .filter(|entity| {
                self.waypoints
                    .stands_for(entity.uuid, entity.pos(1.0).floor().as_ivec3())
            })
            .map(|entity| (entity.uuid, entity.eye_exact(partial)))
            .collect();
        let (camera, yaw) = view.place();
        let dots = self
            .waypoints
            .farthest_first(self.player.feet())
            .into_iter()
            .filter(|(waypoint, _)| waypoint.id != WaypointId::Entity(self.uuid))
            .filter_map(|(waypoint, distance_squared)| {
                let entity = match &waypoint.id {
                    WaypointId::Entity(uuid) => eyes.get(uuid).copied(),
                    WaypointId::Named(_) => None,
                };
                let angle = waypoint.yaw_to_camera(camera, yaw, entity);
                shows(angle).then(|| Dot {
                    angle,
                    distance: distance_squared.nearest_as::<f32>().sqrt(),
                    style: &waypoint.style,
                    color: waypoint.shown_color(),
                    arrow: arrow(view, waypoint, entity),
                })
            })
            .collect();
        Some(dots)
    }
}
