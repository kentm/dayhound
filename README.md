# Dayhound

Dayhound is a Linux desktop calendar for GNOME Online Accounts (GOA). View
calendars from multiple accounts side by side, compare time zones, and create
events from the calendar grid. The desktop UI uses Rust, GTK4, and libadwaita,
with a Python GObject helper for account and calendar access.

## Build and run

Dayhound requires a Linux desktop session, a Rust toolchain, GTK 4.18 or later,
libadwaita 1.7 or later, and Python 3 with GObject introspection for GOA and
Evolution Data Server. On Arch Linux, install the dependencies and run these
commands from the repository root in your desktop session.

```sh
sudo pacman -S --needed base-devel rust gtk4 libadwaita python-gobject gnome-online-accounts evolution-data-server
cargo run --locked
```

Use `cargo run --locked -- --demo` to try Dayhound with sample calendars and
no account setup. Open **Pacific handoff** to see the same meeting on Thursday,
December 10 at 8:05 a.m. in Sydney and on Wednesday in Los Angeles.

Run `./scripts/install.sh` to build and install the release binary and desktop
launcher. It installs under `~/.local` by default and accepts another prefix as
its first argument. Set `DAYHOUND_BINARY=target/debug/dayhound` when running the
script to install an existing debug build.

On Omarchy, the installer adds the app icon to the Papercraft and Arcade sets.
Both follow the active theme palette. The Original set uses the app’s own colors.
Dayhound updates its window, calendar background, and highlights when the Omarchy
theme changes. Each calendar keeps its own event color.

## Use Dayhound

- Enable Calendar for your accounts in GNOME Online Accounts, then launch
  Dayhound or click Refresh. The sidebar groups multiple calendars by account
  and lists checked calendars first within each account. Checking or unchecking
  a calendar updates its position immediately. Drag an account heading above or below
  another group to change the sidebar order. With the keyboard, focus an account
  heading and press **Alt+Up** or **Alt+Down**. Dayhound remembers the order.
- Dayhound saves recent calendar ranges in a private XDG cache file and opens
  with saved events when available. A successful sync keeps a range fresh for
  ten minutes. Switching among Month, Week, and 3 days reuses any range that
  covers the view. Google requests are paced and temporary failures back off
  before retrying. Saved events stay visible during a temporary outage.
- Dayhound uses Google's Calendar API with a GOA access token for Google
  calendars. For other providers, it uses calendar sources exposed by
  Evolution Data Server and linked to enabled GOA accounts. Availability
  depends on which calendars the provider exposes. GOA stores the account
  credentials. The Dayhound cache contains calendar data and meeting details.
- Switch between Month, Week, and 3 days in the calendar toolbar. The arrows
  in 3 days view move the range by one day. Open **Settings** to choose IANA
  display zones such as `Australia/Sydney` or `America/Los_Angeles`. The primary
  zone defaults to the system zone and the secondary ruler defaults to Los
  Angeles. Dayhound remembers those settings and calendar visibility in its XDG
  configuration directory.
- In Week or 3 days, drag from the start to the end of an event. The selection
  snaps to 15 minutes and opens the editor with the times filled in. Choose
  an enabled calendar with write access, then add a title, location, and
  description. The editor remembers the last calendar you saved to while it
  remains available. **New event** and **Ctrl+N** open the same editor from any view.
- Timed events use absolute timestamps. Day boundaries, clock labels, and
  daylight-saving transitions follow the selected zones. The secondary ruler
  shows a relative day marker such as `−1d` when its date differs from the column's
  date. All-day events keep the original calendar dates and use an exclusive end date.
- Open an event on a Google calendar you own and choose **Edit** to change its
  title, location, description, or dates and times. For all-day events, **Last day**
  includes that date. Edits to a recurring event apply to the occurrence you opened.
  Google Calendar notifies guests when you save changes to a meeting. For incoming
  invitations, editing requires permission from the organizer. Evolution Data
  Server calendars do not expose a verified calendar owner in Dayhound.
- The current-time line redraws at the start of each minute while the
  timeline is visible and catches up when the session unlocks or resumes.
  Opening or refocusing Dayhound centers the line when today is in view.
- Open an event and select its **Join** button to open a Microsoft Teams, Zoom,
  or Google Meet invitation in your browser. Dayhound looks for a meeting link
  in the conference details, location, and description.
- The event dialog also shows the attendees supplied by the calendar provider,
  including the organizer, optional guests, and RSVP status when available.
- Open a meeting invitation and choose **Accept**, **Decline**, or **Maybe**
  under **Your response**. You can change your answer while the invitation is
  on your calendar. For a recurring meeting, the answer applies to the occurrence
  you opened. Replies are available on your primary Google calendar and on
  writable Evolution calendars that identify your attendee address and handle
  scheduling. In demo mode, try the controls on **Pacific handoff**.

| Shortcut | Action |
| --- | --- |
| Alt+1 | Month |
| Alt+2 | Week |
| Alt+3 | 3 days |
| Ctrl+R | Refresh the visible range |
| Ctrl+N | New event |
| Ctrl+Q | Close |

## Develop and test

`src/calendar.rs` handles date ranges, conversion, and overlap layout.
`src/ui.rs` and `src/grid.rs` build the GTK interface.
`scripts/calendar_backend.py` handles GOA and calendar provider requests. Cargo
embeds the helper in the binary. Launcher assets live in `data/`. The Rust and
Python tests use fixtures and mocked provider responses.

```sh
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python3 -m unittest discover -s scripts -p 'test_*.py'
```
