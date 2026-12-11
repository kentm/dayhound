use chrono::{Datelike, Days, Months, NaiveDate};
use gtk::glib;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PACIFIC: &str = "America/Los_Angeles";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub enum View {
    Month,
    #[default]
    Week,
    ThreeDays,
}

impl View {
    pub fn first(self, selected: NaiveDate) -> NaiveDate {
        match self {
            Self::Month => start_of_week(selected.with_day(1).unwrap()),
            Self::Week => start_of_week(selected),
            Self::ThreeDays => selected,
        }
    }

    pub fn count(self) -> usize {
        match self {
            Self::Month => 42,
            Self::Week => 7,
            Self::ThreeDays => 3,
        }
    }

    pub fn step(self, date: NaiveDate, forward: bool) -> NaiveDate {
        match (self, forward) {
            (Self::Month, true) => date + Months::new(1),
            (Self::Month, false) => date - Months::new(1),
            (Self::ThreeDays, true) => date + Days::new(1),
            (Self::ThreeDays, false) => date - Days::new(1),
            (view, true) => date + Days::new(view.count() as u64),
            (view, false) => date - Days::new(view.count() as u64),
        }
    }

    pub fn days(self, selected: NaiveDate) -> Vec<NaiveDate> {
        let first = self.first(selected);
        (0..self.count())
            .map(|offset| first + Days::new(offset as u64))
            .collect()
    }
}

pub fn start_of_week(date: NaiveDate) -> NaiveDate {
    date - Days::new(date.weekday().num_days_from_sunday().into())
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Feed {
    pub accounts: Vec<Account>,
    pub error: String,
    #[serde(default)]
    pub retry_after: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub calendars: Vec<Calendar>,
    pub error: String,
    #[serde(default)]
    pub retain_cached: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Calendar {
    pub id: String,
    pub label: String,
    pub color: String,
    pub enabled: bool,
    #[serde(default)]
    pub writable: Option<bool>,
    #[serde(default)]
    pub owned: Option<bool>,
    pub events: Vec<Event>,
    pub error: String,
    #[serde(default)]
    pub retain_cached: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Event {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub edit: Option<EditVersion>,
    pub title: String,
    pub location: String,
    #[serde(default)]
    pub description: String,
    pub declined: bool,
    pub meeting: Option<MeetingLink>,
    #[serde(default)]
    pub attendees: Vec<Attendee>,
    #[serde(default)]
    pub attendees_omitted: bool,
    #[serde(default)]
    pub invitation: Option<Invitation>,
    #[serde(flatten)]
    pub timing: Timing,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EditVersion {
    pub etag: String,
    pub occurrence: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Invitation {
    pub email: String,
    pub recurrence_id: Option<String>,
    pub instance_start: Option<i64>,
}

impl Event {
    pub fn my_attendee(&self) -> Option<&Attendee> {
        let email = &self.invitation.as_ref()?.email;
        self.attendees.iter().find(|a| !a.organizer && a.email.eq_ignore_ascii_case(email))
    }

    pub fn record_response(&mut self, response: &str) {
        let Some(invitation) = &self.invitation else { return };
        if let Some(attendee) = self.attendees.iter_mut()
            .find(|a| !a.organizer && a.email.eq_ignore_ascii_case(&invitation.email))
        {
            response.clone_into(&mut attendee.response);
            self.declined = response == "declined";
        }
    }
}

impl Feed {
    pub fn record_response(&mut self, entry: &Entry, response: &str) {
        let Some(invitation) = &entry.event.invitation else { return };
        let Some(calendar) = self.accounts.iter_mut().find(|a| a.id == entry.account_id)
            .and_then(|a| a.calendars.iter_mut().find(|c| c.id == entry.calendar_id)) else { return };
        for event in &mut calendar.events {
            if event.id == entry.event.id && event.invitation.as_ref().is_some_and(|other|
                other.recurrence_id == invitation.recurrence_id && other.email.eq_ignore_ascii_case(&invitation.email))
            {
                event.record_response(response);
            }
        }
    }
}

impl Calendar {
    pub fn upsert_event(&mut self, event: &Event) {
        if let Some(id) = &event.id
            && let Some(previous) = self.events.iter_mut().find(|item| item.id.as_ref() == Some(id))
        {
            previous.clone_from(event);
        } else {
            self.events.push(event.clone());
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MeetingLink {
    pub provider: MeetingProvider,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Attendee {
    pub name: String,
    pub email: String,
    pub response: String,
    pub organizer: bool,
    pub optional: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingProvider {
    Meet,
    Teams,
    Zoom,
}

impl MeetingProvider {
    pub fn join_label(&self) -> &'static str {
        match self {
            Self::Meet => "Join Google Meet",
            Self::Teams => "Join Microsoft Teams",
            Self::Zoom => "Join Zoom",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Timing {
    Timed { start: i64, end: i64 },
    AllDay { start: NaiveDate, end: NaiveDate },
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub visibility: BTreeMap<String, bool>,
    pub account_order: Vec<String>,
    pub view: View,
    pub primary: Option<String>,
    pub secondary: Option<String>,
    pub last_event_calendar: Option<String>,
}

impl Preferences {
    pub fn ordered_accounts<'a>(&self, accounts: &'a [Account]) -> Vec<&'a Account> {
        let mut ordered: Vec<_> = accounts.iter().collect();
        ordered.sort_by_key(|account| {
            self.account_order.iter().position(|id| id == &account.id).unwrap_or(usize::MAX)
        });
        ordered
    }

    pub fn order_after_move(
        &self, accounts: &[Account], source: &str, target: &str, after: bool,
    ) -> Option<Vec<String>> {
        let mut visible = self.ordered_accounts(accounts);
        let from = visible.iter().position(|a| a.id == source)?;
        let to = visible.iter().position(|a| a.id == target)?;
        let insertion = to + usize::from(after) - usize::from(from < to);
        if from == to || from == insertion {
            return None;
        }
        let moved = visible.remove(from);
        visible.insert(insertion, moved);

        // An account can be absent from a refresh. Keep its saved place.
        let mut reordered = visible.into_iter().map(|a| a.id.clone());
        let mut order = Vec::new();
        for id in &self.account_order {
            if accounts.iter().any(|a| &a.id == id) {
                order.extend(reordered.next());
            } else {
                order.push(id.clone());
            }
        }
        order.extend(reordered);
        Some(order)
    }
}

pub struct Zones {
    pub primary: glib::TimeZone,
    pub secondary: Option<glib::TimeZone>,
}

impl Zones {
    pub fn new(primary: Option<&str>, secondary: Option<&str>) -> Self {
        Self {
            primary: primary
                .and_then(|id| glib::TimeZone::from_identifier(Some(id)))
                .unwrap_or_else(glib::TimeZone::local),
            secondary: match secondary {
                Some("") => None,
                Some(id) => glib::TimeZone::from_identifier(Some(id)),
                None => glib::TimeZone::from_identifier(Some(PACIFIC)),
            },
        }
    }

    pub fn today(&self) -> NaiveDate {
        civil_date(&glib::DateTime::now(&self.primary).expect("current date in display zone"))
    }
}

pub fn civil_date(date_time: &glib::DateTime) -> NaiveDate {
    NaiveDate::from_ymd_opt(
        date_time.year(),
        date_time.month() as u32,
        date_time.day_of_month() as u32,
    )
    .expect("GLib date in Chrono range")
}

pub fn in_zone(timestamp: i64, zone: &glib::TimeZone) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_utc(timestamp)
        .and_then(|date_time| date_time.to_timezone(zone))
        .ok()
}

pub fn midnight(date: NaiveDate, zone: &glib::TimeZone) -> i64 {
    glib::DateTime::new(
        zone,
        date.year(),
        date.month() as i32,
        date.day() as i32,
        0,
        0,
        0.0,
    )
    .expect("display date in GLib range")
    .to_unix()
}

pub fn format_date(date: NaiveDate, pattern: &str) -> String {
    let zone = glib::TimeZone::utc();
    in_zone(midnight(date, &zone), &zone)
        .and_then(|date_time| date_time.format(pattern).ok())
        .map(String::from)
        .unwrap_or_default()
}

pub fn format_time(timestamp: i64, zone: &glib::TimeZone, pattern: &str) -> String {
    in_zone(timestamp, zone)
        .and_then(|date_time| date_time.format(pattern).ok())
        .map(String::from)
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
pub struct Day {
    pub date: NaiveDate,
    pub start: i64,
    pub end: i64,
}

impl Day {
    pub fn new(date: NaiveDate, zone: &glib::TimeZone) -> Self {
        Self { date, start: midnight(date, zone), end: midnight(date + Days::new(1), zone) }
    }

    pub fn contains(self, event: &Event) -> bool {
        match event.timing {
            Timing::Timed { start, end } => start < self.end && end.max(start + 1) > self.start,
            Timing::AllDay { start, end } => start <= self.date && self.date < end,
        }
    }

    pub fn labels(self, zone: &glib::TimeZone, show_day_offset: bool) -> Vec<String> {
        (self.start..self.end)
            .step_by(3600)
            .filter_map(|timestamp| in_zone(timestamp, zone))
            .map(|local| {
                let time = local.format("%H:%M").unwrap_or_default();
                let relative_day = (civil_date(&local) - self.date).num_days();
                match relative_day {
                    days if show_day_offset && days < 0 => format!("−{}d {time}", -days),
                    days if show_day_offset && days > 0 => format!("+{days}d {time}"),
                    _ => time.into(),
                }
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct Entry {
    pub event: Event,
    pub account_id: String,
    pub calendar_id: String,
    pub color: String,
    pub calendar: String,
}

pub struct Positioned<'a> {
    pub entry: &'a Entry,
    pub start: i64,
    pub end: i64,
    pub lane: usize,
    pub lane_count: usize,
}

pub fn timed_layout(day: Day, entries: &[Entry]) -> Vec<Positioned<'_>> {
    let mut positions: Vec<_> = entries.iter().filter_map(|entry| {
        let Timing::Timed { start, end } = entry.event.timing else { return None };
        if !day.contains(&entry.event) {
            return None;
        }
        let clipped_start = day.start.max(start);
        Some(Positioned {
            entry,
            start: clipped_start,
            end: day.end.min(end.max(clipped_start + 1)),
            lane: 0,
            lane_count: 1,
        })
    }).collect();
    positions.sort_by_key(|item| (item.start, std::cmp::Reverse(item.end)));
    let mut group_start = 0;
    let mut lanes = Vec::new();
    for index in 0..positions.len() {
        let start = positions[index].start;
        if lanes.iter().all(|end| *end <= start) {
            let count = lanes.len();
            for item in &mut positions[group_start..index] {
                item.lane_count = count;
            }
            lanes.clear();
            group_start = index;
        }
        let lane = lanes.iter().position(|end| *end <= start).unwrap_or(lanes.len());
        let item = &mut positions[index];
        item.lane = lane;
        if lane == lanes.len() {
            lanes.push(item.end);
        } else {
            lanes[lane] = item.end;
        }
    }
    for item in &mut positions[group_start..] {
        item.lane_count = lanes.len();
    }
    positions
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;

    fn date(value: &str) -> NaiveDate { value.parse().unwrap() }
    fn stamp(value: &str) -> i64 { DateTime::parse_from_rfc3339(value).unwrap().timestamp() }
    fn event(timing: Timing) -> Event {
        Event {
            id: None,
            edit: None,
            title: "Meeting".into(),
            location: String::new(),
            description: String::new(),
            declined: false,
            meeting: None,
            attendees: Vec::new(),
            attendees_omitted: false,
            invitation: None,
            timing,
        }
    }

    fn accounts(ids: &[&str]) -> Vec<Account> {
        ids.iter().map(|id| Account {
            id: (*id).into(), label: "Shared label".into(), calendars: vec![],
            error: String::new(), retain_cached: false,
        }).collect()
    }

    #[test]
    fn sidebar_order_round_trips_and_new_accounts_follow_the_saved_ones() {
        let mut prefs: Preferences = serde_json::from_str(r#"{"visibility":{"work":false}}"#).unwrap();
        let initial = accounts(&["a", "b", "c"]);
        assert!(prefs.account_order.is_empty());
        prefs.account_order = prefs.order_after_move(&initial, "c", "a", false).unwrap();
        let saved: Preferences = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(saved.visibility.get("work"), Some(&false));
        let refreshed = accounts(&["new-1", "b", "new-2", "a", "c"]);
        let ids: Vec<_> = saved.ordered_accounts(&refreshed).iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b", "new-1", "new-2"]);
    }

    #[test]
    fn moving_visible_accounts_preserves_missing_slots_and_ignores_stale_drops() {
        let prefs = Preferences {
            account_order: ["a", "offline", "b", "c"].map(String::from).to_vec(),
            ..Preferences::default()
        };
        let visible = accounts(&["c", "b", "a"]);
        assert_eq!(prefs.order_after_move(&visible, "a", "c", true).unwrap(), ["b", "offline", "c", "a"]);
        assert!(prefs.order_after_move(&visible, "b", "a", true).is_none());
        assert!(prefs.order_after_move(&visible, "a", "a", true).is_none());
        assert!(prefs.order_after_move(&visible, "offline", "a", false).is_none());
        assert!(prefs.order_after_move(&visible, "a", "offline", true).is_none());
    }

    #[test]
    fn wednesday_pacific_meeting_appears_thursday_at_0805_in_sydney() {
        let zones = Zones::new(Some("Australia/Sydney"), Some(PACIFIC));
        let start = stamp("2026-12-09T13:05:00-08:00");
        let event = event(Timing::Timed { start, end: start + 3600 });
        assert!(!Day::new(date("2026-12-09"), &zones.primary).contains(&event));
        assert!(Day::new(date("2026-12-10"), &zones.primary).contains(&event));
        assert_eq!(format_time(start, &zones.primary, "%H:%M"), "08:05");
        let labels = Day::new(date("2026-12-10"), &zones.primary)
            .labels(zones.secondary.as_ref().unwrap(), true);
        assert_eq!(labels[8], "−1d 13:00");
    }

    #[test]
    fn shared_secondary_ruler_has_the_same_labels_across_ordinary_days() {
        let zones = Zones::new(Some("Australia/Sydney"), Some(PACIFIC));
        let secondary = zones.secondary.as_ref().unwrap();
        let wednesday = Day::new(date("2026-12-09"), &zones.primary).labels(secondary, true);
        let thursday = Day::new(date("2026-12-10"), &zones.primary).labels(secondary, true);
        assert_eq!(wednesday, thursday);
        assert_eq!(thursday[18], "−1d 23:00");
        assert_eq!(thursday[19], "00:00");
    }

    #[test]
    fn all_day_dates_and_exclusive_ends_survive_zone_changes() {
        let event = event(Timing::AllDay { start: date("2026-12-09"), end: date("2026-12-11") });
        for id in ["Australia/Sydney", PACIFIC] {
            let zone = glib::TimeZone::from_identifier(Some(id)).unwrap();
            assert!(Day::new(date("2026-12-09"), &zone).contains(&event));
            assert!(Day::new(date("2026-12-10"), &zone).contains(&event));
            assert!(!Day::new(date("2026-12-11"), &zone).contains(&event));
        }
    }

    #[test]
    fn dst_days_have_23_and_25_hours_and_both_fall_back_instants() {
        let zone = glib::TimeZone::from_identifier(Some(PACIFIC)).unwrap();
        let spring = Day::new(date("2026-03-08"), &zone);
        let fall = Day::new(date("2026-11-01"), &zone);
        assert_eq!(spring.labels(&zone, false).len(), 23);
        assert_eq!(spring.labels(&zone, false)[2], "03:00");
        assert_eq!(fall.labels(&zone, false).len(), 25);
        assert_eq!(fall.labels(&zone, false)[1..3], ["01:00", "01:00"]);
        assert_eq!(
            stamp("2026-11-01T01:30:00-08:00") - stamp("2026-11-01T01:30:00-07:00"),
            3600
        );
    }

    #[test]
    fn overlapping_events_share_a_row_and_midnight_end_is_exclusive() {
        let zone = glib::TimeZone::utc();
        let day = Day::new(date("2026-12-09"), &zone);
        let start = day.end - 3600;
        let entries: Vec<_> = [(start, day.end), (start + 1800, day.end)]
            .into_iter()
            .map(|(start, end)| Entry {
                account_id: "work".into(), calendar_id: "test".into(),
                event: event(Timing::Timed { start, end }), calendar: "Test".into(), color: "#ffffff".into()
            }).collect();
        let positions = timed_layout(day, &entries);
        assert_eq!((positions[0].lane, positions[1].lane, positions[0].lane_count), (0, 1, 2));
        assert!(!Day::new(date("2026-12-10"), &zone).contains(&entries[0].event));
    }

    #[test]
    fn views_count_calendar_days_across_month_and_year_boundaries() {
        let selected = date("2026-12-31");
        let three = View::ThreeDays.days(selected);
        assert_eq!(three, [selected, date("2027-01-01"), date("2027-01-02")]);
        let week = View::Week.days(selected);
        assert_eq!((week.len(), week[0], week[6]), (7, date("2026-12-27"), date("2027-01-02")));
        let month = View::Month.days(selected);
        assert_eq!((month.len(), month[0], month[41]), (42, date("2026-11-29"), date("2027-01-09")));
    }

    #[test]
    fn three_day_navigation_slides_the_visible_range_by_one_day() {
        let view = View::ThreeDays;
        let selected = date("2026-12-31");
        let next = view.step(selected, true);
        assert_eq!(view.days(next), [date("2027-01-01"), date("2027-01-02"), date("2027-01-03")]);
        assert_eq!(view.step(next, false), selected);
        assert_eq!(view.step(selected, false), date("2026-12-30"));
    }

    #[test]
    fn feed_decodes_provider_instants_and_civil_dates() {
        let feed: Feed = serde_json::from_str(r##"{
            "accounts": [{"id": "example", "label": "Example", "error": "", "calendars": [{
                "id": "one", "label": "One", "color": "#123abc", "enabled": true, "error": "",
                "events": [
                    {"title": "Timed", "location": "", "declined": false, "kind": "timed",
                     "meeting": {"provider": "meet", "url": "https://meet.google.com/abc-defg-hij"},
                     "attendees": [{"name": "Taylor", "email": "taylor@example.invalid",
                                     "response": "accepted", "organizer": true, "optional": false}],
                     "start": 1796850300, "end": 1796853900},
                    {"title": "All day", "location": "", "declined": false, "kind": "all_day",
                     "start": "2026-12-09", "end": "2026-12-10"}
                ]
            }]}],
            "error": ""
        }"##).unwrap();
        let events = &feed.accounts[0].calendars[0].events;
        let zones = Zones::new(Some("Australia/Sydney"), None);
        let wednesday = Day::new(date("2026-12-09"), &zones.primary);
        let thursday = Day::new(date("2026-12-10"), &zones.primary);
        assert_eq!(events[0].meeting.as_ref().unwrap().provider.join_label(), "Join Google Meet");
        assert_eq!(events[0].attendees[0].name, "Taylor");
        assert!(events[1].meeting.is_none());
        assert!(events[1].attendees.is_empty());
        assert!(thursday.contains(&events[0]));
        assert!(wednesday.contains(&events[1]));
        assert!(!thursday.contains(&events[1]));
    }
}
