use chrono::{Days, NaiveDate};
use std::collections::BTreeMap;

use crate::calendar::{Account, Attendee, Calendar, EditVersion, Event, Feed, Invitation, MeetingLink, MeetingProvider, Timing};

pub fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 9).unwrap()
}

pub fn now() -> i64 {
    chrono::DateTime::parse_from_rfc3339("2026-12-09T10:47:00+11:00")
        .unwrap()
        .timestamp()
}

fn handoff_attendees() -> Vec<Attendee> {
    [
        ("Jules Rivera", "jules", "accepted", true, false),
        ("Sam Chen", "sam", "tentative", false, false),
        ("Avery Patel", "avery", "needsAction", false, true),
    ]
    .into_iter()
    .map(|(name, address, response, organizer, optional)| Attendee {
        name: name.into(),
        email: format!("{address}@example.invalid"),
        response: response.into(),
        organizer,
        optional,
    })
    .collect()
}

pub fn feed(first: NaiveDate, last: NaiveDate, visibility: &BTreeMap<String, bool>) -> Feed {
    let mut calendars: Vec<_> = [
        ("studio", "Studio", "#a99aff"),
        ("projects", "Projects", "#69cdbc"),
        ("personal", "Personal", "#f4ae75"),
    ].into_iter().map(|(id, label, color)| Calendar {
        id: id.into(),
        label: label.into(),
        color: color.into(),
        enabled: visibility.get(id).copied().unwrap_or(true),
        writable: Some(true),
        owned: Some(true),
        events: Vec::new(),
        error: String::new(),
        retain_cached: false,
    }).collect();

    let sydney = gtk::glib::TimeZone::from_identifier(Some("Australia/Sydney")).unwrap();
    let week = crate::calendar::start_of_week(first);
    let schedule = [
        (1, 9, 0, 45, 0, "Week planning"),
        (1, 10, 30, 30, 1, "Project stand-up"),
        (1, 13, 0, 75, 1, "Research review"),
        (1, 17, 0, 45, 2, "Swim"),
        (2, 8, 30, 80, 1, "Partner workshop"),
        (2, 10, 30, 30, 1, "Project stand-up"),
        (2, 12, 0, 45, 2, "Lunch with Jules"),
        (2, 14, 0, 85, 0, "Design review"),
        (3, 9, 0, 55, 0, "Studio check-in"),
        (3, 10, 30, 30, 1, "Project stand-up"),
        (3, 11, 0, 75, 1, "Prototype review"),
        (3, 14, 0, 60, 2, "Focus time"),
        (4, 8, 5, 75, 0, "Pacific handoff"),
        (4, 8, 30, 45, 1, "Partner check-in"),
        (4, 10, 30, 30, 1, "Project stand-up"),
        (4, 12, 30, 90, 0, "Roadmap workshop"),
        (4, 16, 0, 60, 2, "Coffee with Sam"),
        (5, 9, 30, 45, 0, "Weekly recap"),
        (5, 10, 30, 30, 1, "Project stand-up"),
        (5, 13, 0, 60, 1, "Release planning"),
        (6, 10, 0, 120, 2, "Coastal walk"),
    ];

    use chrono::Datelike;
    let mut sunday = week;
    while sunday < last {
        for &(offset, hour, minute, duration, calendar, title) in &schedule {
            let date = sunday + Days::new(offset);
            let start = gtk::glib::DateTime::new(
                &sydney, date.year(), date.month() as i32, date.day() as i32, hour, minute, 0.0,
            ).unwrap().to_unix();
            calendars[calendar].events.push(Event {
                id: Some(format!("event-{start}-{calendar}")),
                edit: (title != "Pacific handoff").then(|| EditVersion { etag: "demo".into(), occurrence: false }),
                title: title.into(),
                location: String::new(),
                description: String::new(),
                declined: false,
                meeting: (title == "Pacific handoff").then(|| MeetingLink {
                    provider: MeetingProvider::Teams,
                    url: "https://teams.microsoft.com/meet/000000000000000".into(),
                }),
                attendees: if title == "Pacific handoff" { handoff_attendees() } else { Vec::new() },
                attendees_omitted: false,
                invitation: (title == "Pacific handoff").then(|| Invitation {
                    email: "avery@example.invalid".into(), recurrence_id: None, instance_start: None,
                }),
                timing: Timing::Timed { start, end: start + duration * 60 },
            });
        }
        for (calendar, offset, length, title) in [
            (0, 1, 2, "Studio offsite"), (2, 5, 1, "Market day"), (1, 3, 1, "Design sprint")
        ] {
            let start = sunday + Days::new(offset);
            calendars[calendar].events.push(Event {
                id: Some(format!("day-{start}-{calendar}")),
                edit: Some(EditVersion { etag: "demo".into(), occurrence: false }),
                title: title.into(), location: String::new(), description: String::new(),
                declined: false, meeting: None,
                attendees: Vec::new(), attendees_omitted: false, invitation: None,
                timing: Timing::AllDay { start, end: start + Days::new(length) },
            });
        }
        sunday = sunday + Days::new(7);
    }

    let personal = calendars.pop().unwrap();
    Feed { accounts: vec![
        Account { id: "studio".into(), label: "Studio account".into(), calendars, error: String::new(), retain_cached: false },
        Account { id: "personal".into(), label: "Personal account".into(), calendars: vec![personal], error: String::new(), retain_cached: false },
    ], ..Feed::default() }
}
