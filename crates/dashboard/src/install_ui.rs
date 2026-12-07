//! The "Install Windows" window and the install progress on PC cards.

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
    px, relative, rgb, rgba,
};
use protocol::format_bytes;
use server::Command;
use server::images::short_edition;

use crate::Dashboard;
use crate::apps_ui::{app_logo, checkbox};
use crate::state::{InstallState, Machine, Page};
use crate::theme::*;
use crate::ui::TITLEBAR_H;

impl Dashboard {
    pub(crate) fn render_install_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.state.dialog.as_ref()?;
        let m = self.state.machine(dialog.conn)?;
        let image = self.state.windows_image.as_ref()?;
        let info = &m.info;

        // Disk rows
        let mut disks = div().flex().flex_col().gap(px(12.));
        for disk in &info.disks {
            let usable = !disk.removable && disk.bus != "USB";
            let selected = dialog.disk == Some(disk.number);
            let number = disk.number;
            let meta = format!("{} · {}{}", format_bytes(disk.size_bytes), disk.bus, if usable { "" } else { " · removable" });
            let row = div()
                .id(SharedString::from(format!("disk-{number}")))
                .h(px(52.))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(16.))
                .rounded(px(10.))
                .border_1()
                .map(|this| {
                    if selected {
                        this.bg(rgb(SELECT_BG)).border_color(rgb(SELECT_BORDER))
                    } else {
                        this.border_color(rgb(BORDER))
                    }
                })
                .when(!usable, |this| this.opacity(0.45))
                .when(usable, |this| {
                    this.cursor_pointer().hover(|s| s.border_color(rgb(BORDER_HOVER))).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if let Some(d) = this.state.dialog.as_mut() {
                                d.disk = Some(number);
                                d.confirmed = false;
                            }
                            cx.notify();
                        },
                    ))
                })
                .child(radio(selected))
                .child(icon("icons/hard-drive.svg", 22., TEXT2))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Disk {number} · {}", disk.model)),
                )
                .child(div().flex_none().text_size(px(16.)).text_color(rgb(TEXT2)).child(meta));
            disks = disks.child(row);
        }

        // Edition switch
        let mut editions = div().flex().h(px(46.)).rounded(px(10.)).border_1().border_color(rgb(GHOST_BORDER)).overflow_hidden();
        for (index, edition) in image.editions.iter().enumerate() {
            let selected = dialog.edition == index;
            editions = editions.child(
                div()
                    .id(SharedString::from(format!("edition-{index}")))
                    .w(px(168.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .map(|this| if selected { this.bg(accent()).text_color(rgb(WHITE)) } else { this.text_color(rgb(TEXT)).hover(|s| s.bg(rgb(GHOST_BG_HOVER))) })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(d) = this.state.dialog.as_mut() {
                            d.edition = index;
                        }
                        cx.notify();
                    }))
                    .child(short_edition(edition).to_string()),
            );
        }
        let key_note = match &info.firmware_key_last5 {
            Some(last5) => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(16.))
                .text_color(rgb(GREEN_TEXT))
                .child(icon("icons/key-round.svg", 20., GREEN))
                .child(format!("Windows key in BIOS ({last5}): activates automatically if the edition matches")),
            None => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(16.))
                .text_color(rgb(MUTED))
                .child(icon("icons/key-round.svg", 20., MUTED))
                .child("No Windows key in BIOS: activate with the customer's key after install"),
        };

        // Apps for this install: the downloaded ones from the Apps page, each can be switched off here.
        let apps = &self.state.apps;
        let offered: Vec<_> = apps.selection.iter().filter(|id| apps.cached.contains_key(*id)).filter_map(|id| apps.app(id)).collect();
        let skipped = apps.selection.len() - offered.len();
        let mut pills = div().flex().flex_wrap().gap(px(12.));
        for app in &offered {
            let on = dialog.apps.contains(&app.id);
            let id = app.id.clone();
            pills = pills.child(
                div()
                    .id(SharedString::from(format!("pill-{}", app.id)))
                    .h(px(44.))
                    .pl(px(12.))
                    .pr(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .cursor_pointer()
                    .map(|this| if on { this.bg(rgb(SELECT_BG)).border_color(rgb(SELECT_BORDER)) } else { this.border_color(rgb(BORDER)).opacity(0.6) })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(d) = this.state.dialog.as_mut() {
                            if let Some(i) = d.apps.iter().position(|a| a == &id) {
                                d.apps.remove(i);
                            } else {
                                d.apps.push(id.clone());
                            }
                        }
                        cx.notify();
                    }))
                    .child(div().size(px(26.)).flex().items_center().justify_center().child(app_logo(app, 24.)))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(app.name.clone()))
                    .when(on, |this| this.child(icon("icons/check.svg", 18., SELECT_BORDER))),
            );
        }
        let apps_section = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(if offered.is_empty() {
                div().text_size(px(16.)).text_color(rgb(MUTED)).child("No apps downloaded yet.").into_any_element()
            } else {
                pills.into_any_element()
            })
            .when(skipped > 0, |this| {
                this.child(div().text_size(px(15.)).text_color(rgb(AMBER)).child(format!(
                    "{skipped} picked app{} not downloaded yet; skipped for this install.",
                    if skipped == 1 { " is" } else { "s are" }
                )))
            })
            .child(
                div()
                    .id("change-apps")
                    .text_size(px(16.))
                    .text_color(rgb(SKY))
                    .underline()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.state.dialog = None;
                        this.state.page = Page::Apps;
                        cx.notify();
                    }))
                    .child("Change in Apps"),
            );

        // Warning + confirmation
        let chosen = info.disks.iter().find(|d| Some(d.number) == dialog.disk);
        let ready = chosen.is_some() && dialog.confirmed;
        let warning = chosen.map(|disk| {
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(18.))
                .py(px(13.))
                .rounded(px(10.))
                .bg(rgb(RED_BG))
                .border_1()
                .border_color(rgb(0x7A2A31))
                .child(icon("icons/triangle-alert.svg", 26., RED))
                .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xF87171)).child(format!(
                    "Everything on Disk {} ({}, {}) will be erased.",
                    disk.number,
                    disk.model,
                    format_bytes(disk.size_bytes)
                )))
        });
        let confirm = div()
            .id("confirm-erase")
            .flex()
            .items_center()
            .gap(px(14.))
            .pl(px(6.))
            .cursor_pointer()
            .when(chosen.is_none(), |this| this.opacity(0.4))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(d) = this.state.dialog.as_mut() {
                    if d.disk.is_some() {
                        d.confirmed = !d.confirmed;
                    }
                }
                cx.notify();
            }))
            .child(checkbox(dialog.confirmed, true))
            .child(div().text_size(px(17.)).child(if chosen.is_some() { "I understand, erase this disk" } else { "Pick the disk to erase first" }));

        let edition_name = image.editions.get(dialog.edition).cloned().unwrap_or_default();
        let card = div()
            .id("install-dialog")
            .occlude()
            .w(px(714.))
            .max_h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(32.))
            .pt(px(26.))
            .pb(px(28.))
            .rounded(px(18.))
            .bg(rgb(0x0F1520))
            .border_1()
            .border_color(rgb(0x2E3747))
            .shadow_2xl()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex_none()
                            .h(px(48.))
                            .px(px(18.))
                            .flex()
                            .items_center()
                            .rounded(px(8.))
                            .bg(accent())
                            .text_size(px(26.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(WHITE))
                            .child(m.label.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(30.)).font_weight(FontWeight::BOLD).line_height(px(36.)).child("Install Windows"))
                            .child(div().text_size(px(17.)).text_color(rgb(TEXT2)).truncate().child(format!(
                                "{} {} · Serial {} · {}",
                                info.manufacturer, info.model, info.serial, m.ip
                            ))),
                    )
                    .child(
                        div()
                            .id("close-dialog")
                            .size(px(36.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(GHOST_BG_HOVER)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.state.dialog = None;
                                cx.notify();
                            }))
                            .child(icon("icons/x.svg", 24., TEXT)),
                    ),
            )
            .child(section("DISK").child(disks))
            .child(section("EDITION").child(div().flex().child(editions)).child(key_note))
            .child(section("APPS").child(apps_section))
            .child(div().mt(px(24.)).flex().flex_col().gap(px(14.)).children(warning).child(confirm))
            .child(div().mt(px(22.)).h(px(1.)).bg(rgb(DIVIDER)))
            .child(
                div()
                    .mt(px(20.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(16.)).text_color(rgb(MUTED)).child(format!(
                        "{} · copies {} from the store PC",
                        short_edition(&edition_name),
                        format_bytes(image.bytes)
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(14.))
                            .child(
                                ghost_button("cancel-install", "Cancel")
                                    .h(px(44.))
                                    .px(px(24.))
                                    .text_size(px(17.))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.state.dialog = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("erase-and-install")
                                    .h(px(44.))
                                    .px(px(22.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(rgb(DANGER))
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(WHITE))
                                    .map(|this| {
                                        if ready {
                                            this.cursor_pointer().hover(|s| s.bg(rgb(DANGER_HOVER))).on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.confirm_install();
                                                    cx.notify();
                                                },
                                            ))
                                        } else {
                                            this.opacity(0.4)
                                        }
                                    })
                                    .child("Erase and install"),
                            ),
                    ),
            );

        Some(
            div()
                .absolute()
                .top(px(TITLEBAR_H))
                .left(px(0.))
                .right(px(0.))
                .bottom(px(0.))
                .bg(rgba(0x05080CBB))
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(card)
                .into_any_element(),
        )
    }

    pub(crate) fn confirm_install(&mut self) {
        let Some(dialog) = self.state.dialog.take() else { return };
        if self.state.demo {
            return;
        }
        let Some(plan) = self.state.install_plan(&dialog) else { return };
        let steps = if plan.apps.is_empty() { 6 } else { 7 };
        if let Some(m) = self.state.machines.iter_mut().find(|m| m.conn == dialog.conn) {
            m.install = Some(InstallState { step: 0, steps, label: "Starting".into(), percent: None, done: None });
        }
        self.send(Command::Install { conn: dialog.conn, plan });
    }
}

fn section(title: &'static str) -> Div {
    div()
        .mt(px(24.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(MUTED)).child(title))
}

fn radio(selected: bool) -> Div {
    let ring = div().flex_none().size(px(22.)).rounded_full().border_2().flex().items_center().justify_center();
    if selected {
        ring.border_color(rgb(SELECT_BORDER)).child(div().size(px(10.)).rounded_full().bg(rgb(SELECT_BORDER)))
    } else {
        ring.border_color(rgb(0x5A6478))
    }
}

/// Install progress shown on a PC card instead of its buttons.
pub fn install_progress(m: &Machine, install: &InstallState) -> Div {
    match &install.done {
        Some((true, message)) => div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(GREEN_TEXT))
                    .child(icon("icons/circle-check.svg", 20., GREEN))
                    .child(if m.online { "Windows installed" } else { "Windows installed · restarted" }),
            )
            .child(div().text_size(px(14.)).text_color(rgb(MUTED)).child(message.clone())),
        Some((false, message)) => div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(RED_TEXT))
                    .child(icon("icons/circle-alert.svg", 20., RED))
                    .child("Install failed"),
            )
            .child(div().text_size(px(14.)).text_color(rgb(RED_TEXT)).child(message.clone())),
        None => {
            let fraction = install.percent.map(|p| p / 100.0).unwrap_or(0.0).clamp(0.0, 1.0);
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(MUTED)).child(
                    if install.steps > 0 { format!("INSTALLING · STEP {} OF {}", install.step, install.steps) } else { "INSTALLING".into() },
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(15.)).child(install.label.clone()))
                        .when_some(install.percent, |this, p| {
                            this.child(div().flex_none().text_size(px(15.)).font_weight(FontWeight::BOLD).child(format!("{p:.0}%")))
                        }),
                )
                .child(
                    div()
                        .h(px(8.))
                        .rounded_full()
                        .bg(rgb(TRACK))
                        .child(div().h_full().rounded_full().bg(accent()).w(relative(fraction))),
                )
        }
    }
}