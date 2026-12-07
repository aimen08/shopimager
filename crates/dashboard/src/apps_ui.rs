//! The Apps page: pick the apps every new Windows gets, and download their installers to the store PC.

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window, div, img,
    prelude::*, px, relative, rgb, rgba, svg,
};
use protocol::format_bytes;
use server::apps::{CATEGORIES, CatalogApp};

use crate::Dashboard;
use crate::state::Download;
use crate::theme::*;
use crate::ui::{MAIN_PAD_L, MAIN_PAD_R, SIDEBAR_W, page_header};

const TILE_MIN_W: f32 = 260.;
const TILE_GAP: f32 = 16.;

/// The app's logo: a full-color image, or a single-color glyph tinted with the brand color.
pub fn app_logo(app: &CatalogApp, size: f32) -> AnyElement {
    let path = SharedString::from(app.icon.clone());
    if app.mono {
        svg().path(path).size(px(size * 0.82)).flex_none().text_color(rgb(app.color_u32())).into_any_element()
    } else {
        img(path).size(px(size)).flex_none().into_any_element()
    }
}

impl Dashboard {
    pub(crate) fn render_apps_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let apps = &self.state.apps;
        let viewport = f32::from(window.viewport_size().width);
        let main_w = viewport - SIDEBAR_W - MAIN_PAD_L - MAIN_PAD_R;
        let cols = (((main_w + TILE_GAP) / (TILE_MIN_W + TILE_GAP)).floor() as usize).clamp(1, 6);

        let downloaded: Vec<_> = apps.selection.iter().filter_map(|id| apps.cached.get(id)).collect();
        let bytes: u64 = downloaded.iter().map(|c| c.bytes).sum();
        let missing = apps.missing().len();
        let summary = format!("{} selected · {} downloaded · {}", apps.selection.len(), downloaded.len(), format_bytes(bytes));

        let action: AnyElement = if apps.downloading() {
            big_button("download-apps", "icons/loader.svg", "Downloading...".into(), false).into_any_element()
        } else if missing == 0 {
            big_button("download-apps", "icons/check.svg", "All downloaded".into(), false).into_any_element()
        } else {
            let label = if missing == 1 { "Download 1 app".to_string() } else { format!("Download {missing} apps") };
            big_button("download-apps", "icons/download.svg", label, true)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_downloads(cx)))
                .into_any_element()
        };

        let mut sections = div().flex().flex_col();
        for category in CATEGORIES {
            let in_category: Vec<&CatalogApp> = apps.catalog.iter().filter(|a| a.category == category).collect();
            if in_category.is_empty() {
                continue;
            }
            sections = sections
                .child(
                    div()
                        .mt(px(26.))
                        .mb(px(14.))
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(MUTED))
                        .child(category.to_uppercase()),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(cols as u16)
                        .gap(px(TILE_GAP))
                        .children(in_category.into_iter().map(|app| self.app_tile(app, cx))),
                );
        }

        div()
            .id("apps-page")
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .pl(px(MAIN_PAD_L))
            .pr(px(MAIN_PAD_R))
            .pt(px(27.))
            .pb(px(28.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(20.))
                    .child(page_header("Apps", "Installed silently on every new Windows. Downloaded once to this store PC."))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(28.))
                            .pt(px(4.))
                            .child(div().text_size(px(16.)).text_color(rgb(MUTED)).child(summary))
                            .child(action),
                    ),
            )
            .child(sections)
            .child(
                div()
                    .mt(px(34.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon("icons/info.svg", 22., MUTED))
                    .child(div().text_size(px(16.)).text_color(rgb(MUTED)).child(
                        "Apps install as the PC finishes setup, before anyone signs in. Per-user apps like Discord and Spotify aren't listed.",
                    )),
            )
            .into_any_element()
    }

    fn app_tile(&self, app: &CatalogApp, cx: &mut Context<Self>) -> AnyElement {
        let apps = &self.state.apps;
        let selected = apps.selection.contains(&app.id);
        let id = app.id.clone();

        let status: Div = match (apps.downloads.get(&app.id), apps.cached.get(&app.id)) {
            (Some(Download::Running(percent)), _) => {
                let p = percent.unwrap_or(0.0);
                let text = match percent {
                    Some(p) => format!("Downloading {:.0}%", p),
                    None => "Downloading...".to_string(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(15.))
                            .text_color(rgb(TEXT2))
                            .child(icon("icons/arrow-down.svg", 16., AMBER))
                            .child(text),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(TRACK))
                            .child(div().h_full().rounded_full().bg(rgb(AMBER)).w(relative((p / 100.0).clamp(0.03, 1.0)))),
                    )
            }
            (Some(Download::Queued), _) => div().text_size(px(15.)).text_color(rgb(MUTED)).child("Waiting to download"),
            (Some(Download::Failed(error)), _) => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(14.))
                .text_color(rgb(RED_TEXT))
                .child(icon("icons/circle-alert.svg", 16., RED))
                .child(div().flex_1().min_w(px(0.)).truncate().child(format!("Failed: {error}"))),
            (None, Some(cached)) => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(15.))
                .text_color(rgb(TEXT2))
                .child(icon("icons/check.svg", 17., GREEN))
                .child(div().flex_1().min_w(px(0.)).truncate().child(format!("{} · {}", short_version(&cached.version), format_bytes(cached.bytes)))),
            (None, None) => div().text_size(px(15.)).text_color(rgb(MUTED)).child("Not downloaded"),
        };

        let logo_tile = div()
            .flex_none()
            .size(px(56.))
            .rounded(px(11.))
            .flex()
            .items_center()
            .justify_center()
            .map(|this| if app.mono { this.bg(rgba((app.color_u32() << 8) | 0x24)) } else { this.bg(rgb(0x1A2232)) })
            .child(app_logo(app, 34.));

        div()
            .id(SharedString::from(format!("app-{}", app.id)))
            .h(px(94.))
            .px(px(15.))
            .flex()
            .items_center()
            .gap(px(14.))
            .rounded(px(10.))
            .border_1()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    this.bg(rgb(SELECT_BG)).border_color(rgb(SELECT_BORDER))
                } else {
                    this.bg(rgb(CARD)).border_color(rgb(BORDER)).hover(|s| s.border_color(rgb(BORDER_HOVER)))
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.state.apps.toggle(&id);
                cx.notify();
            }))
            .child(logo_tile)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).truncate().child(app.name.clone()))
                    .child(status),
            )
            .child(checkbox(selected, false))
            .into_any_element()
    }
}

/// "158.0.8127.108" → "158.0.8127"
fn short_version(version: &str) -> String {
    version.split('.').take(3).collect::<Vec<_>>().join(".")
}

/// 26px rounded checkbox; `danger` fills it red instead of the accent gradient.
pub fn checkbox(checked: bool, danger: bool) -> Div {
    let base = div().flex_none().size(px(26.)).rounded(px(6.)).flex().items_center().justify_center();
    if checked {
        let base = if danger { base.bg(rgb(DANGER)) } else { base.bg(accent()) };
        base.child(icon("icons/check.svg", 18., WHITE))
    } else {
        base.border_2().border_color(rgb(0x4A5468))
    }
}

fn big_button(id: &'static str, icon_path: &'static str, label: String, enabled: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(px(46.))
        .px(px(22.))
        .rounded(px(9.))
        .text_size(px(17.))
        .font_weight(FontWeight::SEMIBOLD)
        .map(|this| {
            if enabled {
                this.bg(accent()).text_color(rgb(WHITE)).cursor_pointer().hover(|s| s.opacity(0.88))
            } else {
                this.bg(rgb(GHOST_BG)).border_1().border_color(rgb(GHOST_BORDER)).text_color(rgb(MUTED))
            }
        })
        .child(icon(icon_path, 22., if enabled { WHITE } else { MUTED }))
        .child(label)
}