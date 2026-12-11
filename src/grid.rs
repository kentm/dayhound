use adw::prelude::*;
use chrono::{Datelike, NaiveDate};
use gtk::{gdk, glib, pango};
use std::{cell::Cell, rc::Rc};

use crate::{
    calendar::{Day, Entry, Timing, Zones, format_date, format_time, timed_layout},
    event_details,
    ui::{Ui, label},
};

pub const HOUR_HEIGHT: f64 = 66.0;
const RULER_WIDTH: i32 = 56;

fn column_box() -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Horizontal)
        .homogeneous(true).hexpand(true).build()
}

fn zone_width(zones: &Zones) -> i32 {
    RULER_WIDTH * (if zones.secondary.is_some() { 2 } else { 1 })
}

fn ruler_group(zones: &Zones) -> gtk::Box {
    let rulers = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    rulers.add_css_class("ruler-group");
    rulers.set_width_request(zone_width(zones));
    rulers
}

fn zone_caption(zone: &glib::TimeZone, sample: i64) -> gtk::Label {
    let id = zone.identifier();
    let name = id.rsplit('/').next().unwrap_or(id.as_str()).replace('_', " ");
    let value = format_time(sample, zone, "%Z");
    let caption = label(&value, "zone-caption");
    caption.set_width_request(RULER_WIDTH);
    caption.set_xalign(0.5);
    caption.set_ellipsize(pango::EllipsizeMode::End);
    caption.set_tooltip_text(Some(&format!("{name} · {id}")));
    caption
}

fn day_header(date: NaiveDate, selected: NaiveDate, today: NaiveDate) -> gtk::Box {
    let head = gtk::Box::new(gtk::Orientation::Vertical, 2);
    head.add_css_class("day-heading");
    if date == today {
        head.add_css_class("current-day");
    } else if date == selected {
        head.add_css_class("selected-day");
    } else if date.weekday().number_from_monday() >= 6 {
        head.add_css_class("weekend");
    }
    head.append(&label(&format_date(date, "%a"), "weekday"));
    head.append(&label(&date.day().to_string(), "day-number"));
    head
}

fn natural_color(input: &str) -> String {
    let rgba = gdk::RGBA::parse(input).unwrap_or(gdk::RGBA::new(0.64, 0.58, 0.95, 1.0));
    format!(
        "{:02x}{:02x}{:02x}",
        (rgba.red() * 255.0).round() as u8,
        (rgba.green() * 255.0).round() as u8,
        (rgba.blue() * 255.0).round() as u8
    )
}

pub fn color_class(input: &str) -> String {
    format!("calendar-color-{}", natural_color(input))
}

pub fn color_rules(input: &str) -> String {
    let hex = natural_color(input);
    format!(
        "\n.calendar-dot.calendar-color-{hex} {{ color: #{hex}; }}\n\
         .event.calendar-color-{hex} {{ background: alpha(#{hex}, .18); border-left-color: #{hex}; }}\n\
         .event.calendar-color-{hex}:hover {{ background: alpha(#{hex}, .32); }}"
    )
}

fn details(entry: &Entry, zones: &Zones) -> String {
    let time = match entry.event.timing {
        Timing::Timed { start, end } => {
            let display = |zone: &glib::TimeZone| {
                format!(
                    "{} – {}",
                    format_time(start, zone, "%a, %e %b · %H:%M %Z"),
                    format_time(end, zone, "%a, %e %b · %H:%M %Z")
                )
            };
            let mut result = display(&zones.primary);
            if let Some(zone) = &zones.secondary {
                result.push_str(&format!("\n{}", display(zone)));
            }
            result
        }
        Timing::AllDay { start, end } if end.pred_opt() == Some(start) => {
            format!("All day · {}", format_date(start, "%a, %e %b %Y"))
        }
        Timing::AllDay { start, end } => {
            format!("All day · {} – {}", format_date(start, "%a, %e %b"), format_date(end.pred_opt().unwrap_or(start), "%a, %e %b %Y"))
        }
    };
    let mut details = format!("{time}\n{}", entry.calendar);
    let location_is_link = entry.event.meeting.as_ref().is_some_and(|link| {
        entry.event.location.trim() == link.url
    });
    if !entry.event.location.is_empty() && !location_is_link {
        details.push_str(&format!("\n{}", entry.event.location));
    }
    if entry.event.declined && entry.event.invitation.is_none() {
        details.push_str("\nDeclined");
    }
    details
}

fn event_button(ui: &Rc<Ui>, entry: &Entry, zones: &Zones, height: i32, time: Option<&str>) -> gtk::Button {
    let button = gtk::Button::builder().css_classes(["event"]).build();
    button.add_css_class(&color_class(&entry.color));
    if entry.event.declined {
        button.add_css_class("declined");
    }
    let summary = label(&entry.event.title, "event-title");
    summary.set_ellipsize(pango::EllipsizeMode::End);
    summary.set_width_chars(1);
    let display = gtk::Box::new(gtk::Orientation::Vertical, 1);
    if height >= 42 && let Some(time) = time {
        let caption = label(time, "event-time");
        caption.set_ellipsize(pango::EllipsizeMode::End);
        caption.set_width_chars(1);
        display.append(&caption);
    }
    display.append(&summary);
    button.set_child(Some(&display));
    let details = details(entry, zones);
    let title = entry.event.title.clone();
    let entry = entry.clone();
    button.set_tooltip_text(Some(&format!("{title}\n{details}")));
    button.update_property(&[gtk::accessible::Property::Label(&title)]);
    let weak = Rc::downgrade(ui);
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            event_details::present(&ui, &entry, &details);
        }
    });
    button
}

pub fn month(ui: &Rc<Ui>, selected: NaiveDate, days: &[Day], entries: &[Entry], zones: &Zones) -> gtk::ScrolledWindow {
    let table = gtk::Grid::builder().column_homogeneous(true).hexpand(true).build();
    table.add_css_class("month-grid");
    let today = ui.today();
    for (index, day) in days.iter().enumerate() {
        let column = (index % 7) as i32;
        if index < 7 {
            let weekday = label(&format_date(day.date, "%a"), "month-weekday");
            table.attach(&weekday, column, 0, 1, 1);
        }
        let cell = gtk::Box::new(gtk::Orientation::Vertical, 3);
        cell.add_css_class("month-cell");
        if day.date.month() != selected.month() {
            cell.add_css_class("outside-month");
        }
        if day.date == today {
            cell.add_css_class("current-day");
        }
        cell.set_size_request(-1, 103);
        cell.set_vexpand(true);
        let number = gtk::Button::builder().label(day.date.day().to_string())
            .halign(gtk::Align::Start).css_classes(["month-number"]).build();
        let weak = Rc::downgrade(ui);
        let date = day.date;
        number.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() { ui.open_day(date); }
        });
        cell.append(&number);
        let mut events: Vec<_> = entries.iter().filter(|entry| day.contains(&entry.event)).collect();
        events.sort_by_key(|entry| match entry.event.timing {
            Timing::AllDay { .. } => i64::MIN,
            Timing::Timed { start, .. } => start,
        });
        for entry in events.iter().take(2) {
            cell.append(&event_button(ui, entry, zones, 20, None));
        }
        if events.len() > 2 {
            let more = gtk::Button::builder().label(format!("+{} more", events.len() - 2))
                .halign(gtk::Align::Start).css_classes(["overflow-button", "flat"]).build();
            let weak = Rc::downgrade(ui);
            more.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() { ui.open_day(date); }
            });
            cell.append(&more);
        }
        table.attach(&cell, column, (index / 7 + 1) as i32, 1, 1);
    }
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
        .child(&table).vexpand(true).build()
}

fn all_day(ui: &Rc<Ui>, days: &[Day], entries: &[Entry], zones: &Zones) -> gtk::Box {
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    strip.add_css_class("all-day-strip");
    let caption = label("All day", "all-day-caption");
    caption.set_width_request(zone_width(zones));
    strip.append(&caption);
    let columns = column_box();
    for day in days {
        let cell = gtk::Box::new(gtk::Orientation::Vertical, 3);
        cell.add_css_class("all-day-cell");
        let events: Vec<_> = entries.iter().filter(|entry| {
            matches!(entry.event.timing, Timing::AllDay { .. }) && day.contains(&entry.event)
        }).collect();
        for entry in events.iter().take(3) {
            cell.append(&event_button(ui, entry, zones, 20, None));
        }
        if events.len() > 3 {
            let more = gtk::Button::builder().label(format!("+{} more", events.len() - 3))
                .halign(gtk::Align::Start).css_classes(["overflow-button", "flat"]).build();
            let weak = Rc::downgrade(ui);
            let list = gtk::Box::new(gtk::Orientation::Vertical, 5);
            for entry in &events[3..] {
                list.append(&event_button(ui, entry, zones, 30, None));
            }
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(220)
                .child(&list)
                .build();
            more.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    let dialog = adw::AlertDialog::new(Some("All-day events"), None);
                    dialog.set_extra_child(Some(&scroll));
                    dialog.add_response("close", "Close");
                    dialog.set_close_response("close");
                    dialog.present(Some(&ui.window));
                }
            });
            cell.append(&more);
        }
        columns.append(&cell);
    }
    strip.append(&columns);
    strip
}

fn hour_labels(values: &[String], height: i32, class: &str) -> gtk::Fixed {
    let ruler = gtk::Fixed::new();
    ruler.set_size_request(RULER_WIDTH, height);
    ruler.add_css_class(class);
    for (hour, value) in values.iter().enumerate() {
        let tick = label(value, "hour-label");
        tick.set_width_request(RULER_WIDTH - 4);
        tick.set_xalign(0.5);
        tick.set_ellipsize(pango::EllipsizeMode::End);
        if value.starts_with('−') || value.starts_with('+') {
            tick.set_tooltip_text(Some("Day offset from the date at the top of the column"));
        }
        ruler.put(&tick, 2.0, hour as f64 * HOUR_HEIGHT + 4.0);
    }
    ruler
}

pub fn schedule(
    ui: &Rc<Ui>, selected: NaiveDate, days: &[Day], entries: &[Entry], zones: &Zones,
) -> (gtk::Box, gtk::ScrolledWindow, Vec<gtk::DrawingArea>) {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 0);
    group.set_vexpand(true);
    let day_headers = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    day_headers.add_css_class("day-header-row");
    let captions = ruler_group(zones);
    let reference = days.iter().find(|day| day.date == selected).unwrap_or(&days[0]);
    let sample = reference.start + 12 * 3600;
    captions.append(&zone_caption(&zones.primary, sample));
    if let Some(zone) = &zones.secondary {
        captions.append(&zone_caption(zone, sample));
    }
    day_headers.append(&captions);
    let columns = column_box();
    let today = ui.today();
    for day in days {
        columns.append(&day_header(day.date, selected, today));
    }
    day_headers.append(&columns);
    group.append(&day_headers);
    group.append(&all_day(ui, days, entries, zones));

    // Nominal rulers use the first ordinary day in the range. A day on either
    // zone’s transition renders its own actual times next to the affected rows.
    let typical = days.iter().find(|day| day.end - day.start == 86400).unwrap_or(reference);
    let primary = typical.labels(&zones.primary, false);
    let secondary = zones.secondary.as_ref().map(|zone| typical.labels(zone, true));
    let height = days.iter().map(|day| y(day.end - day.start).ceil() as i32).max().unwrap_or(0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let rulers = ruler_group(zones);
    rulers.append(&hour_labels(&primary, height, "primary-ruler"));
    if let Some(values) = &secondary {
        rulers.append(&hour_labels(values, height, "secondary-ruler"));
    }
    row.append(&rulers);
    let columns = column_box();
    let mut drawings = Vec::with_capacity(days.len());
    let selection = Rc::new(Cell::new(None));
    for &day in days {
        let local = day.labels(&zones.primary, false);
        let other = zones.secondary.as_ref().map(|zone| day.labels(zone, true));
        let anomalies = (0..local.len()).map(|index| {
            let local_label = (local.get(index) != primary.get(index)).then(|| {
                let stamp = day.start + index as i64 * 3600;
                format_time(stamp, &zones.primary, "%H:%M %Z")
            });
            let secondary_label = other.as_ref().zip(secondary.as_ref()).and_then(|(day, ruler)| {
                (day.get(index) != ruler.get(index)).then(|| day[index].clone())
            });
            match (local_label, secondary_label) {
                (Some(local), Some(other)) => format!("{local} · {other}"),
                (Some(text), None) | (None, Some(text)) => text,
                (None, None) => String::new(),
            }
        }).collect::<Vec<_>>();
        let (column, drawing) = timeline_day(ui, day, entries, zones, height, anomalies, selection.clone());
        columns.append(&column);
        drawings.push(drawing);
    }
    add_drag_selection(ui, &columns, days, selection, &drawings);
    row.append(&columns);
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
        .overlay_scrolling(true).child(&row).vexpand(true).build();
    group.append(&scroll);
    (group, scroll, drawings)
}

fn y(seconds: i64) -> f64 {
    seconds as f64 * HOUR_HEIGHT / 3600.0
}

const QUARTER_HOUR: i64 = 900;
type Selection = Rc<Cell<Option<(i64, i64)>>>;

fn time_at(days: &[Day], width: i32, x: f64, row: f64, round: bool) -> Option<i64> {
    if width <= 0 || days.is_empty() {
        return None;
    }
    let column = ((x / f64::from(width) * days.len() as f64) as usize).min(days.len() - 1);
    let day = days[column];
    let slot = row / y(QUARTER_HOUR);
    let snapped = (if round { slot.round() } else { slot.floor() }) as i64 * QUARTER_HOUR;
    Some((day.start + snapped).clamp(day.start, day.end))
}

fn add_drag_selection(
    ui: &Rc<Ui>, columns: &gtk::Box, days: &[Day], selection: Selection, drawings: &[gtk::DrawingArea],
) {
    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let days: Rc<[Day]> = days.into();
    let anchor = Rc::new(Cell::new(None));
    let begin_days = days.clone();
    let begin_anchor = anchor.clone();
    drag.connect_drag_begin(move |drag, x, row| {
        let Some(columns) = drag.widget() else { return };
        let mut target = columns.pick(x, row, gtk::PickFlags::DEFAULT);
        while let Some(widget) = target {
            if widget.has_css_class("event") {
                drag.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            if widget == columns {
                break;
            }
            target = widget.parent();
        }
        begin_anchor.set(time_at(&begin_days, columns.width(), x, row, false));
    });

    let range = move |drag: &gtk::GestureDrag, dx: f64, dy: f64| {
        let start = anchor.get()?;
        let (x, row) = drag.start_point()?;
        if dx.hypot(dy) < 4.0 {
            return None;
        }
        let end = time_at(&days, drag.widget()?.width(), x + dx, row + dy, true)?;
        (start != end).then(|| (start.min(end), start.max(end)))
    };
    let range = Rc::new(range);
    let redraw = {
        let drawings: Vec<_> = drawings.iter().map(|drawing| drawing.downgrade()).collect();
        move |value| {
            selection.set(value);
            for drawing in &drawings {
                if let Some(drawing) = drawing.upgrade() {
                    drawing.queue_draw();
                }
            }
        }
    };
    let update = redraw.clone();
    let update_range = range.clone();
    drag.connect_drag_update(move |drag, dx, dy| {
        let value = update_range(drag, dx, dy);
        if value.is_some() {
            drag.set_state(gtk::EventSequenceState::Claimed);
        }
        update(value);
    });
    let weak = Rc::downgrade(ui);
    let finish = redraw.clone();
    drag.connect_drag_end(move |drag, dx, dy| {
        let value = range(drag, dx, dy);
        finish(None);
        if let (Some((start, end)), Some(ui)) = (value, weak.upgrade()) {
            ui.open_event_editor(start, end);
        }
    });
    drag.connect_cancel(move |_, _| redraw(None));
    columns.add_controller(drag);
}

pub fn now_line_position(day: Day, timestamp: i64) -> Option<f64> {
    (day.start..day.end).contains(&timestamp).then(|| y(timestamp - day.start))
}

fn timeline_day(
    ui: &Rc<Ui>, day: Day, entries: &[Entry], zones: &Zones, height: i32, anomalies: Vec<String>,
    selection: Selection,
) -> (gtk::Overlay, gtk::DrawingArea) {
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("timeline-day");
    if day.date.weekday().number_from_monday() >= 6 {
        overlay.add_css_class("weekend");
    }
    let canvas = gtk::DrawingArea::builder().content_height(height).hexpand(true).build();
    canvas.add_css_class("timeline-guides");
    let demo_time = ui.demo_time();
    canvas.set_draw_func(move |widget, context, width, _| {
        let accent = widget.color();
        let text = widget.parent().map(|parent| parent.color()).unwrap_or(accent);
        let accent_with_opacity = |opacity| {
            context.set_source_rgba(accent.red().into(), accent.green().into(), accent.blue().into(), opacity);
        };
        context.set_line_width(1.0);
        let down = y(day.end - day.start);
        for tick in (day.start..day.end).step_by(1800) {
            context.set_source_rgba(text.red() as f64, text.green() as f64, text.blue() as f64,
                if (tick - day.start) % 3600 == 0 { 0.12 } else { 0.045 });
            let row = y(tick - day.start).round() + 0.5;
            context.move_to(0.0, row);
            context.line_to(width as f64, row);
            let _ = context.stroke();
        }
        if let Some((start, end)) = selection.get() {
            let top = start.max(day.start);
            let bottom = end.min(day.end);
            if top < bottom {
                context.rectangle(2.0, y(top - day.start), f64::from(width) - 4.0, y(bottom - top));
                accent_with_opacity(0.32);
                let _ = context.fill_preserve();
                accent_with_opacity(0.95);
                let _ = context.stroke();
            }
        }
        let now = demo_time.unwrap_or_else(|| glib::real_time().div_euclid(1_000_000));
        if let Some(row) = now_line_position(day, now) {
            accent_with_opacity(0.94);
            context.set_line_width(2.0);
            context.move_to(0.0, row);
            context.line_to(width as f64, row);
            let _ = context.stroke();
            context.arc(4.0, row, 3.5, 0.0, std::f64::consts::TAU);
            let _ = context.fill();
        }
        if down < f64::from(height) {
            context.set_source_rgba(text.red() as f64, text.green() as f64, text.blue() as f64, 0.05);
            context.rectangle(0.0, down, width as f64, f64::from(height) - down);
            let _ = context.fill();
        }
    });
    overlay.set_child(Some(&canvas));
    let layers = gtk::Fixed::new();
    layers.set_halign(gtk::Align::Fill);
    layers.set_valign(gtk::Align::Fill);
    overlay.add_overlay(&layers);
    overlay.set_measure_overlay(&layers, false);
    overlay.set_clip_overlay(&layers, true);
    for (hour, value) in anomalies.iter().enumerate().filter(|(_, value)| !value.is_empty()) {
        let mark = label(value, "zone-transition");
        mark.set_tooltip_text(Some(value));
        mark.set_ellipsize(pango::EllipsizeMode::End);
        mark.set_max_width_chars(14);
        layers.put(&mark, 4.0, hour as f64 * HOUR_HEIGHT + 3.0);
    }

    let mut blocks = Vec::new();
    for position in timed_layout(day, entries) {
        let start = y(position.start - day.start);
        let height = (y(position.end - position.start).round() as i32 - 2).max(19);
        let time = format_time(position.start, &zones.primary, "%H:%M");
        let card = event_button(ui, position.entry, zones, height, Some(&time));
        card.set_size_request(34, height);
        layers.put(&card, 4.0, start + 1.0);
        blocks.push((card, position.lane, position.lane_count, start, height));
    }
    canvas.connect_resize(move |_, width, _| {
        for (card, lane, lanes, start, height) in &blocks {
            let lane_width = f64::from(width - 7).max(1.0) / *lanes as f64;
            card.set_size_request(((lane_width - 3.0) as i32).max(1), *height);
            layers.move_(card, 4.0 + lane_width * *lane as f64, start + 1.0);
        }
    });
    (overlay, canvas)
}
