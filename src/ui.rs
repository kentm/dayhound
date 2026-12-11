use adw::prelude::*;
use chrono::{Datelike, Days, NaiveDate};
use gtk::{gdk, gio, glib, pango};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::Duration,
};

use crate::{
    account_order, backend,
    cache::{Cache, Range},
    calendar::{self, Day, Entry, Event, Feed, Preferences, Timing, View, Zones, format_date},
    demo, event_editor, grid,
    timeline_clock::TimelineClock,
};

struct State {
    preferences: Preferences,
    selected: NaiveDate,
    feed: Feed,
    cache: Cache,
    displayed: Option<(Range, i64)>,
    generation: u64,
    busy: bool,
    writing: bool,
    demo_events: Vec<(String, Event)>,
    error: String,
}

#[derive(Clone, Copy)]
enum TimelineScroll {
    Now,
    Offset(f64),
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    state: RefCell<State>,
    demo: bool,
    process: RefCell<Option<gio::Subprocess>>,
    date_label: gtk::Label,
    mini: gtk::Box,
    calendars: gtk::Box,
    status: gtk::Label,
    spinner: gtk::Spinner,
    body: gtk::Box,
    view_buttons: [gtk::ToggleButton; 3],
    grid_scroll: RefCell<Option<gtk::ScrolledWindow>>,
    scroll_offset: Cell<Option<f64>>,
    pending_scroll: Cell<Option<TimelineScroll>>,
    scroll_timer: RefCell<Option<glib::SourceId>>,
    timeline_clock: Rc<TimelineClock>,
    style: gtk::CssProvider,
}

impl Drop for Ui {
    fn drop(&mut self) {
        if let Some(process) = self.process.get_mut().take() {
            process.force_exit();
        }
        if let Some(timer) = self.scroll_timer.get_mut().take() {
            timer.remove();
        }
    }
}

pub fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label.set_xalign(0.0);
    label
}

pub fn clear(parent: &gtk::Box) {
    while let Some(child) = parent.first_child() {
        parent.remove(&child);
    }
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("flat");
    button
}

fn view_button(title: &str) -> gtk::ToggleButton {
    gtk::ToggleButton::builder().label(title).css_classes(["view-button"]).build()
}

pub fn build(app: &adw::Application, demo_mode: bool) -> Rc<Ui> {
    let style = gtk::CssProvider::new();
    style.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().unwrap(), &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let preferences = if demo_mode {
        Preferences { primary: Some("Australia/Sydney".into()), ..Preferences::default() }
    } else {
        backend::read_preferences()
    };
    let zones = Zones::new(preferences.primary.as_deref(), preferences.secondary.as_deref());
    let selected = if demo_mode {
        demo::today()
    } else {
        zones.today()
    };

    let window = adw::ApplicationWindow::builder()
        .application(app).title("Dayhound").default_width(1320).default_height(870).build();
    window.set_size_request(930, 560);

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.set_top_bar_style(adw::ToolbarStyle::Flat);
    let header = adw::HeaderBar::builder()
        .centering_policy(adw::CenteringPolicy::Strict)
        .css_classes(["app-header"])
        .build();
    let settings_button = gtk::MenuButton::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text("Settings")
        .css_classes(["flat"])
        .build();
    settings_button.update_property(&[gtk::accessible::Property::Label("Settings")]);
    header.pack_end(&settings_button);
    toolbar_view.add_top_bar(&header);

    let split = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    split.set_vexpand(true);
    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar.add_css_class("sidebar");
    sidebar.set_width_request(242);
    sidebar.set_hexpand(false);
    let sidebar_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
    let sidebar_top = gtk::Box::new(gtk::Orientation::Vertical, 20);
    sidebar_top.add_css_class("sidebar-main");
    let mini = gtk::Box::new(gtk::Orientation::Vertical, 8);
    sidebar_top.append(&mini);
    let calendars = gtk::Box::new(gtk::Orientation::Vertical, 7);
    sidebar_top.append(&calendars);
    sidebar_scroll.set_child(Some(&sidebar_top));
    sidebar.append(&sidebar_scroll);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("status-bar");
    let spinner = gtk::Spinner::new();
    let status = label("", "status-text");
    status.set_wrap(true);
    status.set_max_width_chars(22);
    footer.append(&spinner);
    footer.append(&status);
    sidebar.append(&footer);

    let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main.set_hexpand(true);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    toolbar.add_css_class("calendar-toolbar");
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    controls.add_css_class("range-controls");
    let previous = icon_button("go-previous-symbolic", "Previous period");
    let next = icon_button("go-next-symbolic", "Next period");
    let today = gtk::Button::builder().label("Today").css_classes(["today-button"]).build();
    controls.append(&previous);
    controls.append(&next);
    controls.append(&today);
    toolbar.append(&controls);
    let date_label = label("", "range-title");
    date_label.set_hexpand(true);
    date_label.set_ellipsize(pango::EllipsizeMode::End);
    toolbar.append(&date_label);

    let view_switcher = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    view_switcher.add_css_class("view-switcher");
    let view_buttons = [view_button("Month"), view_button("Week"), view_button("3 days")];
    view_buttons[1].set_group(Some(&view_buttons[0]));
    view_buttons[2].set_group(Some(&view_buttons[0]));
    for button in &view_buttons {
        view_switcher.append(button);
    }
    toolbar.append(&view_switcher);
    let refresh = icon_button("view-refresh-symbolic", "Refresh calendars");
    refresh.update_property(&[gtk::accessible::Property::Label("Refresh calendars")]);
    toolbar.append(&refresh);
    let create = icon_button("list-add-symbolic", "New event (Ctrl+N)");
    create.add_css_class("accent");
    create.update_property(&[gtk::accessible::Property::Label("New event")]);
    toolbar.append(&create);
    main.append(&toolbar);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.add_css_class("calendar-body");
    body.set_vexpand(true);
    main.append(&body);

    split.append(&sidebar);
    split.append(&main);
    toolbar_view.set_content(Some(&split));
    window.set_content(Some(&toolbar_view));

    let timeline_clock = TimelineClock::new(&window, demo_mode);
    let ui = Rc::new(Ui {
        window, demo: demo_mode, process: RefCell::default(), mini, calendars, status, spinner,
        date_label, body, view_buttons, grid_scroll: RefCell::default(), scroll_offset: Cell::new(None),
        pending_scroll: Cell::new(None),
        scroll_timer: RefCell::default(),
        timeline_clock,
        style,
        state: RefCell::new(State {
            preferences, selected, feed: Feed::default(),
            cache: if demo_mode { Cache::default() } else { Cache::read() },
            displayed: None,
            generation: 0, busy: false, writing: false, demo_events: Vec::new(), error: String::new(),
        }),
    });

    connect(&previous, &ui, |ui| ui.navigate(false));
    connect(&next, &ui, |ui| ui.navigate(true));
    connect(&today, &ui, |ui| ui.select_date(ui.today()));
    connect(&refresh, &ui, |ui| ui.refresh(true));
    connect(&create, &ui, |ui| ui.new_event());
    let weak = Rc::downgrade(&ui);
    ui.window.connect_close_request(move |_| {
        if weak.upgrade().is_some_and(|ui| ui.state.borrow().writing) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    for (button, view) in ui.view_buttons.iter().zip([View::Month, View::Week, View::ThreeDays]) {
        let weak = Rc::downgrade(&ui);
        button.connect_toggled(move |button| {
            if button.is_active() && let Some(ui) = weak.upgrade() {
                ui.change_view(view);
            }
        });
    }
    settings_button.set_popover(Some(&ui.zone_popover()));
    ui.install_shortcuts(app);
    let weak = Rc::downgrade(&ui);
    ui.window.connect_is_active_notify(move |window| {
        if window.is_active() && let Some(ui) = weak.upgrade() {
            ui.center_now();
        }
    });
    if !demo_mode {
        let weak = Rc::downgrade(&ui);
        glib::timeout_add_seconds_local(60, move || {
            let Some(ui) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ui.window.is_mapped() && !ui.state.borrow().busy {
                ui.refresh(false);
            }
            glib::ControlFlow::Continue
        });
    }
    ui.render();
    ui.refresh(false);
    ui.window.present();
    ui
}

fn connect(button: &gtk::Button, ui: &Rc<Ui>, callback: impl Fn(&Rc<Ui>) + 'static) {
    let weak = Rc::downgrade(ui);
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            callback(&ui);
        }
    });
}

impl Ui {
    fn zones(&self) -> Zones {
        let state = self.state.borrow();
        Zones::new(state.preferences.primary.as_deref(), state.preferences.secondary.as_deref())
    }

    pub fn today(&self) -> NaiveDate {
        if self.demo {
            demo::today()
        } else {
            self.zones().today()
        }
    }

    pub fn demo_time(&self) -> Option<i64> {
        self.demo.then(demo::now)
    }

    fn new_event(self: &Rc<Self>) {
        let zones = self.zones();
        let date = self.state.borrow().selected;
        let day = Day::new(date, &zones.primary);
        let now = self.demo_time().unwrap_or_else(wall_seconds);
        let start = if (day.start..day.end - 900).contains(&now) {
            day.start + ((now - day.start) / 900 + 1) * 900
        } else {
            glib::DateTime::new(&zones.primary, date.year(), date.month() as i32,
                date.day() as i32, 9, 0, 0.0).map_or(day.start, |date_time| date_time.to_unix())
        };
        self.open_event_editor(start, start + 1800);
    }

    pub fn open_event_editor(self: &Rc<Self>, start: i64, end: i64) {
        if self.window.visible_dialog().is_some() {
            return;
        }
        let state = self.state.borrow();
        let calendars = state.feed.accounts.iter().flat_map(|account| {
            account.calendars.iter().filter(|calendar| calendar.enabled && calendar.writable == Some(true))
                .map(|calendar| event_editor::Destination {
                    account: account.id.clone(),
                    calendar: calendar.id.clone(),
                    label: format!("{} · {}", calendar.label, account.label),
                })
        }).collect();
        let last_calendar = state.preferences.last_event_calendar.clone();
        drop(state);
        event_editor::present(self, self.zones().primary, Timing::Timed { start, end }, calendars, last_calendar.as_deref(), None);
    }

    fn edit_destination(&self, entry: &Entry) -> Option<event_editor::Destination> {
        entry.event.id.as_ref()?;
        entry.event.edit.as_ref()?;
        let state = self.state.borrow();
        let account = state.feed.accounts.iter().find(|account| account.id == entry.account_id)?;
        let calendar = account.calendars.iter().find(|calendar| calendar.id == entry.calendar_id)?;
        (calendar.enabled && calendar.owned == Some(true) && calendar.writable == Some(true))
            .then(|| event_editor::Destination {
                account: account.id.clone(), calendar: calendar.id.clone(),
                label: format!("{} · {}", calendar.label, account.label),
            })
    }

    pub fn can_edit(&self, entry: &Entry) -> bool {
        self.edit_destination(entry).is_some()
    }

    pub fn edit_event(self: &Rc<Self>, entry: &Entry) {
        if let Some(destination) = self.edit_destination(entry) {
            event_editor::present(self, self.zones().primary, entry.event.timing.clone(),
                vec![destination], None, Some(&entry.event));
        }
    }

    pub fn save_event(
        self: &Rc<Self>,
        request: backend::SaveRequest,
        done: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let mut state = self.state.borrow_mut();
        let destination = state.feed.accounts.iter().find(|account| account.id == request.account)
            .and_then(|account| account.calendars.iter().find(|calendar| calendar.id == request.calendar));
        let editing = request.edit.is_some();
        let available = destination.is_some_and(|calendar| calendar.enabled && calendar.writable == Some(true)
            && (!editing || calendar.owned == Some(true)));
        if !available || state.writing {
            done(Err("This calendar is no longer available for saving.".into()));
            return;
        }
        if request.calendar.starts_with("google:") && wall_seconds() < state.cache.retry_at {
            done(Err("Google Calendar is temporarily busy. Try again in a moment.".into()));
            return;
        }
        if self.demo {
            let original = destination.and_then(|cal| cal.events.iter().find(|e| e.id.as_ref() == Some(&request.id)));
            let event = Event {
                id: Some(request.id),
                edit: Some(request.edit.unwrap_or_else(|| calendar::EditVersion { etag: "demo".into(), occurrence: false })),
                title: request.title, description: request.description, location: request.location,
                timing: request.timing,
                declined: original.is_some_and(|e| e.declined),
                meeting: original.and_then(|e| e.meeting.clone()),
                attendees: original.map(|e| e.attendees.clone()).unwrap_or_default(),
                attendees_omitted: original.is_some_and(|e| e.attendees_omitted),
                invitation: original.and_then(|e| e.invitation.clone()),
            };
            if !editing { state.preferences.last_event_calendar = Some(request.calendar.clone()); }
            state.demo_events.retain(|(cal, old)| cal != &request.calendar || old.id != event.id);
            state.demo_events.push((request.calendar, event));
            drop(state);
            self.refresh(false);
            done(Ok(()));
            return;
        }

        drop(state);
        let account = request.account.clone();
        let calendar = request.calendar.clone();
        let weak = Rc::downgrade(self);
        self.write_event(&request, move |state, reply| {
            let event = reply.event.ok_or("The calendar didn’t confirm the save.")?;
            state.cache.save_event(&account, &calendar, &event);
            if let Some(calendar) = state.feed.accounts.iter_mut().find(|item| item.id == account)
                .and_then(|item| item.calendars.iter_mut().find(|item| item.id == calendar))
            {
                calendar.upsert_event(&event);
            }
            if !editing { state.preferences.last_event_calendar = Some(calendar); }
            Ok(())
        }, move |result| {
            if result.is_ok() && let Some(ui) = weak.upgrade() { ui.save(); }
            done(result);
        });
    }

    pub fn respond(self: &Rc<Self>, entry: &Entry, response: &'static str, done: impl FnOnce(Result<(), String>) + 'static) {
        let (Some(id), Some(invitation)) = (&entry.event.id, &entry.event.invitation) else {
            done(Err("Refresh the calendar and reopen this invitation.".into()));
            return;
        };
        let mut state = self.state.borrow_mut();
        let available = state.feed.accounts.iter().find(|a| a.id == entry.account_id)
            .and_then(|a| a.calendars.iter().find(|c| c.id == entry.calendar_id))
            .is_some_and(|c| c.enabled && c.writable == Some(true));
        if !available || state.writing {
            done(Err("This calendar is currently unavailable for replies.".into()));
            return;
        }
        if entry.calendar_id.starts_with("google:") && wall_seconds() < state.cache.retry_at {
            done(Err("Google Calendar is temporarily busy. Try again in a moment.".into()));
            return;
        }
        if self.demo {
            let mut updated = entry.event.clone();
            updated.record_response(response);
            state.demo_events.retain(|(cal, event)| cal != &entry.calendar_id || event.id != updated.id);
            state.demo_events.push((entry.calendar_id.clone(), updated));
            drop(state);
            self.refresh(false);
            done(Ok(()));
            return;
        }
        drop(state);
        let request = backend::ReplyRequest {
            operation: "respond", account: &entry.account_id, calendar: &entry.calendar_id,
            id, invitation, response,
        };
        let entry = entry.clone();
        self.write_event(&request, move |state, reply| {
            if reply.response.as_deref() != Some(response) {
                return Err("The calendar didn’t confirm your response. Refresh to check it.".into());
            }
            state.cache.record_response(&entry, response);
            state.feed.record_response(&entry, response);
            Ok(())
        }, done);
    }

    fn write_event(
        self: &Rc<Self>, request: &impl serde::Serialize,
        apply: impl FnOnce(&mut State, backend::WriteResult) -> Result<(), String> + 'static,
        done: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let mut state = self.state.borrow_mut();
        // A sync started before this write could otherwise restore stale events.
        if let Some(process) = self.process.borrow_mut().take() {
            process.force_exit();
            state.generation += 1;
            state.busy = false;
        }
        state.writing = true;
        drop(state);
        self.render_status();

        let weak = Rc::downgrade(self);
        let done = Rc::new(RefCell::new(Some(done)));
        let finished = done.clone();
        let started = backend::start::<backend::WriteResult>(request, move |reply| {
            let Some(ui) = weak.upgrade() else { return };
            let mut state = ui.state.borrow_mut();
            state.writing = false;
            let result = reply.and_then(|reply| {
                if reply.retry_after > 0 {
                    state.cache.defer_retry(wall_seconds(), reply.retry_after);
                    let _ = state.cache.save();
                }
                if let Some(error) = reply.error { return Err(error); }
                apply(&mut state, reply)?;
                if state.cache.save().is_err() {
                    state.error = "Changes saved. Couldn’t update the local calendar cache.".into();
                }
                Ok(())
            });
            drop(state);
            if result.is_ok() {
                ui.render();
            } else {
                ui.render_status();
            }
            if let Some(done) = finished.borrow_mut().take() {
                done(result);
            }
        });
        match started {
            Ok(process) => {
                let pending = Rc::downgrade(&done);
                glib::timeout_add_local_once(Duration::from_secs(90), move || {
                    if pending.upgrade().is_some_and(|done| done.borrow().is_some()) {
                        process.force_exit();
                    }
                });
            }
            Err(error) => {
                self.state.borrow_mut().writing = false;
                self.render_status();
                if let Some(done) = done.borrow_mut().take() {
                    done(Err(error));
                }
            }
        }
    }

    fn now_line_position(&self) -> Option<f64> {
        let state = self.state.borrow();
        let view = state.preferences.view;
        if view == View::Month {
            return None;
        }
        let zone = Zones::new(state.preferences.primary.as_deref(), None).primary;
        let now = self.demo_time().unwrap_or_else(wall_seconds);
        let today = calendar::civil_date(&calendar::in_zone(now, &zone)?);
        let first = view.first(state.selected);
        let end = first + Days::new(view.count() as u64);
        if !(first..end).contains(&today) {
            return None;
        }
        grid::now_line_position(Day::new(today, &zone), now)
    }

    fn center_now(self: &Rc<Self>) {
        if self.now_line_position().is_none() {
            return;
        }
        self.pending_scroll.set(Some(TimelineScroll::Now));
        self.schedule_scroll();
    }

    fn schedule_scroll(self: &Rc<Self>) {
        if self.pending_scroll.get().is_none() {
            return;
        }
        if let Some(timer) = self.scroll_timer.borrow_mut().take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        // The compositor can size a newly mapped window again after its first allocation.
        let timer = glib::timeout_add_local_once(Duration::from_millis(70), move || {
            if let Some(ui) = weak.upgrade() {
                ui.scroll_timer.borrow_mut().take();
                if let Some(scroll) = ui.grid_scroll.borrow().as_ref() {
                    ui.apply_pending_scroll(&scroll.vadjustment());
                }
            }
        });
        self.scroll_timer.replace(Some(timer));
    }

    fn apply_pending_scroll(&self, adjustment: &gtk::Adjustment) {
        let page = adjustment.page_size();
        if page <= 0.0 {
            return;
        }
        let Some(target) = self.pending_scroll.take() else {
            return;
        };
        let fallback = self.scroll_offset.get().unwrap_or(7.0 * grid::HOUR_HEIGHT);
        let offset = match target {
            TimelineScroll::Now => self.now_line_position().map(|line| line - page / 2.0)
                .unwrap_or(fallback),
            TimelineScroll::Offset(offset) => offset,
        };
        let lower = adjustment.lower();
        adjustment.set_value(offset.clamp(lower, (adjustment.upper() - page).max(lower)));
    }

    fn navigate(self: &Rc<Self>, forward: bool) {
        let date = {
            let state = self.state.borrow();
            state.preferences.view.step(state.selected, forward)
        };
        self.select_date(date);
    }

    pub fn open_day(self: &Rc<Self>, date: NaiveDate) {
        self.update_selection(date, Some(View::ThreeDays));
    }

    fn select_date(self: &Rc<Self>, date: NaiveDate) {
        self.update_selection(date, None);
    }

    fn update_selection(self: &Rc<Self>, date: NaiveDate, view: Option<View>) {
        {
            let mut state = self.state.borrow_mut();
            state.selected = date;
            if let Some(view) = view {
                state.preferences.view = view;
            }
        }
        if view.is_some() {
            self.save();
        }
        self.render();
        self.refresh(false);
    }

    fn change_view(self: &Rc<Self>, view: View) {
        let selected = {
            let state = self.state.borrow();
            if state.preferences.view == view {
                return;
            }
            state.selected
        };
        self.update_selection(selected, Some(view));
    }

    fn save(&self) {
        if !self.demo && backend::save_preferences(&self.state.borrow().preferences).is_err() {
            self.state.borrow_mut().error = "Couldn’t save Dayhound preferences.".into();
        }
    }

    fn install_shortcuts(self: &Rc<Self>, app: &adw::Application) {
        let window = &self.window;
        for (name, keys, action) in [
            ("month", &["<Alt>1"][..], View::Month),
            ("week", &["<Alt>2"][..], View::Week),
            ("three-days", &["<Alt>3"][..], View::ThreeDays),
        ] {
            let item = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            item.connect_activate(move |_, _| {
                if let Some(ui) = weak.upgrade() {
                    ui.change_view(action);
                }
            });
            window.add_action(&item);
            app.set_accels_for_action(&format!("win.{name}"), keys);
        }
        let refresh = gio::SimpleAction::new("refresh", None);
        let weak = Rc::downgrade(self);
        refresh.connect_activate(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                ui.refresh(true);
            }
        });
        window.add_action(&refresh);
        app.set_accels_for_action("win.refresh", &["<Ctrl>r"]);
        let create = gio::SimpleAction::new("create", None);
        let weak = Rc::downgrade(self);
        create.connect_activate(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                ui.new_event();
            }
        });
        window.add_action(&create);
        app.set_accels_for_action("win.create", &["<Ctrl>n"]);
        let quit = gio::SimpleAction::new("close", None);
        let weak = window.downgrade();
        quit.connect_activate(move |_, _| {
            if let Some(window) = weak.upgrade() {
                window.close();
            }
        });
        window.add_action(&quit);
        app.set_accels_for_action("win.close", &["<Ctrl>q"]);
    }

    fn zone_popover(self: &Rc<Self>) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let stack = gtk::Box::new(gtk::Orientation::Vertical, 7);
        stack.add_css_class("zone-popover");
        stack.append(&label("Display time zones", "section-title"));
        let primary = gtk::Entry::builder().placeholder_text("System time zone").width_chars(26).build();
        let secondary = gtk::Entry::builder().placeholder_text("Off").width_chars(26).build();
        stack.append(&label("Primary", "muted"));
        stack.append(&primary);
        stack.append(&label("Secondary", "muted"));
        stack.append(&secondary);
        let hint = label("Use an IANA name such as Australia/Sydney.\nLeave Secondary blank to hide its ruler.", "muted");
        stack.append(&hint);
        let error = label("", "error");
        stack.append(&error);
        let apply = gtk::Button::builder().label("Apply").css_classes(["suggested-action"]).build();
        stack.append(&apply);
        popover.set_child(Some(&stack));

        let weak = Rc::downgrade(self);
        let entries = (primary.clone(), secondary.clone(), error.clone());
        popover.connect_show(move |_| {
            if let Some(ui) = weak.upgrade() {
                let state = ui.state.borrow();
                entries.0.set_text(state.preferences.primary.as_deref().unwrap_or_default());
                entries.1.set_text(state.preferences.secondary.as_deref().unwrap_or(calendar::PACIFIC));
                entries.2.set_text("");
            }
        });

        let popover_weak = popover.downgrade();
        connect(&apply, self, move |ui| {
            let primary_id = primary.text().trim().to_owned();
            let secondary_id = secondary.text().trim().to_owned();
            for id in [&primary_id, &secondary_id] {
                if !id.is_empty() && glib::TimeZone::from_identifier(Some(id)).is_none() {
                    error.set_text(&format!("Unknown time zone “{id}”"));
                    return;
                }
            }
            let previous_zone = ui.zones();
            let primary_changed;
            {
                let mut state = ui.state.borrow_mut();
                let previous_primary = state.preferences.primary.clone();
                state.preferences.primary = (!primary_id.is_empty()).then_some(primary_id);
                state.preferences.secondary = Some(secondary_id);
                primary_changed = previous_primary != state.preferences.primary;
                if primary_changed && !ui.demo && state.selected == previous_zone.today() {
                    state.selected = Zones::new(state.preferences.primary.as_deref(), None).today();
                }
            }
            ui.save();
            if let Some(popover) = popover_weak.upgrade() {
                popover.popdown();
            }
            ui.render();
            if primary_changed {
                ui.refresh(true);
            }
        });
        popover
    }

    fn render(self: &Rc<Self>) {
        let zones = self.zones();
        let (selected, view, days, entries) = {
            let state = self.state.borrow();
            let view = state.preferences.view;
            let selected = state.selected;
            let days = view.days(selected).into_iter().map(|date| Day::new(date, &zones.primary)).collect::<Vec<_>>();
            let mut entries = Vec::new();
            for account in &state.feed.accounts {
                for calendar in &account.calendars {
                    if !calendar.enabled {
                        continue;
                    }
                    entries.extend(calendar.events.iter().map(|event| Entry {
                        account_id: account.id.clone(), calendar_id: calendar.id.clone(),
                        event: event.clone(), color: calendar.color.clone(), calendar: calendar.label.clone(),
                    }));
                }
            }
            (selected, view, days, entries)
        };

        for (index, mode) in [View::Month, View::Week, View::ThreeDays].into_iter().enumerate() {
            if view == mode && !self.view_buttons[index].is_active() {
                self.view_buttons[index].set_active(true);
            }
        }
        self.date_label.set_text(&range_title(view, selected, &days));
        self.render_mini(selected);
        self.render_calendars(None);

        if let Some(scroll) = self.grid_scroll.borrow_mut().take()
            && self.pending_scroll.get().is_none()
            && scroll.vadjustment().page_size() > 0.0
        {
            self.scroll_offset.set(Some(scroll.vadjustment().value()));
        }
        clear(&self.body);
        if view == View::Month {
            self.body.append(&grid::month(self, selected, &days, &entries, &zones));
            self.timeline_clock.replace_drawings(Vec::new());
            self.pending_scroll.set(None);
        } else {
            let (surface, scroll, drawings) = grid::schedule(self, selected, &days, &entries, &zones);
            if self.pending_scroll.get().is_none() {
                let target = self.scroll_offset.get().map_or(TimelineScroll::Now, TimelineScroll::Offset);
                self.pending_scroll.set(Some(target));
            }
            let weak = Rc::downgrade(self);
            scroll.vadjustment().connect_changed(move |adjustment| {
                if let Some(ui) = weak.upgrade()
                    && ui.grid_scroll.borrow().as_ref().is_some_and(|scroll| scroll.vadjustment() == *adjustment)
                {
                    ui.schedule_scroll();
                }
            });
            *self.grid_scroll.borrow_mut() = Some(scroll);
            self.body.append(&surface);
            self.timeline_clock.replace_drawings(drawings);
            self.schedule_scroll();
        }
    }

    fn render_mini(self: &Rc<Self>, selected: NaiveDate) {
        clear(&self.mini);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let title = label(&format_date(selected, "%B %Y"), "section-title");
        title.set_hexpand(true);
        heading.append(&title);
        for (forward, icon, tooltip) in [
            (false, "go-previous-symbolic", "Previous month"),
            (true, "go-next-symbolic", "Next month"),
        ] {
            let button = icon_button(icon, tooltip);
            button.add_css_class("mini-chevron");
            connect(&button, self, move |ui| ui.select_date(View::Month.step(selected, forward)));
            heading.append(&button);
        }
        self.mini.append(&heading);
        let grid = gtk::Grid::builder().column_homogeneous(true).row_spacing(2).build();
        let days = View::Month.days(selected);
        let today = self.today();
        for (index, date) in days.into_iter().enumerate() {
            let column = (index % 7) as i32;
            let row = (index / 7) as i32 + 1;
            if row == 1 {
                let name = format_date(date, "%a");
                let initial = name.chars().next().map(String::from).unwrap_or_default();
                let day = gtk::Label::new(Some(&initial));
                day.add_css_class("mini-weekday");
                grid.attach(&day, column, 0, 1, 1);
            }
            let button = gtk::Button::builder().label(date.day().to_string()).css_classes(["mini-day", "flat"]).build();
            button.set_tooltip_text(Some(&format_date(date, "%A, %e %B %Y")));
            if date.month() != selected.month() {
                button.add_css_class("outside");
            }
            if date == selected {
                button.add_css_class("selected");
            } else if date == today {
                button.add_css_class("mini-today");
            }
            connect(&button, self, move |ui| ui.select_date(date));
            grid.attach(&button, column, row, 1, 1);
        }
        self.mini.append(&grid);
    }

    pub(crate) fn move_account(
        self: &Rc<Self>, source: &str, target: &str, after: bool,
    ) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(order) = state.preferences.order_after_move(&state.feed.accounts, source, target, after)
        else { return false };
        let previous = std::mem::replace(&mut state.preferences.account_order, order);
        if !self.demo && backend::save_preferences(&state.preferences).is_err() {
            state.preferences.account_order = previous;
            state.error = "Couldn’t save the calendar account order.".into();
            drop(state);
            self.render_status();
            return false;
        }
        drop(state);
        let moved = source.to_owned();
        let ui = Rc::clone(self);
        // Let GTK finish the drop or keyboard event before replacing its widgets.
        glib::idle_add_local_once(move || ui.render_calendars(Some(&moved)));
        true
    }

    fn render_calendars(self: &Rc<Self>, focus_account: Option<&str>) {
        clear(&self.calendars);
        let state = self.state.borrow();
        self.calendars.append(&label("Calendars", "section-title"));
        let mut colors = include_str!("style.css").to_owned();
        if state.feed.accounts.is_empty() {
            let message = if state.busy {
                "Looking for calendar-enabled accounts…"
            } else {
                "Enable Calendar for an account in GNOME Online Accounts, then refresh."
            };
            let hint = label(message, "sidebar-hint");
            hint.set_wrap(true);
            hint.set_max_width_chars(24);
            self.calendars.append(&hint);
        }
        let accounts = state.preferences.ordered_accounts(&state.feed.accounts);
        for (index, &account) in accounts.iter().enumerate() {
            let group = gtk::Box::new(gtk::Orientation::Vertical, self.calendars.spacing());
            self.calendars.append(&group);
            let previous = index.checked_sub(1).map(|i| accounts[i]);
            let next = accounts.get(index + 1).copied();
            let heading = account_order::heading(self, &group, account, previous, next);
            group.append(&heading);
            if focus_account == Some(&account.id) {
                heading.grab_focus();
            }
            if !account.error.is_empty() {
                let error = label(&account.error, "sidebar-hint");
                error.set_wrap(true);
                error.set_max_width_chars(24);
                group.append(&error);
            }
            let shown = account.calendars.iter().filter(|calendar| calendar.enabled);
            let hidden = account.calendars.iter().filter(|calendar| !calendar.enabled);
            for calendar in shown.chain(hidden) {
                colors.push_str(&grid::color_rules(&calendar.color));
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.add_css_class("calendar-filter");
                let check = gtk::CheckButton::new();
                check.set_active(calendar.enabled);
                check.update_property(&[gtk::accessible::Property::Label(&calendar.label)]);
                let dot = label("●", "calendar-dot");
                dot.add_css_class(&grid::color_class(&calendar.color));
                let name = label(&calendar.label, "");
                name.set_ellipsize(pango::EllipsizeMode::End);
                name.set_hexpand(true);
                row.append(&check);
                row.append(&dot);
                row.append(&name);
                let tooltip = if calendar.error.is_empty() {
                    calendar.label.clone()
                } else {
                    row.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
                    format!("{}\n{}", calendar.label, calendar.error)
                };
                row.set_tooltip_text(Some(&tooltip));
                let click = gtk::GestureClick::new();
                let weak_check = check.downgrade();
                click.connect_released(move |_, _, _, _| {
                    if let Some(check) = weak_check.upgrade() {
                        check.set_active(!check.is_active());
                    }
                });
                name.add_controller(click);
                let weak = Rc::downgrade(self);
                let id = calendar.id.clone();
                check.connect_toggled(move |check| {
                    if let Some(ui) = weak.upgrade() {
                        ui.toggle_calendar(&id, check.is_active());
                    }
                });
                group.append(&row);
            }
        }
        self.style.load_from_string(&colors);
        drop(state);
        self.render_status();
    }

    fn toggle_calendar(self: &Rc<Self>, id: &str, enabled: bool) {
        {
            let mut state = self.state.borrow_mut();
            state.preferences.visibility.insert(id.into(), enabled);
            let calendar = state.feed.accounts.iter_mut()
                .flat_map(|account| account.calendars.iter_mut())
                .find(|calendar| calendar.id == id).unwrap();
            calendar.enabled = enabled;
        }
        self.save();
        // Rebuild after GTK delivers the toggle, keeping its signal target alive.
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(ui) = weak.upgrade() {
                ui.render();
                ui.refresh(false);
            }
        });
    }

    fn render_status(&self) {
        let state = self.state.borrow();
        self.spinner.set_visible(state.busy || state.writing);
        self.spinner.set_spinning(state.busy || state.writing);
        let message = if state.writing {
            "Saving changes…".into()
        } else if self.demo {
            "Demo calendars".into()
        } else if state.busy {
            if state.feed.accounts.is_empty() {
                "Syncing calendars…".into()
            } else {
                "Updating saved calendars…".into()
            }
        } else if state.cache.retry_at > wall_seconds() {
            "Waiting to retry Google Calendar…".into()
        } else if !state.error.is_empty() {
            state.error.clone()
        } else if state.feed.accounts.is_empty() {
            "No connected calendars".into()
        } else {
            let count = state.feed.accounts.iter().flat_map(|account| &account.calendars).filter(|calendar| calendar.enabled).count();
            format!("{count} calendar{} shown", if count == 1 { "" } else { "s" })
        };
        self.status.set_text(&message);
    }

    fn refresh(self: &Rc<Self>, force: bool) {
        let zones = self.zones();
        let zone = zones.primary.identifier().to_string();
        let now = wall_seconds();
        let mut state = self.state.borrow_mut();
        let selected = state.selected;
        let view = state.preferences.view;
        let first = view.first(selected);
        let last = first + Days::new(view.count() as u64);
        if self.demo {
            let mut feed = demo::feed(first, last, &state.preferences.visibility);
            for (id, event) in &state.demo_events {
                if let Some(calendar) = feed.accounts.iter_mut().flat_map(|account| &mut account.calendars)
                    .find(|calendar| &calendar.id == id)
                {
                    calendar.upsert_event(event);
                }
            }
            state.feed = feed;
            drop(state);
            self.render();
            return;
        }

        let visible = Range {
            start: calendar::midnight(first, &zones.primary),
            end: calendar::midnight(last, &zones.primary),
            zone: zone.clone(),
        };
        let snapshot = state.cache.covering(&visible);
        let needs_sync = snapshot.is_none_or(|cached| {
            cached.needs_refresh(now, &state.preferences.visibility, force)
        });
        let fetched_range = snapshot.map(|cached| cached.range.clone());
        let content = state.cache.display_for(&visible);
        let display = content.map(|cached| (cached.range.clone(), cached.checked_at));
        let visibility = state.preferences.visibility.clone();
        let redraw = state.displayed != display || state.feed.accounts.is_empty();
        if redraw {
            let displayed_feed = content.map(|cached| cached.feed.clone())
                .unwrap_or_else(|| state.cache.catalog());
            let error = if let Some(cached) = snapshot.filter(|cached| !cached.feed.error.is_empty()) {
                cached.feed.error.clone()
            } else if snapshot.is_some_and(|cached| cached.has_errors()) {
                "Some calendars couldn’t refresh.".into()
            } else {
                String::new()
            };
            state.feed = displayed_feed;
            state.error = error;
            state.displayed = display;
            for calendar in state.feed.accounts.iter_mut().flat_map(|account| &mut account.calendars) {
                if let Some(enabled) = visibility.get(&calendar.id) {
                    calendar.enabled = *enabled;
                }
            }
        }

        let sync = needs_sync && !state.busy && !state.writing && now >= state.cache.retry_at;
        let range = fetched_range.unwrap_or_else(|| {
            // One six-week range covers month, week, and three-day navigation.
            let first = View::Month.first(selected);
            let end = first + Days::new(View::Month.count() as u64);
            Range {
                start: calendar::midnight(first, &zones.primary),
                end: calendar::midnight(end, &zones.primary),
                zone,
            }
        });
        drop(state);

        if redraw {
            self.render();
        }
        if sync {
            self.begin_sync(range, &visibility);
        } else {
            self.render_status();
        }
    }

    fn begin_sync(self: &Rc<Self>, range: Range, visibility: &BTreeMap<String, bool>) {
        let generation = {
            let mut state = self.state.borrow_mut();
            state.generation += 1;
            state.busy = true;
            state.generation
        };
        self.render_status();

        let weak = Rc::downgrade(self);
        let completed_range = range.clone();
        let request = backend::Request {
            start: range.start,
            end: range.end,
            zone: &range.zone,
            visibility,
        };
        match backend::start(&request, move |result| {
            if let Some(ui) = weak.upgrade() && ui.state.borrow().generation == generation {
                ui.process.borrow_mut().take();
                ui.finish(completed_range, result);
            }
        }) {
            Ok(process) => *self.process.borrow_mut() = Some(process),
            Err(error) => {
                self.finish(range, Err(error));
                return;
            }
        }

        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(90), move || {
            if let Some(ui) = weak.upgrade()
                && ui.state.borrow().generation == generation
                && let Some(process) = ui.process.borrow_mut().take()
            {
                process.force_exit();
                ui.state.borrow_mut().generation += 1;
                ui.finish(range, Err("Calendar sync timed out. Refresh to retry.".into()));
            }
        });
    }

    fn finish(self: &Rc<Self>, range: Range, result: Result<Feed, String>) {
        let mut state = self.state.borrow_mut();
        state.busy = false;
        let feed = result.unwrap_or_else(|error| Feed { error, ..Feed::default() });
        state.cache.store(range, wall_seconds(), feed);
        let failed_to_save = state.cache.save().is_err();
        state.displayed = None;
        state.feed = Feed::default();
        drop(state);

        // A different range or calendar may have been selected during this sync.
        // Re-evaluate the latest selection without interrupting a running request.
        self.refresh(false);
        if failed_to_save {
            self.state.borrow_mut().error = "Couldn’t save the calendar cache.".into();
            self.render_status();
        }
    }
}

fn wall_seconds() -> i64 {
    glib::real_time().div_euclid(1_000_000)
}

fn range_title(view: View, selected: NaiveDate, days: &[Day]) -> String {
    if view == View::Month {
        return format_date(selected, "%B %Y");
    }
    let start = days[0].date;
    let end = days.last().unwrap().date;
    match (start.year() == end.year(), start.month() == end.month()) {
        (true, true) => format!("{} {}–{}, {}", format_date(start, "%B"), start.day(), end.day(), start.year()),
        (true, false) => format!("{} – {}", format_date(start, "%b %-d"), format_date(end, "%b %-d, %Y")),
        (false, _) => format!("{} – {}", format_date(start, "%b %-d, %Y"), format_date(end, "%b %-d, %Y")),
    }
}
