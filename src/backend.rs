use gtk::{gio, prelude::*};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, fs, path::PathBuf};

use crate::calendar::{EditVersion, Event, Invitation, Preferences, Timing};

const HELPER: &str = include_str!("../scripts/calendar_backend.py");

#[derive(Serialize)]
pub struct Request<'a> {
    pub start: i64,
    pub end: i64,
    pub zone: &'a str,
    pub visibility: &'a BTreeMap<String, bool>,
}

#[derive(Serialize)]
pub struct SaveRequest {
    pub operation: &'static str,
    pub account: String,
    pub calendar: String,
    pub id: String,
    pub title: String,
    pub location: String,
    pub description: String,
    pub edit: Option<EditVersion>,
    #[serde(flatten)]
    pub timing: Timing,
}

#[derive(Serialize)]
pub struct ReplyRequest<'a> {
    pub operation: &'static str,
    pub account: &'a str,
    pub calendar: &'a str,
    pub id: &'a str,
    pub invitation: &'a Invitation,
    pub response: &'a str,
}

#[derive(Deserialize)]
pub struct WriteResult {
    pub event: Option<Event>,
    pub response: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub retry_after: u64,
}

pub fn start<T: DeserializeOwned + 'static>(
    request: &impl Serialize,
    finished: impl FnOnce(Result<T, String>) + 'static,
) -> Result<gio::Subprocess, String> {
    let input = serde_json::to_string(request).map_err(|error| error.to_string())?;
    let flags = gio::SubprocessFlags::STDIN_PIPE
        | gio::SubprocessFlags::STDOUT_PIPE
        | gio::SubprocessFlags::STDERR_SILENCE;
    let process = gio::Subprocess::newv(
        &["python3".as_ref(), "-c".as_ref(), HELPER.as_ref()],
        flags,
    ).map_err(|_| "Couldn’t start the calendar helper. Check that Python 3 is installed.".to_owned())?;
    process.communicate_utf8_async(
        Some(input),
        gio::Cancellable::NONE,
        move |result| finished(result
            .ok()
            .and_then(|(output, _)| output)
            .and_then(|json| serde_json::from_str(&json).ok())
            .ok_or_else(|| "The calendar helper stopped before returning a result.".into())),
    );
    Ok(process)
}

fn preferences_path() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("io.github", "Dayhound", "Dayhound")?;
    Some(dirs.config_dir().join("preferences.json"))
}

pub fn read_preferences() -> Preferences {
    preferences_path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_preferences(preferences: &Preferences) -> Result<(), Box<dyn std::error::Error>> {
    let path = preferences_path().ok_or("No writable configuration directory")?;
    fs::create_dir_all(path.parent().unwrap())?;
    gio::File::for_path(path).replace_contents(
        &serde_json::to_vec_pretty(preferences)?,
        None,
        false,
        gio::FileCreateFlags::PRIVATE,
        gio::Cancellable::NONE,
    )?;
    Ok(())
}
