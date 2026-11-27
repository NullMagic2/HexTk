//! Module: hex_toolkit.examples.xfce_clock.component
//! Purpose: Migrate Xfce's digital clock face to native HexTk widgets and local time services.
//! Created: 2026-11-24
//! Architecture: Standalone digital face, not the C panel-plugin ABI. Time and date labels share
//! logical layout; HexTk owns all device scaling. The host owns timer and window lifetime.
//! Behavioral reference: xfce4-panel 4.20.8 plugins/clock/clock-digital.c and .h,
//! Nick Schermer and Xfce contributors, GPL-2.0-or-later. This migration is GPL-2.0-or-later.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::local_time::{CivilDate, LocalTimeZone, LocaleTime};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxChildId};
use hex_toolkit::{Label, OwnedWidget};

const SECONDS_PER_MINUTE: i64 = 60;
const MINUTES_PER_HOUR: i64 = 60;
const HOURS_PER_DAY: i64 = 24;
const SECONDS_PER_HOUR: i64 = SECONDS_PER_MINUTE * MINUTES_PER_HOUR;
const SECONDS_PER_DAY: i64 = SECONDS_PER_HOUR * HOURS_PER_DAY;
const DEFAULT_DATE_FORMAT: &str = "%Y-%m-%d";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DigitalLayout {
    DateTime,
    TimeDate,
    Date,
    Time,
}

/// The four upstream digital-face layouts, with the default ISO date and a 24-hour clock.
/// Arbitrary strftime formats, panel-plugin configuration and calendar popups are not migrated.
#[derive(Clone)]
pub struct DigitalClock {
    pub root: WidgetBox,
    pub time: Label,
    pub date: Label,
    time_slot: WidgetBoxChildId,
    date_slot: WidgetBoxChildId,
    show_seconds: bool,
}

impl DigitalClock {
    pub fn new(
        layout: DigitalLayout,
        show_seconds: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let root = WidgetBox::new(BoxOrientation::Vertical, 0);
        let time = Label::new("");
        let date = Label::new("");
        let date_slot = root.pack_start(OwnedWidget::new(date.clone()), true, true, 0)?;
        let time_slot = root.pack_start(OwnedWidget::new(time.clone()), true, true, 0)?;
        let clock = Self {
            root,
            time,
            date,
            time_slot,
            date_slot,
            show_seconds,
        };
        clock.set_layout(layout)?;
        clock.root.widget().show()?;
        Ok(clock)
    }

    pub fn set_layout(&self, layout: DigitalLayout) -> Result<(), Box<dyn std::error::Error>> {
        self.date
            .widget()
            .set_visible(layout != DigitalLayout::Time)?;
        self.time
            .widget()
            .set_visible(layout != DigitalLayout::Date)?;
        let date_first = layout != DigitalLayout::TimeDate;
        self.root
            .reorder_child(self.date_slot, i32::from(!date_first))?;
        self.root
            .reorder_child(self.time_slot, i32::from(date_first))?;
        Ok(())
    }

    /// One timestamp produces both labels, avoiding inconsistent dates across midnight. TZif
    /// offsets are evaluated at that instant, so DST and resume need no cached clock arithmetic.
    pub fn refresh_at(
        &self,
        unix_seconds: i64,
        zone: &LocalTimeZone,
        locale: &LocaleTime,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let local = unix_seconds.saturating_add(i64::from(zone.offset_at(unix_seconds)));
        let day = CivilDate::from_days_since_epoch(local.div_euclid(SECONDS_PER_DAY));
        let within_day = local.rem_euclid(SECONDS_PER_DAY);
        let hours = within_day / SECONDS_PER_HOUR;
        let minutes = within_day / SECONDS_PER_MINUTE % MINUTES_PER_HOUR;
        let time = if self.show_seconds {
            format!(
                "{hours:02}:{minutes:02}:{:02}",
                within_day % SECONDS_PER_MINUTE
            )
        } else {
            format!("{hours:02}:{minutes:02}")
        };
        self.time.set_text(time)?;
        self.date
            .set_text(locale.format_date(DEFAULT_DATE_FORMAT, day))?;
        Ok(())
    }
}
