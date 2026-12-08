//! The Setup page: turn this PC into a network install station without leaving the app.

use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, ParentElement, PathPromptOptions, SharedString, Styled,
    div, prelude::*, px, rgb,
};
use protocol::format_bytes;
use server::Level;

use crate::Dashboard;
use crate::apps_ui::checkbox;
use crate::setup::{self, Step};
use crate::theme::*;
use crate::ui::{MAIN_PAD_L, page_header};

pub const EDITIONS: [&str; 2] = ["Windows 11 Home", "Windows 11 Pro"];

pub struct SetupState {
    pub tools_ready: bool,
    pub running: Option<(Step, Instant)>,
    pub lines: Vec<String>,
    /// Outcome of the last run of each step: Ok(summary) or Err(reason).
    pub last: std::collections::HashMap<Step, Result<String, String>>,
    pub iso: Option<PathBuf>,
    pub editions: Vec<&'static str>,
    pub updates: bool,
    /// Images built earlier that this data folder doesn't know about yet.
    pub found: Vec<(PathBuf, server::images::WindowsImage)>,
}

impl SetupState {
    pub fn load(data_dir: &std::path::Path) -> Self {
        Self {
            tools_ready: setup::tools_ready(data_dir),
            running: None,
            lines: Vec::new(),
            last: Default::default(),
            iso: newest_windows_iso(),
            editions: EDITIONS.to_vec(),
            updates: true,
            found: if server::images::WindowsImage::load(data_dir).is_none() { setup::existing_images() } else { Vec::new() },
        }
    }
}

/// The newest Windows ISO in Downloads, so the usual case needs no browsing.
fn newest_windows_iso() -> Option<PathBuf> {
    let downloads = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
    std::fs::read_dir(downloads)
        .ok()?
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.ends_with(".iso") && name.contains("win")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

impl Dashboard {
    pub(crate) fn setup_steps_left(&self) -> usize {
        let s = &self.state;
        [s.setup.tools_ready, s.boot_files.as_ref().is_some_and(|b| b.ready()), s.windows_image.is_some()]
            .iter()
            .filter(|done| !**done)
            .count()
    }

    pub(crate) fn run_step(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.state.demo || self.state.setup.running.is_some() {
            return;
        }
        let data = self.state.data_dir.display().to_string();
        let args: Vec<(&str, Option<String>)> = match step {
            Step::Tools => {
                let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
                vec![("DataDir", Some(data)), ("AppExe", Some(exe))]
            }
            Step::WinPe => {
                let agent = match setup::agent_path(&self.state.data_dir) {
                    Ok(path) => path,
                    Err(e) => {
                        self.state.setup.last.insert(step, Err(e.to_string()));
                        return;
                    }
                };
                let mut args = vec![("Elevated", None), ("DataDir", Some(data)), ("AgentExe", Some(agent.display().to_string()))];
                if let Some(ip) = self.state.ip {
                    args.push(("ServerIp", Some(ip.to_string())));
                }
                args
            }
            Step::Image => {
                let Some(iso) = self.state.setup.iso.clone() else { return };
                let mut args = vec![
                    ("Iso", Some(iso.display().to_string())),
                    ("Editions", Some(self.state.setup.editions.join(","))),
                    ("DataDir", Some(data)),
                    ("FromApp", None),
                ];
                if !self.state.setup.updates {
                    args.push(("SkipUpdates", None));
                }
                args
            }
        };
        let running = match setup::launch(step, &self.state.data_dir, &args) {
            Ok(running) => running,
            Err(reason) => {
                self.state.setup.last.insert(step, Err(reason));
                return;
            }
        };
        self.state.setup.running = Some((step, Instant::now()));
        self.state.setup.lines.clear();
        self.state.setup.last.remove(&step);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Vec<String>, Option<u32>)>();
        std::thread::spawn(move || {
            loop {
                let code = running.wait(1000);
                let _ = tx.send((setup::log_tail(&running.log, 8), code));
                if code.is_some() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some((lines, code)) = rx.recv().await {
                let open = this.update(cx, |dashboard, cx| {
                    dashboard.state.setup.lines = lines;
                    if let Some(code) = code {
                        dashboard.finish_step(step, code);
                    }
                    cx.notify();
                });
                if open.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn finish_step(&mut self, step: Step, code: u32) {
        let s = &mut self.state;
        s.setup.running = None;
        let ok = s.setup.lines.iter().rev().find(|l| l.contains(step.ok_marker())).cloned();
        let result = match ok {
            Some(line) if code == 0 => Ok(line),
            _ => Err(s
                .setup
                .lines
                .iter()
                .rev()
                .find(|l| l.contains("FAILED") || l.contains("Can't start"))
                .cloned()
                .unwrap_or_else(|| format!("Stopped with exit code {code}. See {}", step.log_path(&s.data_dir).display()))),
        };
        match &result {
            Ok(line) => s.push_log(Level::Info, line.clone()),
            Err(line) => s.push_log(Level::Error, line.clone()),
        }
        s.setup.last.insert(step, result);
        s.setup.tools_ready = setup::tools_ready(&s.data_dir);
        s.boot_files = Some(server::paths::check_boot_files(&s.data_dir.join("tftp")));
        s.windows_image = server::images::WindowsImage::load(&s.data_dir);
    }

    fn choose_iso(&mut self, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose the Windows 11 ISO".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await {
                let _ = this.update(cx, |dashboard, cx| {
                    if let Some(path) = paths.into_iter().next() {
                        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("iso")) {
                            dashboard.state.setup.iso = Some(path);
                        } else {
                            dashboard.state.setup.last.insert(Step::Image, Err("That isn't an .iso file.".into()));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn render_setup_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.state;
        let busy = s.setup.running.is_some();
        let winpe_ready = s.boot_files.as_ref().is_some_and(|b| b.ready());

        let tools = self.step_card(
            Step::Tools,
            1,
            "Microsoft deployment tools",
            "Installs the Windows ADK Deployment Tools and the WinPE add-on from Microsoft (with winget), and opens the firewall for ShopImager.",
            s.setup.tools_ready,
            if s.setup.tools_ready { "Installed".into() } else if setup::adk_installed() { "Firewall needed".into() } else { "Not installed".into() },
            if s.setup.tools_ready { "Run again" } else { "Install" },
            !busy,
            div(),
            cx,
        );
        let winpe = self.step_card(
            Step::WinPe,
            2,
            "Network-boot image (WinPE)",
            "What customer PCs boot from the network: Windows PE with the ShopImager agent inside. Build it again after updating ShopImager.",
            winpe_ready,
            match &s.boot_files {
                Some(files) if files.ready() => format!("Ready · {}", format_bytes(files.wim_bytes)),
                _ => "Not built".into(),
            },
            if winpe_ready { "Rebuild" } else { "Build" },
            !busy && s.setup.tools_ready,
            div().when(!s.setup.tools_ready, |this| this.child(note_line("Do step 1 first."))),
            cx,
        );

        let iso_text = s.setup.iso.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "No ISO chosen yet".into());
        let mut edition_chips = div().flex().gap(px(10.));
        for edition in EDITIONS {
            let on = s.setup.editions.contains(&edition);
            edition_chips = edition_chips.child(
                div()
                    .id(SharedString::from(format!("edition-{edition}")))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(40.))
                    .px(px(12.))
                    .rounded(px(9.))
                    .border_1()
                    .cursor_pointer()
                    .map(|this| if on { this.bg(rgb(SELECT_BG)).border_color(rgb(SELECT_BORDER)) } else { this.border_color(rgb(BORDER)) })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let editions = &mut this.state.setup.editions;
                        if let Some(i) = editions.iter().position(|e| *e == edition) {
                            if editions.len() > 1 {
                                editions.remove(i);
                            }
                        } else {
                            editions.push(edition);
                            editions.sort();
                        }
                        cx.notify();
                    }))
                    .child(checkbox(on, false).size(px(22.)))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(server::images::short_edition(edition).to_string())),
            );
        }
        let found = (s.windows_image.is_none()).then(|| s.setup.found.first().cloned()).flatten();
        let image_options = div()
            .mt(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .when_some(found, |this, (manifest, image)| {
                let folder = manifest.parent().map(|p| p.display().to_string()).unwrap_or_default();
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .p(px(12.))
                        .rounded(px(9.))
                        .bg(rgb(GREEN_BG))
                        .border_1()
                        .border_color(rgb(GREEN_BORDER))
                        .child(icon("icons/layers.svg", 20., GREEN))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(15.)).text_color(rgb(GREEN_TEXT)).child(format!(
                            "Found an image built earlier: {} ({}), {}, in {folder}",
                            image.short(),
                            image.built,
                            format_bytes(image.bytes)
                        )))
                        .child(primary_button("use-found-image", "Use it").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let data = this.state.data_dir.clone();
                            match setup::adopt_image(&data, &manifest) {
                                Ok(()) => {
                                    this.state.windows_image = server::images::WindowsImage::load(&data);
                                    this.state.setup.found.clear();
                                    this.state.setup.last.insert(Step::Image, Ok(format!("Using the image in {}", manifest.parent().map(|p| p.display().to_string()).unwrap_or_default())));
                                }
                                Err(e) => {
                                    this.state.setup.last.insert(Step::Image, Err(format!("Couldn't use that image: {e}")));
                                }
                            }
                            cx.notify();
                        }))),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon("icons/disc-3.svg", 20., ICON))
                    .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(15.)).text_color(if s.setup.iso.is_some() { rgb(TEXT2) } else { rgb(MUTED) }).child(iso_text))
                    .child(ghost_button("download-windows", "Download from Microsoft").on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.open_url(setup::WINDOWS_DOWNLOAD_PAGE);
                    })))
                    .child(ghost_button("choose-iso", "Choose ISO...").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.choose_iso(cx)))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(24.))
                    .child(edition_chips)
                    .child(
                        div()
                            .id("toggle-updates")
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.state.setup.updates = !this.state.setup.updates;
                                cx.notify();
                            }))
                            .child(checkbox(s.setup.updates, false).size(px(22.)))
                            .child(div().text_size(px(15.)).child("Merge the latest Windows update")),
                    ),
            )
            .child(note_line(
                "Microsoft's page: pick \"Windows 11 (multi-edition ISO for x64 devices)\" and your language. With the update merged, building takes one to two hours; ShopImager keeps working meanwhile.",
            ))
            .when(!s.setup.tools_ready, |this| this.child(note_line("Do step 1 first.")));
        let image = self.step_card(
            Step::Image,
            3,
            "Windows image",
            "The Windows that customer PCs get: the editions you sell from Microsoft's ISO, with the latest cumulative update merged in. Rebuild it monthly.",
            s.windows_image.is_some(),
            match &s.windows_image {
                Some(image) => image.short(),
                None => "Not built".into(),
            },
            if s.windows_image.is_some() { "Rebuild" } else { "Build image" },
            !busy && s.setup.tools_ready && s.setup.iso.is_some(),
            image_options,
            cx,
        );

        let left = self.setup_steps_left();
        div()
            .id("setup-page")
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .px(px(MAIN_PAD_L))
            .pt(px(27.))
            .pb(px(28.))
            .flex()
            .flex_col()
            .child(page_header("Setup", "Three steps turn this PC into a network install station. Each one asks for administrator rights."))
            .child(
                div()
                    .mt(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(15.))
                    .text_color(rgb(MUTED))
                    .child(icon("icons/folder-open.svg", 18., MUTED))
                    .child(format!("Data folder: {}", s.data_dir.display()))
                    .child(div().px(px(6.)).child("·"))
                    .child(if left == 0 {
                        div().text_color(rgb(GREEN_TEXT)).child("All set: boot a customer PC from the network")
                    } else {
                        div().text_color(rgb(AMBER)).child(format!("{left} step{} left", if left == 1 { "" } else { "s" }))
                    }),
            )
            .child(div().mt(px(22.)).flex().flex_col().gap(px(16.)).child(tools).child(winpe).child(image))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn step_card(
        &self,
        step: Step,
        number: u32,
        title: &'static str,
        description: &'static str,
        done: bool,
        status: String,
        action: &'static str,
        enabled: bool,
        extra: Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &self.state.setup;
        let running = s.running.filter(|(r, _)| *r == step);
        let badge = div().flex_none().size(px(40.)).rounded_full().flex().items_center().justify_center();
        let badge = if done {
            badge.bg(rgb(GREEN_BG)).border_1().border_color(rgb(GREEN_BORDER)).child(icon("icons/check.svg", 22., GREEN))
        } else {
            badge.bg(accent()).text_size(px(18.)).font_weight(FontWeight::BOLD).text_color(rgb(WHITE)).child(number.to_string())
        };
        let button = div()
            .id(SharedString::from(format!("run-{number}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(16.))
            .rounded(px(8.))
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .map(|this| {
                if running.is_some() {
                    this.bg(rgb(GHOST_BG)).border_1().border_color(rgb(GHOST_BORDER)).text_color(rgb(MUTED)).child(icon("icons/loader.svg", 18., AMBER)).child("Running...")
                } else if enabled {
                    let this = if done { this.bg(rgb(GHOST_BG)).border_1().border_color(rgb(GHOST_BORDER)).text_color(rgb(TEXT)) } else { this.bg(accent()).text_color(rgb(WHITE)) };
                    this.cursor_pointer()
                        .hover(|s| s.opacity(0.88))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.run_step(step, cx);
                            cx.notify();
                        }))
                        .child(icon("icons/shield-check.svg", 18., if done { TEXT } else { WHITE }))
                        .child(action)
                } else {
                    this.bg(rgb(GHOST_BG)).border_1().border_color(rgb(GHOST_BORDER)).text_color(rgb(SUBTLE)).child(action)
                }
            });
        let outcome = s.last.get(&step).cloned();

        panel()
            .p(px(22.))
            .flex()
            .gap(px(18.))
            .child(badge)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(title))
                            .child(status_pill(status, if done { Tone::Good } else { Tone::Muted })),
                    )
                    .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(description))
                    .child(extra)
                    .when_some(running, |this, (_, started)| {
                        let elapsed = started.elapsed().as_secs();
                        this.child(log_box(
                            format!("Running as administrator · {}:{:02}", elapsed / 60, elapsed % 60),
                            &s.lines,
                            AMBER,
                        ))
                    })
                    .when_some(outcome.filter(|_| running.is_none()), |this, outcome| match outcome {
                        Ok(line) => this.child(div().mt(px(6.)).flex().items_center().gap(px(8.)).text_size(px(15.)).text_color(rgb(GREEN_TEXT)).child(icon("icons/circle-check.svg", 18., GREEN)).child(line)),
                        Err(reason) => this.child(div().mt(px(6.)).flex().items_center().gap(px(8.)).text_size(px(15.)).text_color(rgb(RED_TEXT)).child(icon("icons/circle-alert.svg", 18., RED)).child(div().flex_1().min_w(px(0.)).child(reason))),
                    }),
            )
            .child(button)
            .into_any_element()
    }
}

fn note_line(text: &'static str) -> Div {
    div().text_size(px(14.)).text_color(rgb(MUTED)).child(text)
}

fn log_box(title: String, lines: &[String], dot_color: u32) -> Div {
    div()
        .mt(px(10.))
        .p(px(12.))
        .rounded(px(8.))
        .bg(rgb(0x0A0F17))
        .border_1()
        .border_color(rgb(LINE))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).text_color(rgb(MUTED)).child(dot(dot_color, 8.)).child(title))
        .children(lines.iter().map(|line| {
            div().font_family("Consolas").text_size(px(13.)).text_color(rgb(TEXT2)).truncate().child(line.clone())
        }))
        .when(lines.is_empty(), |this| this.child(div().font_family("Consolas").text_size(px(13.)).text_color(rgb(SUBTLE)).child("Waiting for the administrator prompt...")))
}