//! Icons (Lucide, ISC license) and the Inter font (OFL), compiled into the executable.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

macro_rules! embed {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/", $path)) as &[u8])),*]
    };
}

static FILES: &[(&str, &[u8])] = embed![
    "icons/activity.svg",
    "icons/cable.svg",
    "icons/circle-alert.svg",
    "icons/circle-check.svg",
    "icons/clock.svg",
    "icons/copy.svg",
    "icons/cpu.svg",
    "icons/database.svg",
    "icons/disc-3.svg",
    "icons/ethernet-port.svg",
    "icons/folder-open.svg",
    "icons/hard-drive.svg",
    "icons/house.svg",
    "icons/info.svg",
    "icons/key-round.svg",
    "icons/layers.svg",
    "icons/loader.svg",
    "icons/locate.svg",
    "icons/memory-stick.svg",
    "icons/minus.svg",
    "icons/monitor-down.svg",
    "icons/monitor.svg",
    "icons/network.svg",
    "icons/power.svg",
    "icons/rotate-ccw.svg",
    "icons/server.svg",
    "icons/settings.svg",
    "icons/shield-check.svg",
    "icons/shield.svg",
    "icons/square.svg",
    "icons/triangle-alert.svg",
    "icons/x.svg",
];

pub static FONTS: &[&[u8]] = &[
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/Inter-Regular.ttf")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/Inter-Medium.ttf")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/Inter-SemiBold.ttf")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/Inter-Bold.ttf")),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES.iter().find(|(p, _)| *p == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(FILES.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(*p)).collect())
    }
}
