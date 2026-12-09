use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

const LOGIN_SERVICE: &str = "org.freedesktop.login1";
const SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";
const MICROS_PER_MINUTE: i64 = 60_000_000;

pub struct TimelineClock {
    window: glib::WeakRef<adw::ApplicationWindow>,
    demo: bool,
    drawings: RefCell<Vec<gtk::DrawingArea>>,
    timer: RefCell<Option<glib::SourceId>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
}

impl TimelineClock {
    pub fn new(window: &adw::ApplicationWindow, demo: bool) -> Rc<Self> {
        let clock = Rc::new(Self {
            window: window.downgrade(),
            demo,
            drawings: RefCell::default(),
            timer: RefCell::default(),
            subscriptions: RefCell::default(),
        });

        if !demo {
            let weak = Rc::downgrade(&clock);
            window.connect_map(move |_| {
                if let Some(clock) = weak.upgrade() {
                    clock.refresh();
                }
            });
            let weak = Rc::downgrade(&clock);
            window.connect_unmap(move |_| {
                if let Some(clock) = weak.upgrade() {
                    clock.stop_timer();
                }
            });
            let weak = Rc::downgrade(&clock);
            window.connect_is_active_notify(move |window| {
                if window.is_active() && let Some(clock) = weak.upgrade() {
                    clock.refresh();
                }
            });
            clock.watch_login_session();
        }

        clock
    }

    pub fn replace_drawings(self: &Rc<Self>, drawings: Vec<gtk::DrawingArea>) {
        if !self.demo {
            self.drawings.replace(drawings);
            self.refresh();
        }
    }

    fn stop_timer(&self) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
    }

    fn refresh(self: &Rc<Self>) {
        self.stop_timer();
        if self.drawings.borrow().is_empty()
            || !self.window.upgrade().is_some_and(|window| window.is_mapped())
        {
            return;
        }

        for drawing in self.drawings.borrow().iter() {
            drawing.queue_draw();
        }

        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(until_next_minute(glib::real_time()), move || {
            if let Some(clock) = weak.upgrade() {
                clock.timer.borrow_mut().take();
                clock.refresh();
            }
        });
        self.timer.replace(Some(timer));
    }

    fn watch_login_session(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        gio::bus_get(gio::BusType::System, gio::Cancellable::NONE, move |result| {
            let (Ok(bus), Some(clock)) = (result, weak.upgrade()) else {
                return;
            };
            for (interface, name, arg0) in [
                ("org.freedesktop.login1.Manager", "PrepareForSleep", None),
                (SESSION_INTERFACE, "Unlock", None),
                ("org.freedesktop.DBus.Properties", "PropertiesChanged", Some(SESSION_INTERFACE)),
            ] {
                let weak = Rc::downgrade(&clock);
                let subscription = bus.subscribe_to_signal(
                    Some(LOGIN_SERVICE),
                    Some(interface),
                    Some(name),
                    None,
                    arg0,
                    gio::DBusSignalFlags::NONE,
                    move |signal| {
                        if should_refresh(signal.signal_name, signal.parameters)
                            && let Some(clock) = weak.upgrade()
                        {
                            clock.refresh();
                        }
                    },
                );
                clock.subscriptions.borrow_mut().push(subscription);
            }
        });
    }
}

impl Drop for TimelineClock {
    fn drop(&mut self) {
        self.stop_timer();
    }
}

fn until_next_minute(now_micros: i64) -> Duration {
    let remaining = MICROS_PER_MINUTE - now_micros.rem_euclid(MICROS_PER_MINUTE);
    // GLib takes milliseconds. Round up so the timer cannot fire before the minute boundary.
    Duration::from_millis((remaining as u64).div_ceil(1_000))
}

fn should_refresh(signal: &str, parameters: &glib::Variant) -> bool {
    match signal {
        "PrepareForSleep" => parameters.get::<(bool,)>() == Some((false,)),
        "Unlock" => true,
        "PropertiesChanged" => parameters
            .get::<(String, HashMap<String, glib::Variant>, Vec<String>)>()
            .is_some_and(|(interface, changed, _)| {
                interface == SESSION_INTERFACE
                    && changed.get("LockedHint").and_then(glib::Variant::get::<bool>) == Some(false)
            }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_aligns_to_the_next_wall_clock_minute_and_rounds_up() {
        assert_eq!(until_next_minute(120_000_000), Duration::from_secs(60));
        assert_eq!(until_next_minute(179_999_999), Duration::from_millis(1));
        // After a long pause, the next tick follows the new wall time.
        assert_eq!(until_next_minute(1_961_200_000), Duration::from_millis(18_800));
    }

    #[test]
    fn desktop_signals_redraw_on_resume_or_unlock() {
        assert!(should_refresh("PrepareForSleep", &(false,).to_variant()));
        assert!(!should_refresh("PrepareForSleep", &(true,).to_variant()));
        assert!(should_refresh("Unlock", &().to_variant()));

        for locked in [true, false] {
            let value = HashMap::from([("LockedHint", locked.to_variant())]);
            let properties = (SESSION_INTERFACE, value, Vec::<String>::new()).to_variant();
            assert_eq!(should_refresh("PropertiesChanged", &properties), !locked);
        }
    }
}
