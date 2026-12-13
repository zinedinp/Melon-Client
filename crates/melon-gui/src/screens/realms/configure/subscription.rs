//! `RealmsSubscriptionTab`: when the subscription started and how long it has left, Extend
//! Subscription, Delete Realm (once expired) and the subscription's note.

use std::time::{SystemTime, UNIX_EPOCH};

use melon_protocol::component::Component;
use melon_services::realms::dto::{RealmsServer, Subscription, SubscriptionType};
use miraculix::cast::Cast;
use uuid::Uuid;

use super::super::common::screen::{COLOR_LIGHT_GRAY, rgb};
use super::super::common::text::{colored, key_component, key_with};
use super::super::main_screen::model::EXTEND_REALMS_URL;
use super::screen::Id;
use crate::screen::ScreenContext;
use crate::text::{self, StyledText};
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::WidgetSet;
use crate::widgets::{Rect, Ui};

/// `RealmsSubscriptionTab.DEFAULT_COMPONENT_WIDTH`, `EXTRA_SPACING`, `DEFAULT_SPACING`.
const COMPONENT_WIDTH: f32 = 200.0;
const EXTRA_SPACING: f32 = 2.0;
const SPACING: f32 = 6.0;
/// `FocusableTextWidget.DEFAULT_PADDING`.
const TEXT_PADDING: f32 = 4.0;
/// `ChatFormatting.GRAY`.
const COLOR_GRAY_FORMAT: u32 = 0xAA_AAAA;
/// The tab's buttons, top to bottom.
pub const BUTTONS: [Id; 2] = [Id::Extend, Id::Delete];

/// `daysLeftPresentation(daysLeft)`: expired, less than a day, else months and days, in gray.
#[must_use]
pub fn days_left_text(days_left: i32, expired: bool) -> Component {
    let gray = |component| colored(component, COLOR_GRAY_FORMAT);
    if days_left < 0 && expired {
        return gray(key_component("mco.configure.world.subscription.expired"));
    }
    if days_left <= 1 {
        return gray(key_component(
            "mco.configure.world.subscription.less_than_a_day",
        ));
    }
    let months = days_left / 30;
    let days = days_left % 30;
    let number = |n: i32| Component::text(n.to_string());
    match (months > 0, days > 0) {
        (true, true) => gray(key_with(
            "mco.configure.world.subscription.remaining.months.days",
            vec![number(months), number(days)],
        )),
        (true, false) => gray(key_with(
            "mco.configure.world.subscription.remaining.months",
            vec![number(months)],
        )),
        (false, true) => gray(key_with(
            "mco.configure.world.subscription.remaining.days",
            vec![number(days)],
        )),
        (false, false) => Component::empty(),
    }
}

/// `updateData`'s note: a snapshot realm's parent world, else `RECURRING_INFO`.
#[must_use]
pub fn info_text(snapshot: bool, parent_world_name: Option<&str>) -> Component {
    match parent_world_name.filter(|_| snapshot) {
        Some(parent) => key_with(
            "mco.snapshot.subscription.info",
            vec![Component::text(parent.to_owned())],
        ),
        None => key_component("mco.configure.world.subscription.recurring.info"),
    }
}

/// `CommonLinks.extendRealms(subscriptionId, profileId, ExtensionReference.NONE)`.
#[must_use]
pub fn extend_url(subscription_id: Option<&str>, profile: Uuid) -> String {
    match subscription_id {
        None => EXTEND_REALMS_URL.to_owned(),
        Some(id) => format!(
            "{EXTEND_REALMS_URL}?subscriptionId={id}&profileId={}",
            profile.simple()
        ),
    }
}

/// `Util.localizedDateFormatter(FormatStyle.MEDIUM)` for the system locale.
#[must_use]
pub fn medium_date(time: SystemTime) -> String {
    let millis = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis().saturating_as::<i64>(),
        Err(before) => -before.duration().as_millis().saturating_as::<i64>(),
    };
    format_medium(
        melon_net::singleplayer::datetime::local(millis),
        &system_locale(),
    )
}

fn system_locale() -> String {
    ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

/// The `MEDIUM` date and time in `locale`: German, US English (also for no locale), else ISO.
fn format_medium(t: melon_net::singleplayer::datetime::Local, locale: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if locale.starts_with("de") {
        format!(
            "{:02}.{:02}.{:04}, {:02}:{:02}:{:02}",
            t.day, t.month, t.year, t.hour, t.minute, t.second
        )
    } else if locale.is_empty() || locale.starts_with("en_US") || locale == "C" || locale == "POSIX"
    {
        let (hour, suffix) = match t.hour {
            0 => (12, "AM"),
            1..=11 => (t.hour, "AM"),
            12 => (12, "PM"),
            h => (h - 12, "PM"),
        };
        let month = MONTHS[t.month.saturating_sub(1).min(11).wrapping_as::<usize>()];
        format!(
            "{month} {}, {}, {hour}:{:02}:{:02}\u{202f}{suffix}",
            t.day, t.year, t.minute, t.second
        )
    } else {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        )
    }
}

/// `RealmsSubscriptionTab`.
#[derive(Debug)]
pub struct SubscriptionTab {
    /// `startDate`: `localPresentation(subscription.startDate())`, in gray.
    start_date: Component,
    /// `daysLeft`.
    days_left: Component,
    /// `RECURRING` says when it renews, the others how long is left.
    recurring: bool,
    /// `subscriptionInfo`'s message.
    info: Component,
    info_lines: Vec<StyledText>,
    /// The grid's top-left.
    origin: (f32, f32),
}

impl SubscriptionTab {
    /// `new RealmsSubscriptionTab(configurationScreen, minecraft, serverData, subscription)`.
    #[must_use]
    pub(crate) fn new(
        server: &RealmsServer,
        subscription: &Subscription,
        snapshot: bool,
        widgets: &mut WidgetSet<Id>,
    ) -> Self {
        let mut tab = Self {
            start_date: colored(
                Component::text(medium_date(subscription.start_date)),
                COLOR_GRAY_FORMAT,
            ),
            days_left: days_left_text(subscription.days_left, server.expired),
            recurring: subscription.kind == SubscriptionType::Recurring,
            info: Component::empty(),
            info_lines: Vec::new(),
            origin: (0.0, 0.0),
        };
        tab.update_data(server, snapshot, widgets);
        tab
    }

    /// `updateData`: Delete only for an expired realm; the note.
    pub(crate) fn update_data(
        &mut self,
        server: &RealmsServer,
        snapshot: bool,
        widgets: &mut WidgetSet<Id>,
    ) {
        widgets.set_enabled(Id::Delete, server.expired);
        self.info = info_text(snapshot, server.parent_world_name.as_deref());
    }

    /// The rows' heights, top to bottom (`rowSpacing(6)` between them).
    fn rows(&self) -> [f32; 11] {
        let info_h = self.info_lines.len().nearest_as::<f32>() * 9.0 + TEXT_PADDING * 2.0;
        [
            9.0,
            9.0,
            EXTRA_SPACING,
            9.0,
            9.0,
            EXTRA_SPACING,
            BUTTON_H,
            EXTRA_SPACING,
            BUTTON_H,
            EXTRA_SPACING,
            info_h,
        ]
    }

    /// The top of each row.
    fn row_tops(&self) -> [f32; 11] {
        let mut y = self.origin.1;
        self.rows().map(|h| {
            let top = y;
            y += h + SPACING;
            top
        })
    }

    /// `doLayout` in `area`.
    pub(crate) fn layout(&mut self, ctx: &ScreenContext, area: Rect, widgets: &mut WidgetSet<Id>) {
        let info = StyledText::from_component(&self.info, ctx.lang);
        self.info_lines = text::wrap(
            &ctx.assets.font,
            &info,
            COMPONENT_WIDTH - TEXT_PADDING * 2.0,
        );
        let rows = self.rows();
        let grid_h = rows.iter().sum::<f32>() + SPACING * (rows.len() - 1).nearest_as::<f32>();
        self.origin = (
            area.x + ((area.w - COMPONENT_WIDTH) * 0.5).trunc(),
            area.y + ((area.h - grid_h) / 6.0).trunc(),
        );
        let tops = self.row_tops();
        widgets.set_position(Id::Extend, self.origin.0, tops[6]);
        widgets.set_position(Id::Delete, self.origin.0, tops[8]);
    }

    /// The labels, the dates and the note.
    pub fn draw(&self, ui: &mut Ui) {
        let lang = ui.lang;
        let tops = self.row_tops();
        let x = self.origin.0;
        let days_label = if self.recurring {
            "mco.configure.world.subscription.recurring.daysleft"
        } else {
            "mco.configure.world.subscription.timeleft"
        };
        let label = |key: &'static str| StyledText::from_component(&key_component(key), lang);
        let lines = [
            (label("mco.configure.world.subscription.start"), tops[0]),
            (StyledText::from_component(&self.start_date, lang), tops[1]),
            (label(days_label), tops[3]),
            (StyledText::from_component(&self.days_left, lang), tops[4]),
        ];
        for (line, y) in &lines {
            ui.styled(line, x, *y, [1.0; 3]);
        }
        // `subscriptionInfo`: black, outlined in light gray, its lines left-aligned.
        let top = tops[10];
        let h = self.rows()[10];
        ui.fill(Rect::new(x, top, COMPONENT_WIDTH, h), rgb(COLOR_LIGHT_GRAY));
        ui.fill(
            Rect::new(x + 1.0, top + 1.0, COMPONENT_WIDTH - 2.0, h - 2.0),
            [0.0, 0.0, 0.0, 1.0],
        );
        for (i, line) in self.info_lines.iter().enumerate() {
            let y = top + TEXT_PADDING + i.nearest_as::<f32>() * 9.0;
            ui.styled(line, x + TEXT_PADDING, y, [1.0; 3]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_assets::i18n::Lang;

    fn plain(component: &Component) -> String {
        let lang = Lang::from_pairs(&[
            ("mco.configure.world.subscription.expired", "Expired"),
            (
                "mco.configure.world.subscription.less_than_a_day",
                "Less than a day",
            ),
            (
                "mco.configure.world.subscription.remaining.days",
                "%1$s day(s)",
            ),
            (
                "mco.configure.world.subscription.remaining.months",
                "%1$s month(s)",
            ),
            (
                "mco.configure.world.subscription.remaining.months.days",
                "%1$s month(s), %2$s day(s)",
            ),
        ]);
        StyledText::from_component(component, &lang).to_plain()
    }

    #[test]
    fn days_left_read_in_months_and_days() {
        assert_eq!(plain(&days_left_text(-1, true)), "Expired");
        assert_eq!(plain(&days_left_text(-1, false)), "Less than a day");
        assert_eq!(plain(&days_left_text(1, false)), "Less than a day");
        assert_eq!(plain(&days_left_text(2, false)), "2 day(s)");
        assert_eq!(plain(&days_left_text(30, false)), "1 month(s)");
        assert_eq!(plain(&days_left_text(75, false)), "2 month(s), 15 day(s)");
    }

    #[test]
    fn the_note_names_the_parent_of_a_snapshot_realm() {
        assert_eq!(
            info_text(false, Some("Main")),
            key_component("mco.configure.world.subscription.recurring.info")
        );
        assert_eq!(
            info_text(true, None),
            key_component("mco.configure.world.subscription.recurring.info")
        );
        assert_eq!(
            info_text(true, Some("Main")),
            key_with(
                "mco.snapshot.subscription.info",
                vec![Component::text("Main")]
            )
        );
    }

    #[test]
    fn extend_links_carry_no_reference() {
        let me = Uuid::from_u128(1);
        assert_eq!(extend_url(None, me), EXTEND_REALMS_URL);
        assert_eq!(
            extend_url(Some("sub"), me),
            "https://aka.ms/ExtendJavaRealms?subscriptionId=sub&profileId=00000000000000000000000000000001"
        );
    }

    #[test]
    fn medium_dates_follow_the_locale() {
        let t = melon_net::singleplayer::datetime::Local {
            year: 2026,
            month: 11,
            day: 9,
            hour: 15,
            minute: 4,
            second: 7,
        };
        assert_eq!(format_medium(t, "de_DE.UTF-8"), "09.11.2026, 15:04:07");
        assert_eq!(
            format_medium(t, "en_US.UTF-8"),
            "Nov 9, 2026, 3:04:07\u{202f}PM"
        );
        assert_eq!(format_medium(t, "fr_FR"), "2026-11-09 15:04:07");
    }
}
