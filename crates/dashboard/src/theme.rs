//! Colors sampled from the design mockup (docs/design/dashboard-mockup.jpg), plus shared building blocks.

use gpui::{
    Background, Div, ElementId, FontWeight, IntoElement, ParentElement, SharedString, Stateful, Styled, Svg, div,
    linear_color_stop, linear_gradient, prelude::*, px, rgb, svg,
};

pub const BG: u32 = 0x090E15;
pub const TITLEBAR: u32 = 0x0C111B;
pub const SIDEBAR: u32 = 0x0D131E;
pub const LINE: u32 = 0x1B2230;
pub const SURFACE: u32 = 0x101622;
pub const CARD: u32 = 0x121925;
pub const BORDER: u32 = 0x232B38;
pub const BORDER_HOVER: u32 = 0x334058;
pub const DIVIDER: u32 = 0x222A39;

pub const TEXT: u32 = 0xF3F6FA;
pub const TEXT2: u32 = 0xD9DFE8;
pub const MUTED: u32 = 0xA3ADBD;
pub const SUBTLE: u32 = 0x7C8699;
pub const ICON: u32 = 0xB4BDCB;
pub const WHITE: u32 = 0xFFFFFF;

pub const INDIGO: u32 = 0x4A59E8;
pub const CYAN: u32 = 0x26C8F4;
pub const SKY: u32 = 0x38C6F4;

pub const GREEN: u32 = 0x3DDC74;
pub const GREEN_TEXT: u32 = 0x8BE8B2;
pub const GREEN_BG: u32 = 0x0F2A22;
pub const GREEN_BORDER: u32 = 0x22543A;
pub const AMBER: u32 = 0xFDBA2D;
pub const AMBER_TEXT: u32 = 0xFFF1D6;
pub const AMBER_BG: u32 = 0x2E2516;
pub const AMBER_BORDER: u32 = 0x4A381C;
pub const RED: u32 = 0xF05252;
pub const RED_TEXT: u32 = 0xFFD0D0;
pub const RED_BG: u32 = 0x2A1519;
pub const RED_BORDER: u32 = 0x5C2328;
pub const GREY_BG: u32 = 0x151B26;

pub const TRACK: u32 = 0x242E3F;
pub const GHOST_BG: u32 = 0x121A27;
pub const GHOST_BG_HOVER: u32 = 0x1A2333;
pub const GHOST_BORDER: u32 = 0x3E485B;
pub const NAV_FROM: u32 = 0x232D62;
pub const NAV_TO: u32 = 0x1B3659;
pub const NAV_BORDER: u32 = 0x25467A;
pub const NAV_HOVER: u32 = 0x131A27;
pub const PILL_BG: u32 = 0x0E131F;
pub const PILL_BORDER: u32 = 0x2B3343;
pub const PLACEHOLDER_BG: u32 = 0x0E141E;
pub const PLACEHOLDER_BORDER: u32 = 0x2B3340;
pub const PLACEHOLDER_ICON: u32 = 0x6F7A90;
pub const TIMELINE: u32 = 0x343C4E;
pub const STORE_BG: u32 = 0x121A27;
pub const STORE_BORDER: u32 = 0x252E3D;
pub const CLOSE_HOVER: u32 = 0xC42B1C;
pub const SELECT_BG: u32 = 0x13203A;
pub const SELECT_BORDER: u32 = 0x2FA8F0;
pub const DANGER: u32 = 0xE5484D;
pub const DANGER_HOVER: u32 = 0xF0595E;
pub const CONTROL_HOVER: u32 = 0x1A2130;

/// The indigo → cyan accent used for badges, the primary button and progress fills.
pub fn accent() -> Background {
    linear_gradient(90., linear_color_stop(rgb(INDIGO), 0.), linear_color_stop(rgb(CYAN), 1.))
}

pub fn nav_active() -> Background {
    linear_gradient(90., linear_color_stop(rgb(NAV_FROM), 0.), linear_color_stop(rgb(NAV_TO), 1.))
}

pub fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg().path(SharedString::new_static(name)).size(px(size)).flex_none().text_color(rgb(color))
}

pub fn dot(color: u32, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(rgb(color))
}

#[derive(Clone, Copy)]
pub enum Tone {
    Good,
    Boot,
    Warn,
    Error,
    Muted,
    Info,
}

impl Tone {
    pub fn dot(self) -> u32 {
        match self {
            Tone::Good => GREEN,
            Tone::Boot | Tone::Warn => AMBER,
            Tone::Error => RED,
            Tone::Muted => SUBTLE,
            Tone::Info => SKY,
        }
    }

    /// (background, border, text) for a status pill.
    pub fn pill(self) -> (u32, u32, u32) {
        match self {
            Tone::Good => (GREEN_BG, GREEN_BORDER, GREEN_TEXT),
            Tone::Boot | Tone::Warn => (AMBER_BG, AMBER_BORDER, AMBER_TEXT),
            Tone::Error => (RED_BG, RED_BORDER, RED_TEXT),
            Tone::Muted | Tone::Info => (GREY_BG, PILL_BORDER, MUTED),
        }
    }
}

pub fn status_pill(text: impl Into<SharedString>, tone: Tone) -> Div {
    let (bg, border, fg) = tone.pill();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(32.))
        .px(px(9.))
        .rounded_full()
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .text_size(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .child(dot(tone.dot(), 10.))
        .child(text.into())
}

pub fn primary_button(id: impl Into<SharedString>, label: &'static str) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(38.))
        .px(px(17.))
        .rounded(px(8.))
        .bg(accent())
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(WHITE))
        .cursor_pointer()
        .hover(|style| style.opacity(0.88))
        .active(|style| style.opacity(0.75))
        .child(label)
}

pub fn ghost_button(id: impl Into<SharedString>, label: &'static str) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(38.))
        .px(px(13.))
        .rounded(px(8.))
        .bg(rgb(GHOST_BG))
        .border_1()
        .border_color(rgb(GHOST_BORDER))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(TEXT))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(GHOST_BG_HOVER)).border_color(rgb(0x56627A)))
        .active(|style| style.opacity(0.8))
        .child(label)
}

pub fn panel() -> Div {
    div().rounded(px(12.)).bg(rgb(SURFACE)).border_1().border_color(rgb(BORDER))
}

/// Disk sizes on a log scale from 32 GB to 2 TB, so a 512 GB SSD reads about two-thirds full.
pub fn disk_gauge(bytes: u64) -> f32 {
    let gb = (bytes as f64 / 1e9).max(1.0);
    (((gb / 32.0).log2()) / (2048f64 / 32.0).log2()).clamp(0.06, 1.0) as f32
}

pub fn section_label(text: &'static str) -> impl IntoElement {
    div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(rgb(MUTED)).child(text)
}