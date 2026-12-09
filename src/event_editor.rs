use std::rc::Rc;

use adw::prelude::*;
use chrono::{DateTime, NaiveDateTime};
use gtk::glib;

use crate::{
    backend::CreateRequest,
    calendar::{format_time, in_zone},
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
    start: i64,
    end: i64,
    calendars: Vec<Destination>,
    last_calendar: Option<&str>,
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

    let dialog = adw::Dialog::builder()
        .title("New event")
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
    let start_field = gtk::Entry::builder().text(format_time(start, &zone, DATE_FORMAT)).build();
    let end_field = gtk::Entry::builder().text(format_time(end, &zone, DATE_FORMAT)).build();
    let zone_hint = label(&format!("{} · YYYY-MM-DD HH:MM", zone.identifier()), "dim-label");
    let location = gtk::Entry::new();
    let description = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(8).right_margin(8).top_margin(6).bottom_margin(6).build();
    let notes = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(94).vexpand(true).has_frame(true).child(&description).build();

    add_field(&form, "Title", &title);
    add_field(&form, "Calendar", &calendar);
    let times = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    for (name, field) in [("Start", &start_field), ("End", &end_field)] {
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
    let initial_id = glib::uuid_string_random().replace('-', "");
    let focus_title = title.clone();
    save.connect_clicked(move |button| {
        let (Some(dialog), Some(ui)) = (weak_dialog.upgrade(), weak_ui.upgrade()) else { return };
        let result = (|| {
            let title = title.text().trim().to_owned();
            if title.is_empty() {
                return Err("Enter a title.");
            }
            let destination = calendars.get(calendar.selected() as usize).ok_or("Choose a calendar.")?;
            let begin = parse_time(&start_field.text(), &zone, start)?;
            let finish = parse_time(&end_field.text(), &zone, end)?;
            if begin >= finish {
                return Err("The end must be after the start.");
            }
            let buffer = description.buffer();
            Ok(CreateRequest {
                operation: "create",
                account: destination.account.clone(),
                calendar: destination.calendar.clone(),
                id: initial_id.clone(),
                title,
                location: location.text().trim().to_owned(),
                description: buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string(),
                start: begin,
                end: finish,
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
        ui.create_event(request, move |result| {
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
