//! What F3's charts are fed: each frame's time, and each tick the ping
//! (`PingDebugMonitor`), the bytes received (`BandwidthDebugMonitor`) and
//! the server's tick times, off the integrated server or, asked for with
//! `ServerboundDebugSubscriptionRequestPacket`, a remote one.

use std::sync::OnceLock;
use std::time::Instant;

use miraculix::cast::Cast;

use crate::game::InWorld;

/// `Util.getMillis`: a monotonic clock in ms.
fn millis() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .saturating_as::<i64>()
}

impl InWorld {
    /// `Minecraft.renderFrame`'s `logFrameDuration`.
    pub(in crate::game) fn log_frame_duration(&mut self, nanos: i64) {
        self.debug.charts_mut().frame_time.log([nanos]);
    }

    /// One client tick of the charts' feeds, paused or not.
    pub(in crate::game) fn tick_debug_charts(&mut self) {
        let (_, fps, network) = self.debug.shown_charts();
        let session = &self.joined.session;
        if network {
            session.send_ping_request(millis());
        }
        let charts = self.debug.charts_mut();
        if let Some(wanted) = charts.subscription(fps) {
            session.send_debug_subscriptions(wanted);
        }
        charts.log_received(session.stats().totals().bytes);
        if let Some(server) = &self.joined.server {
            for sample in server.tick_samples(&mut charts.server_ticks) {
                charts.tick_time.log(sample);
            }
        }
    }

    /// `PingDebugMonitor.onPongReceived`.
    pub(in crate::game) fn receive_pong(&mut self, sent: i64) {
        let trip = millis().saturating_sub(sent);
        self.debug.charts_mut().ping.log([trip]);
    }

    /// `DebugScreenOverlay.logRemoteSample`: a remote server's tick; the
    /// integrated server's are read off it.
    pub(in crate::game) fn receive_tick_sample(&mut self, sample: &[i64]) {
        if self.joined.is_integrated() {
            return;
        }
        let mut full = [0; melon_gui::hud::debug_charts::tick::DIMENSIONS];
        for (to, from) in full.iter_mut().zip(sample) {
            *to = *from;
        }
        self.debug.charts_mut().tick_time.log(full);
    }
}
