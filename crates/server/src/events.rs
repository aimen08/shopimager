use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::UnboundedSender;

use crate::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
}

/// Sends events to the UI and appends log lines (and every event, in short form) to `logs\server.log`.
#[derive(Clone)]
pub(crate) struct Events {
    tx: UnboundedSender<Event>,
    file: Option<Arc<Mutex<File>>>,
}

impl Events {
    pub(crate) fn new(tx: UnboundedSender<Event>, log_dir: &Path) -> Self {
        let file = std::fs::create_dir_all(log_dir)
            .and_then(|_| OpenOptions::new().create(true).append(true).open(log_dir.join("server.log")))
            .ok()
            .map(|f| Arc::new(Mutex::new(f)));
        Self { tx, file }
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> (Self, tokio::sync::mpsc::UnboundedReceiver<Event>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (Self { tx, file: None }, rx)
    }

    pub(crate) fn send(&self, event: Event) {
        if let Some(file) = &self.file {
            let line = match &event {
                Event::Log { level, text } => format!("{:<5} {text}", level.label()),
                Event::BootProgress { .. } => String::new(),
                other => format!("event {other:?}"),
            };
            if !line.is_empty() {
                if let Ok(mut f) = file.lock() {
                    let _ = writeln!(f, "{} {line}", timestamp());
                }
            }
        }
        let _ = self.tx.send(event);
    }

    pub(crate) fn log(&self, level: Level, text: impl Into<String>) {
        self.send(Event::Log { level, text: text.into() });
    }
    pub(crate) fn debug(&self, text: impl Into<String>) {
        self.log(Level::Debug, text)
    }
    pub(crate) fn info(&self, text: impl Into<String>) {
        self.log(Level::Info, text)
    }
    pub(crate) fn warn(&self, text: impl Into<String>) {
        self.log(Level::Warn, text)
    }
    pub(crate) fn error(&self, text: impl Into<String>) {
        self.log(Level::Error, text)
    }
}

/// Seconds since the Unix epoch, UTC, as "YYYY-MM-DD HH:MM:SS" (no date crate needed).
fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}