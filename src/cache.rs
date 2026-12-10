use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use gtk::{gio, prelude::*};
use serde::{Deserialize, Serialize};

use crate::calendar::{Entry, Event, Feed, Timing};

pub const FRESH_SECONDS: i64 = 600;
const RETRY_SECONDS: i64 = 120;
const MANUAL_REFRESH_GAP_SECONDS: i64 = 20;
const MAX_SNAPSHOTS: usize = 6;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Range {
    pub start: i64,
    pub end: i64,
    pub zone: String,
}

impl Range {
    fn overlaps(&self, timing: &Timing) -> bool {
        match *timing {
            Timing::Timed { start, end } => start < self.end && end > self.start,
            Timing::AllDay { start, end } => {
                let Some(zone) = glib::TimeZone::from_identifier(Some(&self.zone)) else { return false };
                let local_date = |stamp| crate::calendar::in_zone(stamp, &zone).map(|dt| crate::calendar::civil_date(&dt));
                local_date(self.start).zip(local_date(self.end.saturating_sub(1)))
                    .is_some_and(|(first, last)| start <= last && end > first)
            }
        }
    }

    pub fn covers(&self, other: &Self) -> bool {
        self.zone == other.zone && self.start <= other.start && self.end >= other.end
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Cache {
    snapshots: VecDeque<Snapshot>,
    pub retry_at: i64,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Snapshot {
    pub range: Range,
    pub checked_at: i64,
    pub feed: Feed,
    attempted: BTreeSet<String>,
    #[serde(default = "existing_snapshot_has_coverage")]
    has_coverage: bool,
}

fn existing_snapshot_has_coverage() -> bool {
    true
}

impl Snapshot {
    pub fn has_errors(&self) -> bool {
        !self.feed.error.is_empty()
            || self.feed.accounts.iter().any(|account| {
                !account.error.is_empty()
                    || account.calendars.iter().any(|calendar| !calendar.error.is_empty())
            })
    }

    pub fn needs_refresh(&self, now: i64, visibility: &BTreeMap<String, bool>, force: bool) -> bool {
        let age = now.saturating_sub(self.checked_at);
        if age < 0 {
            return true;
        }
        if self.has_errors() && age < RETRY_SECONDS {
            return force && age >= MANUAL_REFRESH_GAP_SECONDS;
        }
        if force {
            return age >= MANUAL_REFRESH_GAP_SECONDS;
        }
        let missing = self.feed.accounts.iter().flat_map(|account| &account.calendars)
            .any(|calendar| {
                visibility.get(&calendar.id).copied().unwrap_or(calendar.enabled)
                    && (calendar.writable.is_none() || !self.attempted.contains(&calendar.id)
                        || (calendar.id.starts_with("google:") && calendar.owned.is_none()))
            });
        missing || age >= if self.has_errors() { RETRY_SECONDS } else { FRESH_SECONDS }
    }
}

impl Cache {
    pub fn read() -> Self {
        Self::path()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        let path = Self::path().ok_or("No calendar cache directory")?;
        self.save_to(&path)
    }

    fn path() -> Option<PathBuf> {
        let dirs = directories::ProjectDirs::from("io.github", "Dayhound", "Dayhound")?;
        Some(dirs.cache_dir().join("calendar-cache.json"))
    }

    fn save_to(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let directory = path.parent().ok_or("No calendar cache directory")?;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(directory)?;
        gio::File::for_path(path).replace_contents(
            &serde_json::to_vec(self)?,
            None,
            false,
            gio::FileCreateFlags::PRIVATE,
            gio::Cancellable::NONE,
        )?;
        Ok(())
    }

    pub fn covering(&self, range: &Range) -> Option<&Snapshot> {
        self.snapshots.iter().find(|snapshot| snapshot.range.covers(range))
    }

    pub fn display_for(&self, range: &Range) -> Option<&Snapshot> {
        self.snapshots.iter().find(|snapshot| {
            snapshot.has_coverage && snapshot.range.covers(range)
        }).or_else(|| self.covering(range))
    }

    pub fn catalog(&self) -> Feed {
        let mut catalog = self.snapshots.front().map(|snapshot| snapshot.feed.clone()).unwrap_or_default();
        for calendar in catalog.accounts.iter_mut().flat_map(|account| &mut account.calendars) {
            calendar.events.clear();
        }
        catalog
    }

    pub fn store(&mut self, range: Range, checked_at: i64, mut feed: Feed) {
        self.defer_retry(checked_at, feed.retry_after);

        let attempted = feed.accounts.iter().flat_map(|account| &account.calendars)
            .filter(|calendar| calendar.enabled)
            .map(|calendar| calendar.id.clone())
            .collect();

        let has_coverage;
        if feed.error.is_empty() {
            self.remove_inaccessible_calendars(&feed);
            if let Some(previous) = self.display_for(&range).filter(|snapshot| snapshot.has_coverage) {
                restore_cached_events(&mut feed, &previous.feed);
                has_coverage = true;
            } else {
                has_coverage = feed.accounts.is_empty() || feed.accounts.iter().any(|account| {
                    account.error.is_empty() && account.calendars.iter().any(|calendar| calendar.error.is_empty())
                });
            }
        } else {
            let error = std::mem::take(&mut feed.error);
            let previous = self.display_for(&range).filter(|snapshot| snapshot.has_coverage);
            has_coverage = previous.is_some();
            feed = previous.map(|snapshot| snapshot.feed.clone()).unwrap_or_else(|| self.catalog());
            feed.error = error;
        }

        self.snapshots.retain(|snapshot| snapshot.range != range);
        self.snapshots.push_front(Snapshot { range, checked_at, feed, attempted, has_coverage });
        self.snapshots.truncate(MAX_SNAPSHOTS);
    }

    pub fn defer_retry(&mut self, now: i64, delay: u64) {
        if delay > 0 {
            self.retry_at = self.retry_at.max(now.saturating_add(i64::try_from(delay).unwrap_or(i64::MAX)));
        }
    }

    pub fn save_event(&mut self, account_id: &str, calendar_id: &str, event: &Event) {
        for snapshot in &mut self.snapshots {
            if let Some(calendar) = snapshot.feed.accounts.iter_mut()
                .find(|account| account.id == account_id)
                .and_then(|account| account.calendars.iter_mut().find(|calendar| calendar.id == calendar_id))
            {
                if snapshot.has_coverage && snapshot.range.overlaps(&event.timing) {
                    calendar.upsert_event(event);
                } else if event.id.is_some() {
                    calendar.events.retain(|old| old.id != event.id);
                }
            }
        }
    }

    pub fn record_response(&mut self, entry: &Entry, response: &str) {
        for snapshot in &mut self.snapshots {
            snapshot.feed.record_response(entry, response);
        }
    }

    fn remove_inaccessible_calendars(&mut self, current: &Feed) {
        for snapshot in &mut self.snapshots {
            snapshot.feed.accounts.retain_mut(|old| {
                let Some(account) = current.accounts.iter().find(|account| account.id == old.id) else {
                    return false;
                };
                if !account.error.is_empty() {
                    return account.retain_cached;
                }
                old.calendars.retain(|calendar| account.calendars.iter().any(|updated| {
                    updated.id == calendar.id && (updated.error.is_empty() || updated.retain_cached)
                }));
                true
            });
        }
    }
}

fn restore_cached_events(feed: &mut Feed, previous: &Feed) {
    for account in &mut feed.accounts {
        let Some(old) = previous.accounts.iter().find(|old| old.id == account.id) else {
            continue;
        };
        if account.retain_cached {
            account.calendars.clone_from(&old.calendars);
            continue;
        }
        for calendar in &mut account.calendars {
            if calendar.retain_cached
                && let Some(old) = old.calendars.iter().find(|old| old.id == calendar.id)
            {
                calendar.events.clone_from(&old.events);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn range(start: i64, end: i64) -> Range {
        Range { start, end, zone: "Australia/Sydney".into() }
    }

    fn feed() -> Feed {
        serde_json::from_str(r##"{
            "accounts": [{"id": "work", "label": "Work", "error": "", "calendars": [{
                "id": "team", "label": "Team", "color": "#9a7efe", "enabled": true, "writable": true, "error": "",
                "events": [{"title": "Saved meeting", "location": "", "declined": false,
                            "kind": "timed", "start": 40, "end": 60}]
            }]}],
            "error": ""
        }"##).unwrap()
    }

    #[test]
    fn saved_events_reload_from_a_private_cache_and_cover_smaller_views() {
        let directory = std::env::temp_dir().join(format!(
            "dayhound-cache-test-{}-{}", std::process::id(), gtk::glib::monotonic_time()
        ));
        let path = directory.join("calendar-cache.json");
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, feed());
        cache.save_to(&path).unwrap();
        let restored: Cache = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let week = range(20, 80);
        let snapshot = restored.covering(&week).unwrap();
        assert_eq!(snapshot.feed.accounts[0].calendars[0].events[0].title, "Saved meeting");
        assert!(!snapshot.needs_refresh(1_599, &BTreeMap::new(), false));
        assert!(snapshot.needs_refresh(1_600, &BTreeMap::new(), false));
        assert!(restored.covering(&Range { zone: "UTC".into(), ..week }).is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn temporary_failure_keeps_events_and_persists_retry_after() {
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, feed());
        let mut interrupted = feed();
        let calendar = &mut interrupted.accounts[0].calendars[0];
        calendar.events.clear();
        calendar.error = "Unavailable".into();
        calendar.retain_cached = true;
        interrupted.retry_after = 180;
        cache.store(range(0, 100), 1_200, interrupted);
        let recovered: Cache = serde_json::from_slice(&serde_json::to_vec(&cache).unwrap()).unwrap();
        assert_eq!(recovered.retry_at, 1_380);
        let snapshot = recovered.covering(&range(20, 90)).unwrap();
        assert!(snapshot.has_errors());
        assert_eq!(snapshot.feed.accounts[0].calendars[0].events.len(), 1);
        assert!(!snapshot.needs_refresh(1_210, &BTreeMap::new(), true));
    }

    #[test]
    fn removing_access_drops_old_calendar_data_from_other_ranges() {
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, feed());
        cache.store(range(100, 200), 1_200, Feed::default());
        assert!(cache.covering(&range(0, 100)).unwrap().feed.accounts.is_empty());
    }

    #[test]
    fn newly_enabled_calendar_with_no_saved_events_is_fetched_even_in_fresh_range() {
        let mut initial = feed();
        let calendar = &mut initial.accounts[0].calendars[0];
        calendar.events.clear();
        calendar.enabled = false;
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, initial);
        let snapshot = cache.covering(&range(0, 100)).unwrap();
        assert!(!snapshot.needs_refresh(1_005, &BTreeMap::new(), false));
        assert!(snapshot.needs_refresh(1_005, &BTreeMap::from([("team".into(), true)]), false));
    }

    #[test]
    fn a_failed_new_range_does_not_hide_events_from_an_overlapping_saved_range() {
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, feed());
        cache.store(range(20, 120), 1_100, Feed { error: "Offline".into(), ..Feed::default() });
        let visible = range(40, 60);
        assert_eq!(cache.covering(&visible).unwrap().checked_at, 1_100);
        assert_eq!(cache.display_for(&visible).unwrap().feed.accounts[0].calendars[0].events.len(), 1);
    }

    #[test]
    fn saved_events_update_overlapping_snapshots_without_duplicates() {
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, feed());
        cache.store(range(20, 120), 1_100, feed());
        let event: Event = serde_json::from_str(r#"{
            "id":"new-event","title":"Just saved","location":"","declined":false,
            "kind":"timed","start":60,"end":80
        }"#).unwrap();
        cache.save_event("work", "team", &event);
        cache.save_event("work", "team", &event);
        assert!(cache.snapshots.iter().all(|snapshot| {
            let events = &snapshot.feed.accounts[0].calendars[0].events;
            events.iter().filter(|event| event.id.as_deref() == Some("new-event")).count() == 1
        }));
        let mut moved = event;
        moved.timing = Timing::Timed { start: 100, end: 110 };
        cache.save_event("work", "team", &moved);
        for snapshot in &cache.snapshots {
            let events = &snapshot.feed.accounts[0].calendars[0].events;
            assert_eq!(events.iter().any(|old| old.id == moved.id), snapshot.range.end > 100);
        }
    }

    #[test]
    fn reply_updates_the_same_all_day_occurrence_in_each_snapshot() {
        let mut initial = feed();
        let event: Event = serde_json::from_str(r#"{
            "id":"series","title":"Invitation","location":"","declined":false,
            "kind":"all_day","start":"2026-12-09","end":"2026-12-10",
            "invitation":{"email":"me@example.invalid","recurrence_id":"20261209"},
            "attendees":[{"name":"Me","email":"me@example.invalid","organizer":false,"optional":false,"response":"accepted"}]
        }"#).unwrap();
        let mut next = event.clone();
        next.invitation.as_mut().unwrap().recurrence_id = Some("20261216".into());
        initial.accounts[0].calendars[0].events = vec![event.clone(), next];
        let mut cache = Cache::default();
        cache.store(range(0, 100), 1_000, initial.clone());
        cache.store(range(20, 120), 1_100, initial);
        let entry = Entry { event, account_id: "work".into(), calendar_id: "team".into(),
            calendar: "Team".into(), color: String::new() };
        cache.record_response(&entry, "declined");
        for snapshot in cache.snapshots {
            let events = &snapshot.feed.accounts[0].calendars[0].events;
            assert!(events[0].declined);
            assert_eq!(events[0].my_attendee().unwrap().response, "declined");
            assert!(!events[1].declined);
            assert_eq!(events[1].my_attendee().unwrap().response, "accepted");
        }
    }
}
