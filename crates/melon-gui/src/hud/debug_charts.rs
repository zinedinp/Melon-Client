//! F3's charts (vanilla `client/gui/components/debugchart`): frame and tick
//! times (F3 + 2), ping and bandwidth (F3 + 3), the profiler's pie (F3 + 1).

use std::collections::VecDeque;

use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::math::{argb, cos, sin};
use miraculix::cast::Cast;

use crate::text::font::Font;

/// `LocalSampleLogger.CAPACITY`.
const CAPACITY: usize = 240;
/// `AbstractDebugChart.CHART_HEIGHT`.
const CHART_HEIGHT: f32 = 60.0;
const LINE_HEIGHT: f32 = 9.0;
const BACKGROUND: u32 = 0x9050_5050;
const LABEL: u32 = 0xFFE0_E0E0;
const WHITE: u32 = 0xFFFF_FFFF;
const GREEN: u32 = 0xFF00_FF00;
const YELLOW: u32 = 0xFFFF_FF00;
const RED: u32 = 0xFFFF_0000;
const CYAN: u32 = 0xFF00_FFFF;

/// `TpsDebugDimensions`, the indices of a tick sample.
pub mod tick {
    pub const FULL_TICK: usize = 0;
    pub const TICK_SERVER_METHOD: usize = 1;
    pub const SCHEDULED_TASKS: usize = 2;
    pub const IDLE: usize = 3;
    pub const DIMENSIONS: usize = 4;
}

/// `LocalSampleLogger`: the last [`CAPACITY`] samples of `D` values.
pub struct SampleLog<const D: usize>(VecDeque<[i64; D]>);

impl<const D: usize> Default for SampleLog<D> {
    fn default() -> Self {
        Self(VecDeque::with_capacity(CAPACITY))
    }
}

impl<const D: usize> SampleLog<D> {
    /// `logFullSample`.
    pub fn log(&mut self, sample: [i64; D]) {
        if self.0.len() == CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back(sample);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn get(&self, index: usize, dimension: usize) -> i64 {
        self.0.get(index).map_or(0, |s| s[dimension])
    }

    pub fn reset(&mut self) {
        self.0.clear();
    }
}

melon_core::bits! {
    /// Which charts F3 + 1 to 3 asked for.
    enum Chart {
        Profiler,
        Fps,
        Network,
    }
}

/// `DebugScreenOverlay`'s loggers, chart switches and the pie's path.
#[derive(Default)]
pub struct DebugCharts {
    pub frame_time: SampleLog<1>,
    pub tick_time: SampleLog<{ tick::DIMENSIONS }>,
    pub ping: SampleLog<1>,
    pub bandwidth: SampleLog<1>,
    shown: melon_core::bits::Bits<Chart>,
    /// `ProfilerPieChart.profilerTreePath` below `root`: the phase looked into.
    pie_path: Option<String>,
    /// `BandwidthDebugMonitor`: the bytes received by the last tick.
    received: Option<u64>,
    /// `ClientDebugSubscriber.remoteSubscriptions`: the tick time asked for.
    subscribed: bool,
    /// The integrated server's ticks already logged.
    pub server_ticks: i32,
}

/// What the charts read off the game while they show.
#[derive(Default)]
pub struct ChartContext {
    /// `TickRateManager.millisecondsPerTick`; 0 without a level.
    pub mspt: f32,
    /// `Minecraft.getSingleplayerServer() != null` and `isLocalServer`.
    pub local_server: bool,
    /// `Minecraft.getConnection() != null`.
    pub connected: bool,
    /// The framerate limit in force, if any.
    pub framerate_limit: Option<u32>,
    /// The frame's smoothed CPU phases and their total, in ms; only while
    /// the pie shows.
    pub profile: Option<(f32, Vec<(&'static str, f32)>)>,
}

impl DebugCharts {
    /// `toggleProfilerChart` and the like: on, or off when F3 already
    /// shows it; whether F3 must open.
    fn toggle(&mut self, chart: Chart, overlay: bool) -> bool {
        let on = !overlay || !self.shown.on(chart);
        self.shown.set(chart, on);
        on
    }

    /// `toggleProfilerChart`; whether F3 must open.
    pub fn toggle_profiler(&mut self, overlay: bool) -> bool {
        self.toggle(Chart::Profiler, overlay)
    }

    /// `toggleFpsCharts`: hides the network charts.
    pub fn toggle_fps(&mut self, overlay: bool) -> bool {
        let on = self.toggle(Chart::Fps, overlay);
        if on {
            self.shown.set(Chart::Network, false);
        }
        on
    }

    /// `toggleNetworkCharts`: hides the FPS charts.
    pub fn toggle_network(&mut self, overlay: bool) -> bool {
        let on = self.toggle(Chart::Network, overlay);
        if on {
            self.shown.set(Chart::Fps, false);
        }
        on
    }

    /// `renderProfilerChart` and the like, whether F3 is open or not.
    #[must_use]
    pub fn asked(&self) -> (bool, bool, bool) {
        (
            self.shown.on(Chart::Profiler),
            self.shown.on(Chart::Fps),
            self.shown.on(Chart::Network),
        )
    }

    /// `BandwidthDebugMonitor.tick`: the bytes received since the last
    /// tick, of `total` so far.
    pub fn log_received(&mut self, total: u64) {
        let since = total.saturating_sub(self.received.unwrap_or(total));
        self.received = Some(total);
        self.bandwidth.log([since.saturating_as::<i64>()]);
    }

    /// `ClientDebugSubscriber.tick`: the tick time is wanted while the FPS
    /// charts show; `Some` when that changed and must be sent.
    pub fn subscription(&mut self, fps_shown: bool) -> Option<bool> {
        (self.subscribed != fps_shown).then(|| {
            self.subscribed = fps_shown;
            fps_shown
        })
    }

    /// `reset`: what came from the server.
    pub fn reset(&mut self) {
        self.tick_time.reset();
        self.ping.reset();
        self.bandwidth.reset();
    }

    /// `ProfilerPieChart.profilerPieChartKeyPress`: 0 goes back up, `n`
    /// into the `n`th slice.
    pub fn pie_key(&mut self, digit: u8, profile: (f32, &[(&'static str, f32)])) {
        if digit == 0 {
            self.pie_path = None;
            return;
        }
        let slices = pie_slices(self.pie_path.as_deref(), profile);
        if let Some(slice) = slices.get(usize::from(digit))
            && slice.name != UNSPECIFIED
            && self.pie_path.is_none()
        {
            self.pie_path = Some(slice.name.clone());
        }
    }

    /// `DebugScreenOverlay.extractRenderState`'s charts, at the bottom of a
    /// GUI `width` × `height`.
    pub(crate) fn draw(
        &self,
        paint: &mut ChartPaint<'_>,
        context: &ChartContext,
        (width, height): (f32, f32),
    ) {
        let mut pie_bottom = 10.0;
        let max_width = (width / 2.0).floor();
        let chart_width = (CAPACITY + 2).nearest_as::<f32>().min(max_width);
        if self.shown.on(Chart::Fps) {
            fps_chart(
                paint,
                &self.frame_time,
                context.framerate_limit,
                0.0,
                chart_width,
                height,
            );
            if !self.tick_time.is_empty() {
                tps_chart(
                    paint,
                    &self.tick_time,
                    context.mspt,
                    width - chart_width,
                    chart_width,
                    height,
                );
            }
            pie_bottom = CHART_HEIGHT + LINE_HEIGHT;
        }
        if self.shown.on(Chart::Network) && context.connected {
            if !context.local_server {
                bandwidth_chart(paint, &self.bandwidth, 0.0, chart_width, height);
            }
            ping_chart(paint, &self.ping, width - chart_width, chart_width, height);
            pie_bottom = CHART_HEIGHT + LINE_HEIGHT;
        }
        if self.shown.on(Chart::Profiler)
            && let Some((total, phases)) = &context.profile
        {
            pie_chart(
                paint,
                self.pie_path.as_deref(),
                (*total, phases),
                (width, height - pie_bottom),
            );
        }
    }
}

/// What the charts draw with.
pub(crate) struct ChartPaint<'a> {
    pub draw_list: &'a mut DrawList,
    pub font: &'a Font,
    pub font_textures: &'a [TextureId],
    pub white: TextureId,
}

impl ChartPaint<'_> {
    /// `GuiGraphics.fill(x0, y0, x1, y1)`.
    fn fill(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), color: u32) {
        self.draw_list.push_rect(
            self.white,
            [x0, y0, x1 - x0, y1 - y0],
            [0.0, 0.0, 1.0, 1.0],
            argb(color),
        );
    }

    /// `horizontalLine`: `x0` to `x1` inclusive.
    fn h_line(&mut self, x0: f32, x1: f32, y: f32, color: u32) {
        self.fill((x0, y), (x1 + 1.0, y + 1.0), color);
    }

    /// `verticalLine`: between `y0` and `y1`, both left out.
    fn v_line(&mut self, x: f32, y0: f32, y1: f32, color: u32) {
        self.fill((x, y0 + 1.0), (x + 1.0, y1), color);
    }

    /// `GuiGraphics.text` with its shadow.
    fn text(&mut self, text: &str, x: f32, y: f32, color: u32) {
        self.font
            .push_text(self.draw_list, self.font_textures, text, x, y, argb(color));
    }

    fn width(&self, text: &str) -> f32 {
        self.font.text_width(text)
    }

    /// `extractStringWithShade`.
    fn shaded(&mut self, text: &str, x: f32, y: f32) {
        let width = self.width(text);
        self.fill((x, y), (x + width + 1.0, y + LINE_HEIGHT), BACKGROUND);
        self.font.push_text_flat(
            self.draw_list,
            self.font_textures,
            text,
            x + 1.0,
            y + 1.0,
            argb(LABEL),
        );
    }

    /// A triangle (as a quad with its last corner twice).
    fn triangle(&mut self, corners: [[f32; 2]; 3], color: u32) {
        let [a, b, c] = corners;
        self.draw_list
            .push_quad(self.white, [a, b, c, c], [[0.0; 2]; 4], argb(color));
    }

    fn quad(&mut self, corners: [[f32; 2]; 4], color: u32) {
        self.draw_list
            .push_quad(self.white, corners, [[0.0; 2]; 4], argb(color));
    }
}

/// `ARGB.srgbLerp`: each channel by `Mth.lerpInt`.
fn lerp_color(t: f32, from: u32, to: u32) -> u32 {
    (0..4).fold(0, |color, i| {
        let shift = 8 * i;
        let a = ((from >> shift) & 0xFF).wrapping_as::<i32>();
        let b = ((to >> shift) & 0xFF).wrapping_as::<i32>();
        let channel = a
            + (t * (b - a).nearest_as::<f32>())
                .floor()
                .saturating_as::<i32>();
        color | (channel.clamp(0, 255).unsigned_abs() << shift)
    })
}

/// `AbstractDebugChart.getSampleColor` over three stops.
fn ramp(sample: f64, stops: [(f64, u32); 3]) -> u32 {
    let [(min, low), (mid, middle), (max, high)] = stops;
    let sample = sample.clamp(min, max);
    if sample < mid {
        lerp_color(
            ((sample - min) / (mid - min)).nearest_as::<f32>(),
            low,
            middle,
        )
    } else {
        lerp_color(
            ((sample - mid) / (max - mid)).nearest_as::<f32>(),
            middle,
            high,
        )
    }
}

fn round_px(value: f64) -> f32 {
    value.round().nearest_as::<f32>()
}

fn millis(nanos: f64) -> f64 {
    nanos / 1_000_000.0
}

fn ms_label(ms: f64) -> String {
    format!("{} ms", ms.round().saturating_as::<i64>())
}

/// `extractAdditionalSampleBars(paint, bottom, x, index)`.
type ExtraBars<'a> = &'a dyn Fn(&mut ChartPaint<'_>, f32, f32, usize);

/// One chart: how a sample is read, drawn and named.
struct ChartKind<'a, const D: usize> {
    log: &'a SampleLog<D>,
    height: &'a dyn Fn(f64) -> f32,
    color: &'a dyn Fn(i64) -> u32,
    label: &'a dyn Fn(f64) -> String,
    /// `getValueForAggregation`.
    aggregate: &'a dyn Fn(usize) -> i64,
    /// `extractAdditionalSampleBars`.
    extra_bars: Option<ExtraBars<'a>>,
}

/// `AbstractDebugChart.extractRenderState` without its extra lines.
fn chart_frame<const D: usize>(
    paint: &mut ChartPaint<'_>,
    kind: &ChartKind<'_, D>,
    left: f32,
    width: f32,
    bottom: f32,
) {
    let top = bottom - CHART_HEIGHT;
    paint.fill((left, top), (left + width, bottom), BACKGROUND);
    let start = CAPACITY.saturating_sub((width - 2.0).max(0.0).saturating_as::<usize>());
    let count = kind.log.len().saturating_sub(start);
    let (mut min, mut max, mut sum) = (i64::MAX, i64::MIN, 0_i64);
    for i in 0..count {
        let x = left + i.nearest_as::<f32>() + 1.0;
        let index = start + i;
        let value = (kind.aggregate)(index);
        min = min.min(value);
        max = max.max(value);
        sum = sum.saturating_add(value);
        let sample = kind.log.get(index, 0);
        let height = (kind.height)(sample.nearest_as::<f64>());
        paint.fill(
            (x, bottom - height),
            (x + 1.0, bottom),
            (kind.color)(sample),
        );
        if let Some(extra) = kind.extra_bars {
            extra(paint, bottom, x, index);
        }
    }
    paint.h_line(left, left + width - 1.0, top, WHITE);
    paint.h_line(left, left + width - 1.0, bottom - 1.0, WHITE);
    paint.v_line(left, top, bottom, WHITE);
    paint.v_line(left + width - 1.0, top, bottom, WHITE);
    if count > 0 {
        let label_y = top - LINE_HEIGHT;
        let min_text = format!("{} min", (kind.label)(min.nearest_as::<f64>()));
        let avg = sum.nearest_as::<f64>() / count.nearest_as::<f64>();
        let avg_text = format!("{} avg", (kind.label)(avg));
        let max_text = format!("{} max", (kind.label)(max.nearest_as::<f64>()));
        paint.text(&min_text, left + 2.0, label_y, LABEL);
        let centre = left + (width / 2.0).floor();
        let avg_x = centre - (paint.width(&avg_text) / 2.0).floor();
        paint.text(&avg_text, avg_x, label_y, LABEL);
        let max_x = left + width - paint.width(&max_text) - 2.0;
        paint.text(&max_text, max_x, label_y, LABEL);
    }
}

/// `FpsDebugChart`: frame times, 30 and 60 fps marked, the limit in cyan.
fn fps_chart(
    paint: &mut ChartPaint<'_>,
    log: &SampleLog<1>,
    limit: Option<u32>,
    left: f32,
    width: f32,
    bottom: f32,
) {
    // `CHART_TOP_VALUE`: 30 fps.
    let height = |nanos: f64| round_px(millis(nanos) * 60.0 / (1000.0 / 30.0));
    let color = |nanos: i64| {
        ramp(
            millis(nanos.nearest_as::<f64>()),
            [(0.0, GREEN), (28.0, YELLOW), (56.0, RED)],
        )
    };
    let label = |nanos: f64| ms_label(millis(nanos));
    let aggregate = |i: usize| log.get(i, 0);
    let kind = ChartKind {
        log,
        height: &height,
        color: &color,
        label: &label,
        aggregate: &aggregate,
        extra_bars: None,
    };
    chart_frame(paint, &kind, left, width, bottom);
    paint.shaded("30 fps", left + 1.0, bottom - CHART_HEIGHT + 1.0);
    paint.shaded("60 fps", left + 1.0, bottom - 30.0 + 1.0);
    paint.h_line(left, left + width - 1.0, bottom - 30.0, WHITE);
    if let Some(limit) = limit.filter(|&l| l > 0 && l <= 250) {
        let y = bottom - height(1.0e9 / f64::from(limit)) - 1.0;
        paint.h_line(left, left + width - 1.0, y, CYAN);
    }
}

/// `TpsDebugChart`: tick times against the tick rate, split into the tick
/// method, the tasks and the rest.
fn tps_chart(
    paint: &mut ChartPaint<'_>,
    log: &SampleLog<{ tick::DIMENSIONS }>,
    mspt: f32,
    left: f32,
    width: f32,
    bottom: f32,
) {
    let per_tick = f64::from(mspt);
    let height = |nanos: f64| round_px(millis(nanos) * 60.0 / per_tick);
    let color = |nanos: i64| {
        let ms = millis(nanos.nearest_as::<f64>());
        ramp(
            ms,
            [
                (per_tick, GREEN),
                (per_tick * 1.125, YELLOW),
                (per_tick * 1.25, RED),
            ],
        )
    };
    let label = |nanos: f64| ms_label(millis(nanos));
    let aggregate = |i: usize| log.get(i, tick::FULL_TICK) - log.get(i, tick::IDLE);
    let extra = |paint: &mut ChartPaint<'_>, bottom: f32, x: f32, i: usize| {
        let method = log.get(i, tick::TICK_SERVER_METHOD);
        let tasks = log.get(i, tick::SCHEDULED_TASKS);
        let other = log.get(i, tick::FULL_TICK) - log.get(i, tick::IDLE) - method - tasks;
        let [method_h, tasks_h, other_h] =
            [method, tasks, other].map(|n| height(n.nearest_as::<f64>()));
        paint.fill((x, bottom - method_h), (x + 1.0, bottom), 0xFF99_1111);
        paint.fill(
            (x, bottom - method_h - tasks_h),
            (x + 1.0, bottom - method_h),
            0xFFBA_995F,
        );
        paint.fill(
            (x, bottom - other_h - tasks_h - method_h),
            (x + 1.0, bottom - tasks_h - method_h),
            0xFF5F_0E8C,
        );
    };
    let kind = ChartKind {
        log,
        height: &height,
        color: &color,
        label: &label,
        aggregate: &aggregate,
        extra_bars: Some(&extra),
    };
    chart_frame(paint, &kind, left, width, bottom);
    let tps = 1000.0 / mspt;
    paint.shaded(
        &format!("{tps:.1} tps"),
        left + 1.0,
        bottom - CHART_HEIGHT + 1.0,
    );
}

/// `PingDebugChart`: round trips up to 500 ms.
fn ping_chart(paint: &mut ChartPaint<'_>, log: &SampleLog<1>, left: f32, width: f32, bottom: f32) {
    let height = |ms: f64| round_px(ms * 60.0 / 500.0);
    let color = |ms: i64| {
        ramp(
            ms.nearest_as::<f64>(),
            [(0.0, GREEN), (250.0, YELLOW), (500.0, RED)],
        )
    };
    let label = ms_label;
    let aggregate = |i: usize| log.get(i, 0);
    let kind = ChartKind {
        log,
        height: &height,
        color: &color,
        label: &label,
        aggregate: &aggregate,
        extra_bars: None,
    };
    chart_frame(paint, &kind, left, width, bottom);
    paint.shaded("500 ms", left + 1.0, bottom - CHART_HEIGHT + 1.0);
}

const KIB: f64 = 1024.0;
const MIB: f64 = 1_048_576.0;

/// `BandwidthDebugChart.toDisplayStringInternal`.
fn bytes_per_second(rate: f64) -> String {
    if rate >= MIB {
        format!("{:.1} MiB/s", rate / MIB)
    } else if rate >= KIB {
        format!("{:.1} KiB/s", rate / KIB)
    } else {
        format!("{} B/s", rate.floor().saturating_as::<i64>())
    }
}

/// `getSampleHeightInternal`: logarithmic up to 1 MiB/s.
fn bandwidth_height(rate: f64) -> f32 {
    round_px((rate + 1.0).ln() * 60.0 / MIB.ln())
}

/// `BandwidthDebugChart`: bytes received per tick, as per second.
fn bandwidth_chart(
    paint: &mut ChartPaint<'_>,
    log: &SampleLog<1>,
    left: f32,
    width: f32,
    bottom: f32,
) {
    let per_second = |per_tick: f64| per_tick * 20.0;
    let height = |per_tick: f64| bandwidth_height(per_second(per_tick));
    let color = |per_tick: i64| {
        let rate = per_second(per_tick.nearest_as::<f64>());
        ramp(
            rate,
            [(0.0, CYAN), (8192.0, 0xFFA0_A0FF), (1.048_576e7, RED)],
        )
    };
    let label = |per_tick: f64| bytes_per_second(per_second(per_tick));
    let aggregate = |i: usize| log.get(i, 0);
    let kind = ChartKind {
        log,
        height: &height,
        color: &color,
        label: &label,
        aggregate: &aggregate,
        extra_bars: None,
    };
    chart_frame(paint, &kind, left, width, bottom);
    for rate in [64.0, 1024.0, 16384.0] {
        let y = bottom - bandwidth_height(rate);
        paint.shaded(&bytes_per_second(rate), left + 1.0, y + 1.0);
        paint.h_line(left, left + width - 1.0, y, WHITE);
    }
    let y = bottom - bandwidth_height(MIB);
    paint.shaded(&bytes_per_second(MIB), left + 1.0, y + 1.0);
}

const UNSPECIFIED: &str = "unspecified";

/// `ResultField`: a slice of the pie.
#[derive(Debug, PartialEq)]
struct Slice {
    name: String,
    /// Of its parent, and of the whole frame.
    percentage: f64,
    global: f64,
}

impl Slice {
    /// `ResultField.getColor`.
    fn color(&self) -> u32 {
        (java_hash(&self.name).cast_unsigned() & 0x00AA_AAAA).wrapping_add(0xFF44_4444)
    }
}

/// `String.hashCode`.
fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// `FilledProfileResults.getTimes`: the node first, then its children by
/// share, the time they leave unaccounted as `unspecified`. Melon's phases
/// have no children.
fn pie_slices(path: Option<&str>, (total, phases): (f32, &[(&'static str, f32)])) -> Vec<Slice> {
    let global = f64::from(phases.iter().map(|&(_, ms)| ms).sum::<f32>().max(total));
    if global <= 0.0 {
        return Vec::new();
    }
    let (name, own, children): (String, f64, Vec<(String, f64)>) = match path {
        None => (
            "root".to_owned(),
            global,
            phases
                .iter()
                .map(|&(name, ms)| (name.to_owned(), f64::from(ms)))
                .collect(),
        ),
        Some(phase) => {
            let ms = phases
                .iter()
                .find(|&&(n, _)| n == phase)
                .map_or(0.0, |&(_, ms)| f64::from(ms));
            (format!("root.{phase}"), ms, Vec::new())
        }
    };
    let accounted: f64 = children.iter().map(|(_, ms)| ms).sum();
    let whole = accounted.max(own);
    let mut slices: Vec<Slice> = children
        .into_iter()
        .map(|(name, ms)| Slice {
            name,
            percentage: ms * 100.0 / whole,
            global: ms * 100.0 / global,
        })
        .collect();
    if whole > accounted && whole > 0.0 {
        let left = whole - accounted;
        slices.push(Slice {
            name: UNSPECIFIED.to_owned(),
            percentage: left * 100.0 / whole,
            global: left * 100.0 / global,
        });
    }
    slices.sort_by(|a, b| {
        b.percentage
            .total_cmp(&a.percentage)
            .then_with(|| b.name.cmp(&a.name))
    });
    slices.insert(
        0,
        Slice {
            name,
            percentage: 100.0,
            global: own * 100.0 / global,
        },
    );
    slices
}

/// `ProfilerPieChart.RADIUS`.
const RADIUS: f32 = 105.0;

/// `ProfilerPieChart.extractRenderState` and `GuiProfilerChartRenderer`:
/// the pie in the bottom right above `bottom`, its slices listed under it.
fn pie_chart(
    paint: &mut ChartPaint<'_>,
    path: Option<&str>,
    profile: (f32, &[(&'static str, f32)]),
    (width, bottom): (f32, f32),
) {
    let mut slices = pie_slices(path, profile);
    if slices.is_empty() {
        return;
    }
    let node = slices.remove(0);
    let centre_x = width - 130.0 - 10.0;
    let (left, right) = (centre_x - 130.0, centre_x + 130.0);
    let bottom = bottom - 5.0;
    let text_top = bottom - slices.len().nearest_as::<f32>() * LINE_HEIGHT;
    let centre_y = text_top - 62.0 - 5.0;
    let global = format!("{:.2}%", node.global);
    let name_top = centre_y - 62.0;
    paint.fill(
        (left - 5.0, name_top - 5.0),
        (right + 5.0, bottom + 5.0),
        BACKGROUND,
    );
    pie(paint, &slices, (f32::midpoint(left, right), centre_y));
    let mut first = String::new();
    if node.name != UNSPECIFIED && node.name != "root" {
        first.push_str("[0] ");
    }
    first.push_str(&node.name);
    paint.text(&first, left, name_top, WHITE);
    let global_x = right - paint.width(&global);
    paint.text(&global, global_x, name_top, WHITE);
    for (i, slice) in slices.iter().enumerate() {
        let y = text_top + i.nearest_as::<f32>() * LINE_HEIGHT;
        let color = slice.color();
        let label = if slice.name == UNSPECIFIED {
            format!("[?] {}", slice.name)
        } else {
            format!("[{}] {}", i + 1, slice.name)
        };
        paint.text(&label, left, y, color);
        let share = format!("{:.2}%", slice.percentage);
        let share_x = right - 50.0 - paint.width(&share);
        paint.text(&share, share_x, y, color);
        let global = format!("{:.2}%", slice.global);
        let global_x = right - paint.width(&global);
        paint.text(&global, global_x, y, color);
    }
}

/// `GuiProfilerChartRenderer.renderToTexture`: a flat ellipse, its front
/// rim 10 deep in the slice's colour at half brightness.
fn pie(paint: &mut ChartPaint<'_>, slices: &[Slice], (cx, cy): (f32, f32)) {
    let edge = |percent: f64| {
        let dir = (percent * std::f64::consts::TAU / 100.0).nearest_as::<f32>();
        [cx + sin(dir) * RADIUS, cy + cos(dir) * RADIUS * 0.5]
    };
    let mut rims = Vec::new();
    let mut done = 0.0;
    for slice in slices {
        let from = done;
        done += slice.percentage;
        let steps = (slice.percentage / 4.0).floor().saturating_as::<u32>() + 1;
        let color = slice.color() | 0xFF00_0000;
        let at = |j: u32| edge(from + slice.percentage * f64::from(j) / f64::from(steps));
        for j in (1..=steps).rev() {
            let (a, b) = (at(j), at(j - 1));
            paint.triangle([[cx, cy], a, b], color);
            if f32::midpoint(a[1], b[1]) >= cy {
                rims.push((
                    [a, [a[0], a[1] + 10.0], [b[0], b[1] + 10.0], b],
                    half(color),
                ));
            }
        }
    }
    for (corners, color) in rims {
        paint.quad(corners, color);
    }
}

/// `ARGB.multiply` by `0xFF808080`.
fn half(color: u32) -> u32 {
    (0..4).fold(0, |out, i| {
        let shift = 8 * i;
        let channel = (color >> shift) & 0xFF;
        let factor = if i == 3 { 0xFF } else { 0x80 };
        out | ((channel * factor / 255) << shift)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logs_keep_the_last_240() {
        let mut log = SampleLog::<1>::default();
        for i in 0..300 {
            log.log([i]);
        }
        assert_eq!((log.len(), log.get(0, 0), log.get(239, 0)), (240, 60, 299));
    }

    #[test]
    fn colours_ramp_through_the_middle_as_vanilla_lerps() {
        let stops = [(0.0, GREEN), (28.0, YELLOW), (56.0, RED)];
        assert_eq!(ramp(0.0, stops), GREEN);
        assert_eq!(ramp(28.0, stops), YELLOW);
        assert_eq!(ramp(100.0, stops), RED);
        assert_eq!(ramp(14.0, stops), 0xFF7F_FF00);
    }

    #[test]
    fn the_pie_lists_the_phases_by_share_with_the_rest_unspecified() {
        let phases = [("tick", 3.0), ("render", 6.0)];
        let slices = pie_slices(None, (10.0, &phases));
        let names: Vec<&str> = slices.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["root", "render", "tick", UNSPECIFIED]);
        assert!((slices[1].percentage - 60.0).abs() < 1e-9);
        let inside = pie_slices(Some("render"), (10.0, &phases));
        assert_eq!(inside[0].name, "root.render");
        assert!((inside[0].global - 60.0).abs() < 1e-9);
        assert_eq!(inside[1].name, UNSPECIFIED);
    }

    #[test]
    fn a_chart_shown_with_f3_closed_opens_f3_and_shows_on() {
        let mut charts = DebugCharts::default();
        assert!(charts.toggle_fps(false));
        assert!(!charts.toggle_fps(true), "pressed again with F3 open: off");
        assert!(charts.toggle_network(true));
        assert!(charts.toggle_fps(true));
        assert_eq!(
            charts.asked(),
            (false, true, false),
            "one bottom pair at a time"
        );
    }

    #[test]
    fn slice_colours_follow_the_name_s_java_hash() {
        assert_eq!(java_hash("tick"), 3_559_837);
        let slice = Slice {
            name: "tick".into(),
            percentage: 0.0,
            global: 0.0,
        };
        assert_eq!(slice.color(), (0x0036_519D_u32 & 0x00AA_AAAA) + 0xFF44_4444);
    }
}
