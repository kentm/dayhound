use std::rc::Rc;

use adw::prelude::*;
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use gtk::glib;

use crate::{
    backend::SaveRequest,
    calendar::{Event, Timing, format_time, in_zone},
    ui::{Ui, label},
};

const DATE_FORMAT: &str = "%Y-%m-%d %H:%M";

pub struct Destination {
    pub account: String,
    pub calendar: String,
    pub label: String,
}

pub fn present(
    ui: &Rc<Ui>,
    zone: glib::TimeZone,
    timing: Timing,
    calendars: Vec<Destination>,
    last_calendar: Option<&str>,
    existing: Option<&Event>,
) {
    if calendars.is_empty() {
        let notice = adw::AlertDialog::new(
            Some("No writable calendar"),
            Some("Enable a calendar you can write to, then refresh the calendar view."),
        );
        notice.add_response("close", "Close");
        notice.set_close_response("close");
        notice.present(Some(&ui.window));
        return;
    }

    let edit = existing.and_then(|event| event.edit.clone());
    let heading = match &edit {
        Some(version) if version.occurrence => "Edit this occurrence",
        Some(_) => "Edit event",
        None => "New event",
    };
    let dialog = adw::Dialog::builder()
        .title(heading)
        .content_width(520)
        .content_height(500)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::builder().label("Save").css_classes(["suggested-action"]).build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    toolbar.add_top_bar(&header);

    let form = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(20)
        .margin_bottom(20)
        .margin_start(24)
        .margin_end(24)
        .build();
    let values = calendars.iter().map(|item| item.label.as_str()).collect::<Vec<_>>();
    let calendar = gtk::DropDown::from_strings(&values);
    if let Some(index) = last_calendar.and_then(|id| calendars.iter().position(|item| item.calendar == id)) {
        calendar.set_selected(index as u32);
    }
    let title = gtk::Entry::new();
    title.set_placeholder_text(Some("Event title"));
    let (from, until, end_label, hint) = match timing {
        Timing::Timed { start, end } => (format_time(start, &zone, DATE_FORMAT),
            format_time(end, &zone, DATE_FORMAT), "End", format!("{} · YYYY-MM-DD HH:MM", zone.identifier())),
        Timing::AllDay { start, end } => (start.to_string(), end.pred_opt().unwrap_or(start).to_string(),
            "Last day", "All day · YYYY-MM-DD".into()),
    };
    let start_field = gtk::Entry::builder().text(from).build();
    let end_field = gtk::Entry::builder().text(until).build();
    let zone_hint = label(&hint, "dim-label");
    let location = gtk::Entry::new();
    let description = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(8).right_margin(8).top_margin(6).bottom_margin(6).build();
    let notes = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(94).vexpand(true).has_frame(true).child(&description).build();

    add_field(&form, "Title", &title);
    if let Some(event) = existing {
        title.set_text(&event.title);
        location.set_text(&event.location);
        description.buffer().set_text(&event.description);
        add_field(&form, "Calendar", &label(&calendars[0].label, ""));
    } else {
        add_field(&form, "Calendar", &calendar);
    }
    let times = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    for (name, field) in [("Start", &start_field), (end_label, &end_field)] {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        column.set_hexpand(true);
        add_field(&column, name, field);
        times.append(&column);
    }
    form.append(&times);
    form.append(&zone_hint);
    add_field(&form, "Location", &location);
    add_field(&form, "Description", &notes);
    description.update_property(&[gtk::accessible::Property::Label("Description")]);
    if existing.is_some_and(|event| event.attendees.iter().any(|guest| !guest.organizer) || event.attendees_omitted) {
        form.append(&label("Google Calendar will notify guests of changes.", "dim-label"));
    }
    let feedback = label("", "error");
    feedback.set_wrap(true);
    feedback.set_visible(false);
    form.append(&feedback);
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
        .child(&form).build();
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar));

    let weak_dialog = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = weak_dialog.upgrade() {
            dialog.close();
        }
    });

    let weak_dialog = dialog.downgrade();
    let weak_ui = Rc::downgrade(ui);
    let initial_id = existing.and_then(|event| event.id.clone())
        .unwrap_or_else(|| glib::uuid_string_random().replace('-', ""));
    let focus_title = title.clone();
    save.connect_clicked(move |button| {
        let (Some(dialog), Some(ui)) = (weak_dialog.upgrade(), weak_ui.upgrade()) else { return };
        let result = (|| {
            let title = title.text().trim().to_owned();
            if title.is_empty() {
                return Err("Enter a title.");
            }
            let destination = calendars.get(calendar.selected() as usize).ok_or("Choose a calendar.")?;
            let timing = edited_timing(&timing, &start_field.text(), &end_field.text(), &zone)?;
            let buffer = description.buffer();
            Ok(SaveRequest {
                operation: if edit.is_some() { "update" } else { "create" },
                account: destination.account.clone(),
                calendar: destination.calendar.clone(),
                id: initial_id.clone(),
                title,
                location: location.text().trim().to_owned(),
                description: buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string(),
                timing,
                edit: edit.clone(),
            })
        })();
        let request = match result {
            Ok(request) => request,
            Err(error) => {
                feedback.set_text(error);
                feedback.set_visible(true);
                return;
            }
        };

        feedback.set_visible(false);
        form.set_sensitive(false);
        cancel.set_sensitive(false);
        button.set_sensitive(false);
        button.set_label("Saving…");
        dialog.set_can_close(false);
        let (form, cancel, button, feedback) = (form.clone(), cancel.clone(), button.clone(), feedback.clone());
        ui.save_event(request, move |result| {
            dialog.set_can_close(true);
            match result {
                Ok(()) => { dialog.close(); }
                Err(error) => {
                    form.set_sensitive(true);
                    cancel.set_sensitive(true);
                    button.set_sensitive(true);
                    button.set_label("Save");
                    feedback.set_text(&error);
                    feedback.set_visible(true);
                }
            }
        });
    });
    dialog.present(Some(&ui.window));
    focus_title.grab_focus();
}

fn add_field(container: &gtk::Box, name: &str, input: &impl IsA<gtk::Widget>) {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let caption = label(name, "heading");
    caption.set_mnemonic_widget(Some(input));
    input.as_ref().update_property(&[gtk::accessible::Property::Label(name)]);
    group.append(&caption);
    group.append(input);
    container.append(&group);
}

fn edited_timing(original: &Timing, begin: &str, finish: &str, zone: &glib::TimeZone) -> Result<Timing, &'static str> {
    match *original {
        Timing::Timed { start, end } => {
            let start = parse_time(begin, zone, start)?;
            let end = parse_time(finish, zone, end)?;
            if start >= end { return Err("The end must be after the start."); }
            Ok(Timing::Timed { start, end })
        }
        Timing::AllDay { .. } => {
            let parse = |text: &str| NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
                .map_err(|_| "Use YYYY-MM-DD for the start and last day.");
            let start = parse(begin)?;
            let end = parse(finish)?.succ_opt().ok_or("Choose an earlier last day.")?;
            if start >= end { return Err("The last day must be on or after the start."); }
            Ok(Timing::AllDay { start, end })
        }
    }
}

fn parse_time(text: &str, zone: &glib::TimeZone, original: i64) -> Result<i64, &'static str> {
    let text = text.trim();
    if text == format_time(original, zone, DATE_FORMAT) {
        return Ok(original);
    }
    if let Ok(input) = DateTime::parse_from_str(text, "%Y-%m-%d %H:%M%:z") {
        let timestamp = input.timestamp();
        if format_time(timestamp, zone, "%Y-%m-%d %H:%M%:z") == text {
            return Ok(timestamp);
        }
        return Err("That UTC offset doesn’t match the displayed time zone.");
    }
    let local = NaiveDateTime::parse_from_str(text, DATE_FORMAT)
        .map_err(|_| "Use YYYY-MM-DD HH:MM for the start and end.")?;
    let local_seconds = local.and_utc().timestamp();
    let mut candidates = [glib::TimeType::Standard, glib::TimeType::Daylight].into_iter()
        .filter_map(|kind| {
            let interval = zone.find_interval(kind, local_seconds);
            if interval < 0 {
                return None;
            }
            let timestamp = local_seconds - i64::from(zone.offset(interval));
            in_zone(timestamp, zone)?.format(DATE_FORMAT).ok()
                .filter(|formatted| formatted == text).map(|_| timestamp)
        }).collect::<Vec<_>>();
    candidates.dedup();
    match candidates.as_slice() {
        [timestamp] => Ok(*timestamp),
        [] => Err("That local time doesn’t exist in this time zone."),
        _ => Err("That local time occurs twice. Add its UTC offset, such as +11:00."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_day_editor_treats_the_last_day_as_inclusive() {
        let start = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let original = Timing::AllDay { start, end: start.succ_opt().unwrap() };
        let zone = glib::TimeZone::utc();
        assert!(matches!(edited_timing(&original, "2026-12-10", "2026-12-10", &zone),
            Ok(Timing::AllDay { end, .. }) if end == start.succ_opt().unwrap()));
        assert!(edited_timing(&original, "2026-12-10", "2026-12-09", &zone).is_err());
    }

    #[test]
    fn event_time_parser_checks_gaps_and_preserves_the_selected_side_of_a_fold() {
        let zone = glib::TimeZone::from_identifier(Some("Australia/Sydney")).unwrap();
        assert!(parse_time("2026-10-04 02:15", &zone, 0).is_err());
        assert!(parse_time("2026-04-05 02:15", &zone, 0).is_err());
        let first = parse_time("2026-04-05 02:15+11:00", &zone, 0).unwrap();
        let second = parse_time("2026-04-05 02:15+10:00", &zone, 0).unwrap();
        assert_eq!(second - first, 3600);
        assert_eq!(parse_time("2026-04-05 02:15", &zone, second), Ok(second));
    }
}
