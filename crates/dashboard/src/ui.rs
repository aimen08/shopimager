//! Rendering. Sizes and spacing follow docs/design/dashboard-mockup.jpg (1536×1024).

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, ParentElement,
    SharedString, Styled, Transformation, Window, WindowControlArea, div, percentage, prelude::*, pulsating_between, px,
    relative, rgb,
};
use protocol::{Firmware, format_bytes, format_ram};
use server::{Command, Service};

use crate::Dashboard;
use crate::install_ui::install_progress;
use crate::state::{BootingPc, LogLine, Machine, Page};
use crate::theme::*;

pub const TITLEBAR_H: f32 = 56.;
pub const SIDEBAR_W: f32 = 232.;
pub const ACTIVITY_W: f32 = 307.;
pub const MAIN_PAD_L: f32 = 23.;
pub const MAIN_PAD_R: f32 = 13.;
const GAP_X: f32 = 15.;
const GAP_Y: f32 = 22.;
const CARD_MIN_W: f32 = 290.;

impl Dashboard {
    // ------------------------------------------------------------------ title bar

    pub(crate) fn render_titlebar(&self, window: &Window) -> impl IntoElement {
        let s = &self.state;
        let (boot_text, boot_color) =
            if s.boot_server_ready() { ("Boot server ready", GREEN) } else { ("Boot server not ready", AMBER) };
        let (winpe_text, winpe_color) = match &s.boot_files {
            Some(files) if files.ready() => (format!("WinPE {}", format_bytes(files.wim_bytes)), GREEN),
            _ => ("WinPE not built".to_string(), AMBER),
        };
        let (image_text, image_color) = match &s.windows_image {
            Some(image) => (image.short(), GREEN),
            None => ("No Windows image yet".to_string(), AMBER),
        };
        let max_icon = if window.is_maximized() { "icons/copy.svg" } else { "icons/square.svg" };

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TITLEBAR_H))
            .bg(rgb(TITLEBAR))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .id("titlebar-drag")
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(25.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex_none()
                            .size(px(44.))
                            .rounded(px(10.))
                            .bg(accent())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("icons/monitor.svg", 26., WHITE)),
                    )
                    .child(div().ml(px(17.)).text_size(px(24.)).font_weight(FontWeight::BOLD).child("ShopImager"))
                    .child(div().mx(px(21.)).w(px(1.)).h(px(26.)).bg(rgb(0x3A4352)))
                    .child(div().text_size(px(18.)).text_color(rgb(MUTED)).child("Windows install station"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(19.))
                            .child(top_pill(boot_text, boot_color))
                            .child(top_pill(winpe_text, winpe_color))
                            .child(top_pill(image_text, image_color)),
                    )
                    .child(div().w(px(33.))),
            )
            .child(caption_button("caption-min", "icons/minus.svg", WindowControlArea::Min, CONTROL_HOVER))
            .child(caption_button("caption-max", max_icon, WindowControlArea::Max, CONTROL_HOVER))
            .child(caption_button("caption-close", "icons/x.svg", WindowControlArea::Close, CLOSE_HOVER))
    }

    // ------------------------------------------------------------------ sidebar

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.state;
        let listening = s.service_up(Service::Control);
        let (state_color, state_text) = if s.demo || listening {
            (GREEN, "Listening")
        } else if s.services.contains_key(Service::Control.name()) || s.startup_error.is_some() {
            (RED, "Not listening")
        } else {
            (AMBER, "Starting...")
        };
        let ip = s.ip.map(|ip| ip.to_string()).unwrap_or_else(|| "No address".into());
        let link = s.link.clone().unwrap_or_else(|| "Network card unknown".into());

        div()
            .w(px(SIDEBAR_W))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .bg(rgb(SIDEBAR))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(10.))
                    .pt(px(27.))
                    .child(self.nav_item(Page::Dashboard, "icons/house.svg", "Dashboard", cx))
                    .child(self.nav_item(Page::Apps, "icons/layout-grid.svg", "Apps", cx))
                    .child(self.nav_item(Page::Activity, "icons/activity.svg", "Activity", cx))
                    .child(self.nav_item(Page::Images, "icons/database.svg", "Images", cx))
                    .child(self.nav_item(Page::Setup, "icons/wrench.svg", "Setup", cx))
                    .child(self.nav_item(Page::Settings, "icons/settings.svg", "Settings", cx)),
            )
            .child(
                div()
                    .mx(px(12.))
                    .mb(px(26.))
                    .px(px(20.))
                    .py(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .rounded(px(10.))
                    .bg(rgb(STORE_BG))
                    .border_1()
                    .border_color(rgb(STORE_BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(icon("icons/server.svg", 28., TEXT2))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_size(px(17.)).font_weight(FontWeight::BOLD).child("Store PC"))
                                    .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(ip)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .pl(px(2.))
                            .child(icon("icons/ethernet-port.svg", 22., TEXT2))
                            .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(link)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(18.))
                            .pl(px(6.))
                            .child(dot(state_color, 12.))
                            .child(div().text_size(px(15.)).text_color(rgb(state_color)).child(state_text)),
                    ),
            )
    }

    fn nav_item(&self, page: Page, icon_path: &'static str, label: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.state.page == page;
        div()
            .id(label)
            .flex()
            .items_center()
            .gap(px(16.))
            .h(px(46.))
            .px(px(17.))
            .rounded(px(10.))
            .border_1()
            .cursor_pointer()
            .text_size(px(17.))
            .map(|this| {
                if active {
                    this.bg(nav_active()).border_color(rgb(NAV_BORDER)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(WHITE))
                } else {
                    this.border_color(gpui::transparent_black()).text_color(rgb(TEXT2)).hover(|s| s.bg(rgb(NAV_HOVER)))
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.state.page = page;
                cx.notify();
            }))
            .child(icon(icon_path, 22., if active { WHITE } else { TEXT2 }))
            .child(div().flex_1().child(label))
            .when(page == Page::Setup && !self.state.demo && self.setup_steps_left() > 0, |this| {
                this.child(dot(AMBER, 10.))
            })
            .when(page == Page::Apps && !self.state.apps.selection.is_empty(), |this| {
                this.child(
                    div()
                        .flex_none()
                        .min_w(px(26.))
                        .h(px(26.))
                        .px(px(7.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(accent())
                        .text_size(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(WHITE))
                        .child(self.state.apps.selection.len().to_string()),
                )
            })
    }

    // ------------------------------------------------------------------ pages

    pub(crate) fn render_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.state.page {
            Page::Dashboard => self.render_dashboard(window, cx),
            Page::Apps => self.render_apps_page(window, cx),
            Page::Activity => self.render_activity_page(),
            Page::Images => self.render_images_page(),
            Page::Settings => self.render_settings_page(cx),
            Page::Setup => self.render_setup_page(cx),
        }
    }

    fn render_dashboard(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.state;
        let viewport = f32::from(window.viewport_size().width);
        let main_w = viewport - SIDEBAR_W - MAIN_PAD_L - MAIN_PAD_R - ACTIVITY_W - MAIN_PAD_R;
        let cols = (((main_w + GAP_X) / (CARD_MIN_W + GAP_X)).floor() as usize).clamp(1, 6);

        let booting = s.booting.len();
        let loader = icon("icons/loader.svg", 36., AMBER);
        let loader: AnyElement = if booting > 0 {
            loader
                .with_animation("spin", Animation::new(Duration::from_millis(1800)).repeat(), |svg, delta| {
                    svg.with_transformation(Transformation::rotate(percentage(delta)))
                })
                .into_any_element()
        } else {
            loader.into_any_element()
        };
        let stats = div()
            .grid()
            .grid_cols(4)
            .gap(px(GAP_X))
            .child(stat(icon("icons/monitor.svg", 36., SKY), "Online", s.online().to_string()))
            .child(stat(loader, "Booting", booting.to_string()))
            .child(stat(icon("icons/hard-drive.svg", 36., ICON), "Disks found", s.disks_found().to_string()))
            .child(stat(
                icon("icons/server.svg", 36., if s.boot_server_ready() { GREEN } else { AMBER }),
                "Boot server",
                if s.boot_server_ready() { "Ready" } else { "Not ready" },
            ));

        let mut cards: Vec<AnyElement> = Vec::new();
        for machine in &s.machines {
            cards.push(self.render_pc_card(machine, cx));
        }
        for (i, pc) in s.booting.iter().enumerate() {
            cards.push(render_booting_card(pc, i));
        }
        let empty = cards.is_empty();
        let placeholders = if empty { cols } else { (cols - cards.len() % cols) % cols };
        for _ in 0..placeholders {
            cards.push(placeholder());
        }

        let problems = s.problems();
        div()
            .id("dashboard-scroll")
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .pl(px(MAIN_PAD_L))
            .pr(px(MAIN_PAD_R))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pt(px(27.))
                    .pb(px(28.))
                    .child(page_header("Dashboard", "PCs that network-boot show up here automatically"))
                    .when(!problems.is_empty(), |this| this.child(problems_banner(problems)))
                    .when(!s.demo && self.setup_steps_left() > 0, |this| this.child(self.setup_banner(cx)))
                    .when(empty, |this| this.child(connect_hint()))
                    .child(div().mt(px(22.)).child(stats))
                    .child(
                        div()
                            .mt(px(30.))
                            .grid()
                            .grid_cols(cols as u16)
                            .gap_x(px(GAP_X))
                            .gap_y(px(GAP_Y))
                            .children(cards),
                    ),
            )
            .into_any_element()
    }

    fn render_pc_card(&self, m: &Machine, cx: &mut Context<Self>) -> AnyElement {
        let info = &m.info;
        let conn = m.conn;
        let firmware = match info.firmware {
            Firmware::Uefi => "UEFI",
            Firmware::Bios => "Legacy BIOS",
            Firmware::Unknown => "Unknown firmware",
        };
        let secure_boot = match info.secure_boot {
            Some(true) => " · Secure Boot on",
            Some(false) => " · Secure Boot off",
            None => "",
        };
        let key = match &info.firmware_key_last5 {
            Some(last5) => format!("Windows key in BIOS ({last5})"),
            None => "No Windows key in BIOS".to_string(),
        };
        let serial = format!("Serial {} · {}{}", info.serial, m.ip, if info.in_winpe { "" } else { " · test agent" });

        let blocker = self.state.install_blocker(m);
        let actions = if let Some(install) = m.install.as_ref().filter(|i| i.done.is_none() || !m.online || i.done.as_ref().is_some_and(|(ok, _)| *ok)) {
            install_progress(m, install)
        } else if m.online {
            let install_button = if blocker.is_none() {
                primary_button(format!("install-{conn}"), "Install").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.state.open_install(conn);
                    cx.notify();
                }))
            } else {
                primary_button(format!("install-{conn}"), "Install").opacity(0.4).cursor_default()
            };
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .when_some(blocker.filter(|_| m.install.is_none()), |this, why| {
                    this.child(div().text_size(px(13.)).text_color(rgb(MUTED)).child(format!("Install: {why}")))
                })
                .when_some(m.install.as_ref().and_then(|i| i.done.clone()).filter(|(ok, _)| !ok), |this, (_, message)| {
                    this.child(div().text_size(px(13.)).text_color(rgb(RED_TEXT)).child(format!("Last install failed: {message}")))
                })
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(install_button)
                        .child(ghost_button(format!("identify-{conn}"), "Identify").on_click(cx.listener(
                            move |this, _: &ClickEvent, _, _| this.send(Command::Identify { conn }),
                        )))
                        .child(icon_button(format!("restart-{conn}"), "icons/rotate-ccw.svg").on_click(cx.listener(
                            move |this, _: &ClickEvent, _, _| this.send(Command::Reboot { conn }),
                        )))
                        .child(icon_button(format!("shutdown-{conn}"), "icons/power.svg").on_click(cx.listener(
                            move |this, _: &ClickEvent, _, _| this.send(Command::Shutdown { conn }),
                        ))),
                )
        } else {
            div().flex().gap(px(12.)).child(ghost_button(format!("remove-{conn}"), "Remove").on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.state.machines.retain(|m| m.conn != conn);
                    cx.notify();
                },
            )))
        };

        div()
            .id(SharedString::from(format!("pc-{conn}")))
            .flex()
            .flex_col()
            .pt(px(15.))
            .px(px(16.))
            .pb(px(15.))
            .rounded(px(12.))
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(BORDER))
            .hover(|style| style.border_color(rgb(BORDER_HOVER)))
            .when(!m.online, |this| this.opacity(0.6))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(
                        div()
                            .h(px(39.))
                            .px(px(15.))
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .bg(accent())
                            .text_size(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(WHITE))
                            .child(m.label.clone()),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .child(status_pill(if m.online { "Online" } else { "Offline" }, if m.online { Tone::Good } else { Tone::Muted })),
                    ),
            )
            .child(
                div()
                    .mt(px(12.))
                    .text_size(px(19.))
                    .font_weight(FontWeight::BOLD)
                    .truncate()
                    .child(format!("{} {}", info.manufacturer, info.model)),
            )
            .child(div().mt(px(2.)).text_size(px(15.5)).text_color(rgb(MUTED)).truncate().child(serial))
            .child(div().mt(px(14.)).h(px(1.)).bg(rgb(DIVIDER)))
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .child(spec("icons/cpu.svg", info.cpu.clone()))
                    .child(spec("icons/memory-stick.svg", format_ram(info.ram_bytes)))
                    .child(spec("icons/shield.svg", format!("{firmware}{secure_boot}")))
                    .child(spec("icons/key-round.svg", key)),
            )
            .child(
                div()
                    .mt(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(11.))
                    .child(section_label("DISKS"))
                    .when(info.disks.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(px(14.))
                                .text_color(rgb(AMBER))
                                .child("No disks found. Intel PCs may need the RST/VMD driver in drivers\\winpe."),
                        )
                    })
                    .children(info.disks.iter().map(disk_row)),
            )
            .when_some(m.status.clone().filter(|_| m.online), |this, status| {
                this.child(
                    div()
                        .mt(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(14.))
                        .text_color(rgb(SKY))
                        .child(dot(SKY, 8.))
                        .child(status),
                )
            })
            .child(div().flex_1().min_h(px(26.)))
            .child(actions)
            .into_any_element()
    }

    // ------------------------------------------------------------------ activity

    pub(crate) fn render_activity_panel(&self) -> impl IntoElement {
        panel()
            .w(px(ACTIVITY_W))
            .flex_none()
            .mt(px(24.))
            .mb(px(37.))
            .mr(px(MAIN_PAD_R))
            .flex()
            .flex_col()
            .child(div().px(px(17.)).pt(px(12.)).pb(px(22.)).text_size(px(25.)).font_weight(FontWeight::BOLD).child("Activity"))
            .child(
                div()
                    .id("activity-panel")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(17.))
                    .children(timeline(self.state.log.iter(), 80)),
            )
    }

    fn render_activity_page(&self) -> AnyElement {
        let log = &self.state.log;
        page_scroll("activity-page")
            .child(page_header("Activity", "Every boot request, file transfer and connection since ShopImager started"))
            .child(
                panel()
                    .mt(px(22.))
                    .px(px(20.))
                    .pt(px(20.))
                    .pb(px(2.))
                    .when(log.is_empty(), |this| {
                        this.pb(px(20.)).child(div().text_size(px(16.)).text_color(rgb(MUTED)).child("Nothing yet."))
                    })
                    .children(timeline(log.iter(), usize::MAX)),
            )
            .into_any_element()
    }

    fn render_images_page(&self) -> AnyElement {
        let s = &self.state;
        let winpe = match &s.boot_files {
            Some(files) if files.ready() => panel_card("icons/disc-3.svg", "WinPE boot image", status_pill("Ready", Tone::Good))
                .child(kv("Size", format_bytes(files.wim_bytes)))
                .child(kv("Built", files.wim_modified.map(crate::clock::date).unwrap_or_else(|| "Unknown".into())))
                .child(kv("Location", s.data_dir.join("tftp").display().to_string()))
                .child(kv("Rebuild with", "scripts\\build-winpe.ps1")),
            _ => panel_card("icons/disc-3.svg", "WinPE boot image", status_pill("Not built", Tone::Warn))
                .child(note("Client PCs download this to boot from the network. Build it on the Setup page.")),
        };
        let windows = match &s.windows_image {
            Some(image) => {
                let version = match (image.display_version.is_empty(), image.build.is_empty()) {
                    (false, false) => format!("{} {} (build {})", image.name, image.display_version, image.build),
                    (false, true) => format!("{} {}", image.name, image.display_version),
                    _ => image.name.clone(),
                };
                panel_card("icons/layers.svg", "Windows image", status_pill("Ready", Tone::Good))
                    .child(kv("Version", version))
                    .child(kv("Editions", image.editions.join(", ")))
                    .child(kv("Language", image.language.clone()))
                    .child(kv("Size", format_bytes(image.bytes)))
                    .child(kv("Built", image.built.clone()))
                    .child(kv("Updates", if image.updates.is_empty() { "None merged".into() } else { image.updates.join(", ") }))
                    .child(kv("Location", image.path.clone()))
                    .child(kv("Rebuild with", "scripts\\build-windows-image.ps1"))
            }
            None => panel_card("icons/layers.svg", "Windows image", status_pill("Not built", Tone::Warn)).child(note(
                "The Windows that gets installed on customer PCs. Build it on the Setup page from Microsoft's Windows 11 ISO: it keeps the editions you choose and merges the latest update.",
            )),
        };
        page_scroll("images-page")
            .child(page_header("Images", "What client PCs boot, and the Windows they get"))
            .child(div().mt(px(22.)).grid().grid_cols(2).gap(px(GAP_X)).child(winpe).child(windows))
            .into_any_element()
    }

    fn render_settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.state;
        let services = [Service::ProxyDhcp, Service::Tftp, Service::Discovery, Service::Control];
        let mut network = panel_card("icons/network.svg", "Network services", div());
        for service in services {
            let (pill, detail) = match s.services.get(service.name()) {
                Some(Ok(addr)) => (status_pill("Running", Tone::Good), addr.clone()),
                Some(Err(error)) => (status_pill("Failed", Tone::Error), error.clone()),
                None => (status_pill("Not started", Tone::Muted), String::new()),
            };
            network = network.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(DIVIDER))
                    .child(div().w(px(240.)).flex_none().text_size(px(15.)).text_color(rgb(TEXT2)).child(service.name()))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(14.)).text_color(rgb(MUTED)).truncate().child(detail))
                    .child(pill),
            );
        }
        let store = panel_card("icons/server.svg", "Store PC", div())
            .child(kv("Address", s.ip.map(|ip| ip.to_string()).unwrap_or_else(|| "Not detected".into())))
            .child(kv("Network card", s.link.clone().unwrap_or_else(|| "Unknown".into())))
            .child(kv("Data folder", s.data_dir.display().to_string()))
            .child(kv("Ports", "UDP 67, 69, 4011, 47800 · TCP 47801"));
        let about = panel_card("icons/info.svg", "About", div())
            .child(kv("Version", env!("CARGO_PKG_VERSION")))
            .child(kv("Project", "github.com/aimen08/shopimager"))
            .child(
                div().pt(px(14.)).child(ghost_button("open-project", "Open project page").on_click(cx.listener(
                    |_, _: &ClickEvent, _, cx| cx.open_url("https://github.com/aimen08/shopimager"),
                ))),
            );
        page_scroll("settings-page")
            .child(page_header("Settings", "How this store PC is set up"))
            .child(
                div()
                    .mt(px(22.))
                    .grid()
                    .grid_cols(2)
                    .gap(px(GAP_X))
                    .child(store)
                    .child(about)
                    .child(div().col_span(2).child(network)),
            )
            .into_any_element()
    }
}

// ---------------------------------------------------------------------- components

fn top_pill(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(9.))
        .h(px(36.))
        .px(px(14.))
        .rounded_full()
        .bg(rgb(PILL_BG))
        .border_1()
        .border_color(rgb(PILL_BORDER))
        .text_size(px(15.))
        .text_color(rgb(TEXT))
        .child(dot(color, 10.))
        .child(text.into())
}

fn caption_button(id: &'static str, icon_path: &'static str, area: WindowControlArea, hover: u32) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(58.))
        .h_full()
        .window_control_area(area)
        .hover(move |style| style.bg(rgb(hover)))
        .child(icon(icon_path, 20., TEXT))
}

fn icon_button(id: String, icon_path: &'static str) -> gpui::Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_none()
        .size(px(38.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(rgb(GHOST_BG))
        .border_1()
        .border_color(rgb(GHOST_BORDER))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(GHOST_BG_HOVER)).border_color(rgb(0x56627A)))
        .child(icon(icon_path, 18., TEXT))
}

pub(crate) fn page_header(title: &'static str, subtitle: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .child(div().text_size(px(32.)).font_weight(FontWeight::BOLD).line_height(px(38.)).child(title))
        .child(div().text_size(px(17.)).text_color(rgb(MUTED)).child(subtitle))
}

fn page_scroll(id: &'static str) -> gpui::Stateful<Div> {
    div().id(id).flex_1().min_w(px(0.)).h_full().overflow_y_scroll().px(px(MAIN_PAD_L)).pt(px(27.)).pb(px(28.)).flex().flex_col()
}

fn stat(icon_el: impl IntoElement, label: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .h(px(86.))
        .flex()
        .items_center()
        .gap(px(26.))
        .pl(px(24.))
        .rounded(px(10.))
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(BORDER))
        .child(icon_el)
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(label))
                .child(div().text_size(px(26.)).font_weight(FontWeight::BOLD).line_height(px(32.)).child(value.into())),
        )
}

fn spec(icon_path: &'static str, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .pl(px(2.))
        .child(icon(icon_path, 18., ICON))
        .child(div().flex_1().min_w(px(0.)).text_size(px(14.5)).text_color(rgb(TEXT2)).truncate().child(text.into()))
}

fn disk_row(disk: &protocol::DiskInfo) -> Div {
    let meta = format!("{} · {}{}", format_bytes(disk.size_bytes), disk.bus, if disk.removable && disk.bus != "USB" { " · removable" } else { "" });
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .pl(px(2.))
                .child(icon("icons/hard-drive.svg", 18., ICON))
                .child(div().w(px(10.)).flex_none().text_size(px(13.)).text_color(rgb(TEXT2)).child(disk.number.to_string()))
                .child(div().flex_1().min_w(px(0.)).text_size(px(13.)).text_color(rgb(TEXT2)).truncate().child(disk.model.clone()))
                .child(div().flex_none().text_size(px(12.)).text_color(rgb(MUTED)).child(meta)),
        )
        .child(
            div()
                .ml(px(37.))
                .h(px(8.))
                .rounded_full()
                .bg(rgb(TRACK))
                .child(div().h_full().rounded_full().bg(accent()).w(relative(disk_gauge(disk.size_bytes)))),
        )
}

fn render_booting_card(pc: &BootingPc, index: usize) -> AnyElement {
    let (tone, title) = if !pc.supported {
        (Tone::Error, "Can't network-boot")
    } else if pc.progress.is_some() {
        (Tone::Boot, "Loading WinPE")
    } else {
        (Tone::Boot, "Network booting")
    };
    let (bg, border, fg) = tone.pill();
    let who = match (pc.mac.is_empty(), pc.ip) {
        (false, Some(ip)) => format!("{} · {ip}", pc.mac),
        (false, None) => pc.mac.clone(),
        (true, Some(ip)) => ip.to_string(),
        (true, None) => "Unknown PC".into(),
    };
    let pulse = dot(tone.dot(), 12.).with_animation(
        SharedString::from(format!("boot-pulse-{index}")),
        Animation::new(Duration::from_millis(1400)).repeat().with_easing(pulsating_between(0.35, 1.0)),
        |dot, delta| dot.opacity(delta),
    );
    let fraction = pc.progress.map(|(sent, total)| sent as f32 / total.max(1) as f32).unwrap_or(0.0).clamp(0.0, 1.0);

    div()
        .flex()
        .flex_col()
        .pt(px(22.))
        .px(px(16.))
        .pb(px(16.))
        .rounded(px(12.))
        .bg(rgb(CARD))
        .border_1()
        .border_color(rgb(BORDER))
        .child(
            div().flex().child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .h(px(37.))
                    .px(px(13.))
                    .rounded(px(10.))
                    .bg(rgb(bg))
                    .border_1()
                    .border_color(rgb(border))
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(fg))
                    .child(pulse)
                    .child(title),
            ),
        )
        .child(div().mt(px(18.)).text_size(px(16.)).text_color(rgb(TEXT2)).child(who))
        .map(|this| {
            if pc.supported {
                let detail = match pc.progress {
                    Some((sent, total)) => format!("{} of {}", format_bytes(sent), format_bytes(total)),
                    None => "Waiting for the PC to download WinPE...".into(),
                };
                this.child(
                    div()
                        .mt(px(28.))
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_1()
                                .h(px(16.))
                                .rounded_full()
                                .bg(rgb(TRACK))
                                .child(div().h_full().rounded_full().bg(accent()).w(relative(fraction))),
                        )
                        .child(
                            div()
                                .w(px(40.))
                                .flex_none()
                                .text_size(px(17.))
                                .font_weight(FontWeight::BOLD)
                                .child(format!("{}%", (fraction * 100.0).round() as u32)),
                        ),
                )
                .child(div().mt(px(10.)).text_size(px(15.)).text_color(rgb(MUTED)).child(detail))
            } else {
                this.child(div().mt(px(14.)).text_size(px(15.)).text_color(rgb(MUTED)).child(format!(
                    "It started in {} mode. Switch the BIOS to UEFI boot and try again.",
                    pc.arch
                )))
            }
        })
        .into_any_element()
}

fn placeholder() -> AnyElement {
    div()
        .min_h(px(220.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.))
        .rounded(px(12.))
        .bg(rgb(PLACEHOLDER_BG))
        .border_1()
        .border_dashed()
        .border_color(rgb(PLACEHOLDER_BORDER))
        .child(icon("icons/monitor.svg", 36., PLACEHOLDER_ICON))
        .child(div().text_size(px(14.5)).text_color(rgb(MUTED)).child("Waiting for PC..."))
        .into_any_element()
}

impl Dashboard {
    fn setup_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let left = self.setup_steps_left();
        panel()
            .mt(px(22.))
            .p(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .border_color(rgb(AMBER_BORDER))
            .child(icon("icons/wrench.svg", 24., AMBER))
            .child(div().flex_1().text_size(px(16.)).child(format!(
                "Finish setting up this store PC: {left} step{} left.",
                if left == 1 { "" } else { "s" }
            )))
            .child(primary_button("open-setup", "Open Setup").on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.state.page = Page::Setup;
                cx.notify();
            })))
    }
}

fn connect_hint() -> impl IntoElement {
    panel()
        .mt(px(22.))
        .p(px(18.))
        .flex()
        .gap(px(16.))
        .child(icon("icons/cable.svg", 28., SKY))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("Connect a PC to get started"))
                .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(
                    "Plug it into the shop network with a cable, turn it on, press the boot menu key (F12 on Dell, Lenovo and Acer · F9 on HP · F8 on ASUS · F11 on MSI) and pick the network / IPv4 option. It shows up here within a minute.",
                )),
        )
}

fn problems_banner(problems: Vec<String>) -> impl IntoElement {
    div()
        .mt(px(22.))
        .flex()
        .gap(px(12.))
        .p(px(14.))
        .rounded(px(10.))
        .bg(rgb(RED_BG))
        .border_1()
        .border_color(rgb(RED_BORDER))
        .child(icon("icons/triangle-alert.svg", 20., RED))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_size(px(15.))
                .text_color(rgb(RED_TEXT))
                .children(problems.into_iter().map(|p| div().child(p))),
        )
}

fn timeline<'a>(log: impl Iterator<Item = &'a LogLine>, limit: usize) -> Vec<AnyElement> {
    let lines: Vec<&LogLine> = log.take(limit).collect();
    let count = lines.len();
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let last = i + 1 == count;
            div()
                .flex()
                .gap(px(14.))
                .child(
                    div()
                        .w(px(30.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().pt(px(4.)).child(dot(line.tone.dot(), 12.)))
                        .when(!last, |this| this.child(div().mt(px(4.)).w(px(2.)).flex_1().bg(rgb(TIMELINE)))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .pb(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(line.time.clone()))
                        .child(div().text_size(px(15.5)).line_height(px(23.)).text_color(rgb(TEXT)).child(line.text.clone())),
                )
                .into_any_element()
        })
        .collect()
}

fn panel_card(icon_path: &'static str, title: &'static str, badge: impl IntoElement) -> Div {
    panel()
        .p(px(20.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(icon(icon_path, 24., SKY))
                        .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(title)),
                )
                .child(badge),
        )
}

fn kv(key: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .gap(px(16.))
        .py(px(10.))
        .border_b_1()
        .border_color(rgb(DIVIDER))
        .child(div().w(px(130.)).flex_none().text_size(px(15.)).text_color(rgb(MUTED)).child(key))
        .child(div().flex_1().min_w(px(0.)).text_size(px(15.)).text_color(rgb(TEXT2)).child(value.into()))
}

fn note(text: &'static str) -> impl IntoElement {
    div().pt(px(6.)).text_size(px(15.)).text_color(rgb(MUTED)).child(text)
}