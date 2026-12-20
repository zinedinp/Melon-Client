//! `ClientPacketListener.handleMovePlayer`: the server moves the player.

use glam::DVec3;

use crate::game::InWorld;
use melon_core::math::angle;
use melon_net::Teleport;
use melon_net::play::game::LookAt;
use miraculix::cast::Cast;
use std::fmt::Write as _;

impl InWorld {
    /// `handleMovePlayer`, with its relative flags for position, rotation
    /// and motion; the teleport is accepted unless it already was.
    pub(in crate::game) fn teleport(&mut self, t: &Teleport) {
        self.predictions.on_teleport();
        self.positioned_in_new_level();
        if self.entities.own_vehicle().is_none() {
            let feet = self.player.feet();
            let old_yaw = self.player.y_rot();
            let old_pitch = self.player.pitch();
            let new_yaw = if t.relative & Teleport::YAW != 0 {
                old_yaw + t.yaw
            } else {
                t.yaw
            };
            let new_pitch = if t.relative & Teleport::PITCH != 0 {
                old_pitch + t.pitch
            } else {
                t.pitch
            }
            .clamp(-90.0, 90.0);
            let mut velocity = self.player.velocity();
            if t.relative & Teleport::ROTATE_DELTA != 0 {
                velocity = rotate_motion(velocity, old_yaw - new_yaw, old_pitch - new_pitch);
            }
            let (x, y, z) = t.pos;
            if melon_core::probe::enabled() {
                self.probe_teleport(t, feet);
            }
            self.player.teleport(
                DVec3::new(
                    t.resolve(Teleport::X, feet.x, x),
                    t.resolve(Teleport::Y, feet.y, y),
                    t.resolve(Teleport::Z, feet.z, z),
                ),
                DVec3::new(
                    t.resolve(Teleport::DELTA_X, velocity.x, t.delta[0]),
                    t.resolve(Teleport::DELTA_Y, velocity.y, t.delta[1]),
                    t.resolve(Teleport::DELTA_Z, velocity.z, t.delta[2]),
                ),
                DVec3::new(
                    t.resolve(Teleport::X, self.player.prev_feet().x, x),
                    t.resolve(Teleport::Y, self.player.prev_feet().y, y),
                    t.resolve(Teleport::Z, self.player.prev_feet().z, z),
                ),
            );
            self.player.set_look(new_yaw, new_pitch);
        }
        if !t.acked {
            let feet = self.player.feet();
            self.joined.session.send_accept_teleport(
                t.id,
                (feet.x, feet.y, feet.z),
                self.player.y_rot(),
                self.player.pitch(),
            );
        }
        self.sent.input_dirty = true;
        self.abort_destroy();
    }

    /// `ClientPacketListener.handleRotatePlayer`: the look set, relative per
    /// axis, and answered with the new look.
    pub(in crate::game) fn rotate_player(&mut self, yaw: (f32, bool), pitch: (f32, bool)) {
        let (old_yaw, old_pitch) = (self.player.y_rot(), self.player.pitch());
        let new_yaw = if yaw.1 { old_yaw + yaw.0 } else { yaw.0 };
        let new_pitch = if pitch.1 {
            old_pitch + pitch.0
        } else {
            pitch.0
        }
        .clamp(-90.0, 90.0);
        self.player.set_look(new_yaw, new_pitch);
        self.joined
            .session
            .send_rotation(self.player.y_rot(), self.player.pitch(), false, false);
    }

    /// `ClientPacketListener.handleLookAt` into `Entity.lookAt`.
    pub(in crate::game) fn look_at(&mut self, look: &LookAt) {
        let target = look
            .entity
            .and_then(|(id, eyes)| {
                if id == self.entities.own_id() {
                    return Some(if eyes {
                        self.player.tick_eye()
                    } else {
                        self.player.feet()
                    });
                }
                let entity = self.entities.get(id)?;
                Some(if eyes {
                    entity.eye_exact(1.0)
                } else {
                    entity.pos(1.0)
                })
            })
            .unwrap_or_else(|| DVec3::from_array(look.target));
        let from = if look.from_eyes {
            self.player.tick_eye()
        } else {
            self.player.feet()
        };
        let d = target - from;
        let horizontal = (d.x * d.x + d.z * d.z).sqrt();
        let to_degrees = |radians: f64| radians * 180.0 / f64::from(angle::PI);
        let pitch =
            angle::wrap_degrees((-to_degrees(angle::atan2(d.y, horizontal))).nearest_as::<f32>());
        let yaw =
            angle::wrap_degrees(to_degrees(angle::atan2(d.z, d.x)).nearest_as::<f32>() - 90.0);
        self.player.set_look(yaw, pitch);
    }

    /// The probe's notes of teleport `t` from `feet`; and of the blocks
    /// around where it pins the player, when the server holds them in place.
    fn probe_teleport(&self, t: &Teleport, feet: DVec3) {
        let (x, y, z) = t.pos;
        let (from, rel) = (feet, t.relative);
        melon_core::probe::note(
            "teleport",
            format!(
                "to=({x:.2},{y:.2},{z:.2}) {}",
                melon_core::probe::relative_flags(rel)
            ),
            || {
                format!(
                    "id={} from={from:?} delta={:?} dist={:.4} on_ground={} handler=game-thread apply then accept_teleportation",
                    t.id,
                    t.delta,
                    from.distance(DVec3::new(x, y, z)),
                    self.player.on_ground()
                )
            },
        );
        let now = self.clocks.game_time();
        let last = crate::game::tick::LAST_HOLD.swap(now, std::sync::atomic::Ordering::Relaxed);
        if rel.trailing_zeros() >= 3 && (now - last).abs() > 100 {
            crate::game::tick::HOLD_TRACE_UNTIL
                .store(now + 30, std::sync::atomic::Ordering::Relaxed);
            let level = &self.level;
            melon_core::probe::note("hold", format!("{now}"), || {
                let (bx, by, bz) = (
                    x.floor().saturating_as::<i32>(),
                    y.floor().saturating_as::<i32>(),
                    z.floor().saturating_as::<i32>(),
                );
                let mut cells = String::new();
                for dy in (-1..=3).rev() {
                    for dz in -1..=1 {
                        for dx in -1..=1 {
                            let at = (bx + dx, by + dy, bz + dz);
                            let id = melon_world::physics::block_at(level, at.0, at.1, at.2);
                            if id == 0 {
                                continue;
                            }
                            let boxes: Vec<String> = melon_world::physics::block_shapes(level, at)
                                .map(|b| format!("y{:.3}..{:.3}", b.min.y, b.max.y))
                                .collect();
                            let _ = write!(cells, "\n  {at:?} state={id} {boxes:?}");
                        }
                    }
                }
                format!(
                    "packets of the last 5 s: {}\nwe sent (last 5 s): {}\nour last moves:{}\nmove.log:{}\nblocks around the pin ({x:.2},{y:.2},{z:.2}), y-1..head+1:{cells}",
                    melon_core::probe::recent_packets(5),
                    melon_core::probe::recent_sent(5, melon_net::play::debug::serverbound_name),
                    melon_core::probe::recent_moves(),
                    melon_core::probe::recent_io()
                )
            });
        }
    }
}

/// `Mth.sin` and `Mth.cos` of `(float) Math.toRadians(degrees)`.
fn sin_cos_of_degrees(degrees: f32) -> (f64, f64) {
    let radians = f64::from(degrees).to_radians().nearest_as::<f32>();
    (
        f64::from(angle::sin(radians)),
        f64::from(angle::cos(radians)),
    )
}

/// `Vec3.xRot(pitch).yRot(yaw)`, the angles in degrees: a motion turned
/// with the look.
fn rotate_motion(v: DVec3, yaw: f32, pitch: f32) -> DVec3 {
    let (sin, cos) = sin_cos_of_degrees(pitch);
    let v = DVec3::new(v.x, v.y * cos + v.z * sin, v.z * cos - v.y * sin);
    let (sin, cos) = sin_cos_of_degrees(yaw);
    DVec3::new(v.x * cos + v.z * sin, v.y, v.z * cos - v.x * sin)
}

#[cfg(test)]
mod rotate_tests {
    use super::*;

    #[test]
    fn a_motion_turns_with_the_look() {
        let v = rotate_motion(DVec3::new(0.0, 0.0, 1.0), 90.0, 0.0);
        assert!((v.x - 1.0).abs() < 1e-12 && v.z.abs() < 1e-12);
        assert_eq!(rotate_motion(DVec3::Y, 0.0, 0.0), DVec3::Y);
    }
}
