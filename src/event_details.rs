use adw::prelude::*;
use gtk::{gio, pango};

use crate::{
    calendar::{Attendee, Event},
    ui::label,
};

pub fn present(window: &adw::ApplicationWindow, event: &Event, summary: &str) {
    let dialog = adw::AlertDialog::new(Some(&event.title), Some(summary));
    dialog.add_response("close", "Close");
    dialog.set_default_response(Some("close"));
    dialog.set_close_response("close");

    let has_attendees = !event.attendees.is_empty() || event.attendees_omitted;
    if has_attendees || !event.description.trim().is_empty() {
        let sections = gtk::Box::new(gtk::Orientation::Vertical, 12);
        if !event.description.trim().is_empty() {
            let body = label(&event.description, "");
            body.set_wrap(true);
            body.set_selectable(true);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .max_content_height(145)
                .propagate_natural_height(true)
                .child(&body)
                .build();
            sections.append(&label("Description", "section-title"));
            sections.append(&scroll);
        }
        if has_attendees {
            sections.append(&attendee_list(event));
        }
        dialog.set_content_width(460);
        dialog.set_extra_child(Some(&sections));
    }

    if let Some(link) = &event.meeting {
        dialog.add_response("join", link.provider.join_label());
        dialog.set_response_appearance("join", adw::ResponseAppearance::Suggested);
        let url = link.url.clone();
        let parent = window.downgrade();
        dialog.connect_response(Some("join"), move |_, _| {
            if let Some(window) = parent.upgrade() {
                open_meeting(&window, &url);
            }
        });
    }

    dialog.present(Some(window));
}

fn open_meeting(window: &adw::ApplicationWindow, url: &str) {
    let parent = window.downgrade();
    let context = WidgetExt::display(window).app_launch_context();
    gio::AppInfo::launch_default_for_uri_async(
        url,
        Some(&context),
        gio::Cancellable::NONE,
        move |result| {
            if result.is_err()
                && let Some(window) = parent.upgrade()
            {
                let error = adw::AlertDialog::new(
                    Some("Couldn’t open the meeting link"),
                    Some("Check your default browser and try again."),
                );
                error.add_response("close", "Close");
                error.set_close_response("close");
                error.present(Some(&window));
            }
        },
    );
}

fn attendee_list(event: &Event) -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let heading = if event.attendees_omitted {
        "Attendees".into()
    } else {
        format!("Attendees ({})", event.attendees.len())
    };
    section.append(&label(&heading, "section-title"));

    if !event.attendees.is_empty() {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        for attendee in &event.attendees {
            list.append(&attendee_row(attendee));
        }

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(252)
            .child(&list)
            .build();
        section.append(&scroll);
    }

    if event.attendees_omitted {
        let note = label("The calendar provider shared a partial attendee list.", "muted");
        note.set_wrap(true);
        section.append(&note);
    }

    section
}

fn attendee_row(attendee: &Attendee) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("attendee-row");
    let identity = gtk::Box::new(gtk::Orientation::Vertical, 3);
    identity.set_hexpand(true);

    let name = match (attendee.name.is_empty(), attendee.email.is_empty()) {
        (false, _) => attendee.name.as_str(),
        (true, false) => attendee.email.as_str(),
        (true, true) => "Unnamed attendee",
    };
    let title = label(name, "attendee-name");
    title.set_ellipsize(pango::EllipsizeMode::End);
    title.set_tooltip_text(Some(name));
    identity.append(&title);

    if !attendee.email.is_empty() && !attendee.email.eq_ignore_ascii_case(name) {
        let email = label(&attendee.email, "muted");
        email.set_ellipsize(pango::EllipsizeMode::End);
        email.set_tooltip_text(Some(&attendee.email));
        identity.append(&email);
    }
    row.append(&identity);

    let role = if attendee.organizer {
        Some("Organizer")
    } else if attendee.optional {
        Some("Optional")
    } else {
        None
    };
    let response = match attendee.response.as_str() {
        "accepted" => Some("Accepted"),
        "declined" => Some("Declined"),
        "tentative" => Some("Tentative"),
        "needsAction" => Some("Awaiting reply"),
        "delegated" => Some("Delegated"),
        _ => None,
    };

    if role.is_some() || response.is_some() {
        let info = gtk::Box::new(gtk::Orientation::Vertical, 3);
        info.set_valign(gtk::Align::Center);
        for text in [role, response].into_iter().flatten() {
            let badge = label(text, "muted");
            badge.set_xalign(1.0);
            info.append(&badge);
        }
        row.append(&info);
    }

    row
}
