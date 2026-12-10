use adw::prelude::*;
use gtk::{gio, pango};
use std::rc::Rc;

use crate::{
    calendar::{Attendee, Entry, Event},
    ui::{Ui, label},
};

pub fn present(ui: &Rc<Ui>, entry: &Entry, summary: &str) {
    let window = &ui.window;
    let event = &entry.event;
    let dialog = adw::AlertDialog::new(Some(&event.title), Some(summary));
    dialog.set_follows_content_size(false);
    dialog.set_content_width(720);
    dialog.add_response("close", "Close");
    dialog.set_default_response(Some("close"));
    dialog.set_close_response("close");

    set_details(&dialog, ui, entry);

    if ui.can_edit(entry) {
        dialog.add_response("edit", "Edit");
        let ui = Rc::downgrade(ui);
        let entry = entry.clone();
        dialog.connect_response(Some("edit"), move |_, _| {
            if let Some(ui) = ui.upgrade() { ui.edit_event(&entry); }
        });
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

    dialog.set_focus(dialog.default_widget().as_ref());
    dialog.present(Some(window));
}

fn set_details(dialog: &adw::AlertDialog, ui: &Rc<Ui>, entry: &Entry) {
    let event = &entry.event;
    let sections = gtk::Box::new(gtk::Orientation::Vertical, 12);
    if entry.event.id.is_some() && let Some(attendee) = event.my_attendee() {
        let occurrence = event.invitation.as_ref().is_some_and(|i| i.recurrence_id.is_some());
        let heading = if occurrence { "Your response for this occurrence" } else { "Your response" };
        sections.append(&label(heading, "section-title"));
        let feedback = label(response_label(&attendee.response).unwrap_or("Awaiting reply"), "muted");
        feedback.set_wrap(true);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        buttons.add_css_class("linked");
        for (title, response) in [("Accept", "accepted"), ("Decline", "declined"), ("Maybe", "tentative")] {
            let button = gtk::Button::with_label(title);
            button.set_hexpand(true);
            button.set_sensitive(response != attendee.response);
            buttons.append(&button);
            let weak_ui = Rc::downgrade(ui);
            let parent = dialog.downgrade();
            let entry = entry.clone();
            let feedback = feedback.clone();
            button.connect_clicked(move |button| {
                let (Some(ui), Some(dialog), Some(row)) = (weak_ui.upgrade(), parent.upgrade(), button.parent()) else { return };
                row.set_sensitive(false);
                dialog.set_can_close(false);
                dialog.set_response_enabled("close", false);
                if dialog.has_response("edit") { dialog.set_response_enabled("edit", false); }
                if dialog.has_response("join") { dialog.set_response_enabled("join", false); }
                feedback.set_text("Saving response…");
                let feedback = feedback.clone();
                let mut updated = entry.clone();
                let owner = ui.clone();
                ui.respond(&entry, response, move |result| {
                    dialog.set_can_close(true);
                    dialog.set_response_enabled("close", true);
                    if dialog.has_response("edit") { dialog.set_response_enabled("edit", true); }
                    if dialog.has_response("join") { dialog.set_response_enabled("join", true); }
                    match result {
                        Ok(()) => {
                            updated.event.record_response(response);
                            set_details(&dialog, &owner, &updated);
                        }
                        Err(error) => {
                            row.set_sensitive(true);
                            feedback.set_text(&error);
                        }
                    }
                });
            });
        }
        sections.append(&buttons);
        sections.append(&feedback);
    }
    if !event.description.trim().is_empty() {
        let body = label(&event.description, "");
        body.set_wrap(true);
        body.set_wrap_mode(pango::WrapMode::WordChar);
        body.set_selectable(true);
        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(145).propagate_natural_height(true).child(&body).build();
        sections.append(&label("Description", "section-title"));
        sections.append(&scroll);
    }
    if !event.attendees.is_empty() || event.attendees_omitted {
        sections.append(&attendee_list(event));
    }
    if sections.first_child().is_some() {
        dialog.set_extra_child(Some(&sections));
    }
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
    let response = response_label(&attendee.response);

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

fn response_label(response: &str) -> Option<&'static str> {
    match response {
        "accepted" => Some("Accepted"),
        "declined" => Some("Declined"),
        "tentative" => Some("Maybe"),
        "needsAction" => Some("Awaiting reply"),
        "delegated" => Some("Delegated"),
        _ => None,
    }
}
