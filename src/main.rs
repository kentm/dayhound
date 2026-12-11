mod account_order;
mod backend;
mod cache;
mod calendar;
mod demo;
mod event_details;
mod event_editor;
mod grid;
mod theme;
mod timeline_clock;
mod ui;

use adw::prelude::*;
use std::{cell::RefCell, rc::Rc};

const APP_ID: &str = "io.github.dayhound.Calendar";

fn main() -> glib::ExitCode {
    let args: Vec<_> = std::env::args().collect();
    let demo = args.iter().any(|arg| arg == "--demo");
    let app = adw::Application::builder()
        .application_id(if demo {
            "io.github.dayhound.Calendar.Demo"
        } else {
            APP_ID
        })
        .build();
    app.add_main_option(
        "demo",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Load sample calendars",
        None,
    );

    // Application ownership keeps the UI alive while its callbacks use weak references.
    let ui = Rc::new(RefCell::new(None));
    let on_shutdown = ui.clone();
    app.connect_startup(theme::install);
    app.connect_shutdown(move |_| {
        on_shutdown.borrow_mut().take();
    });
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            *ui.borrow_mut() = Some(ui::build(app, demo));
        }
    });
    app.run_with_args(&args)
}
