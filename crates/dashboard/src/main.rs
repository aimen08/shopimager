//! ShopImager: the window on the store PC. It runs the network-boot server in the background and shows every
//! client PC that boots from the network.
//!
//!   shopimager.exe [--ip <store PC address>] [--demo [--dialog]] [--page dashboard|apps|activity|images|settings]
//!                  [--size 1536x1024]

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps_ui;
mod assets;
mod clock;
mod demo;
mod install_ui;
mod netinfo;
mod setup;
mod setup_ui;
mod state;
mod theme;
mod ui;

use std::borrow::Cow;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, Application, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px,
    relative, rgb, size,
};
use server::apps::CachedApp;
use server::images::WindowsImage;
use server::{Command, Event, Level};
use state::{BOOTING_EXPIRY, Download, Page, State};
use theme::{BG, TEXT};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

pub struct Dashboard {
    pub(crate) state: State,
    commands: Option<UnboundedSender<Command>>,
}

impl Dashboard {
    fn new(server: Option<Result<server::Handle, String>>, state: State, cx: &mut Context<Self>) -> Self {
        let mut state = state;
        let commands = match server {
            Some(Ok(server::Handle { commands, events })) => {
                Self::listen(events, cx);
                Some(commands)
            }
            Some(Err(error)) => {
                state.startup_error = Some(error);
                None
            }
            None => None,
        };
        if !state.demo {
            let data_dir = state.data_dir.clone();
            // Notice when the build scripts finish while the window is open.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let files = server::paths::check_boot_files(&data_dir.join("tftp"));
                    let image = WindowsImage::load(&data_dir);
                    let tools = setup::tools_ready(&data_dir);
                    let open = this.update(cx, |dashboard, cx| {
                        dashboard.state.boot_files = Some(files);
                        dashboard.state.windows_image = image;
                        dashboard.state.setup.tools_ready = tools;
                        dashboard.state.booting.retain(|b| b.since.elapsed() < BOOTING_EXPIRY);
                        cx.notify();
                    });
                    if open.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        Self { state, commands }
    }

    fn listen(mut events: UnboundedReceiver<Event>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let open = this.update(cx, |dashboard, cx| {
                    dashboard.state.apply(event);
                    // Apply whatever else arrived too: one repaint per burst.
                    while let Ok(next) = events.try_recv() {
                        dashboard.state.apply(next);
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

    /// Downloads the selected apps that aren't cached yet, one after another, on a background thread.
    pub(crate) fn start_downloads(&mut self, cx: &mut Context<Self>) {
        let apps = &mut self.state.apps;
        if self.state.demo || apps.downloading() {
            return;
        }
        let queue: Vec<_> = apps.missing().iter().filter_map(|id| apps.app(id).cloned()).collect();
        for app in &queue {
            apps.downloads.insert(app.id.clone(), Download::Queued);
        }
        let store = apps.store.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, Download, Option<CachedApp>)>();
        std::thread::spawn(move || {
            for app in queue {
                let _ = tx.send((app.id.clone(), Download::Running(None), None));
                let mut last = std::time::Instant::now();
                let progress_tx = tx.clone();
                let id = app.id.clone();
                let result = store.download(&app, |percent| {
                    if last.elapsed() > Duration::from_millis(300) {
                        last = std::time::Instant::now();
                        let _ = progress_tx.send((id.clone(), Download::Running(percent), None));
                    }
                });
                let _ = match result {
                    Ok(cached) => tx.send((app.id, Download::Running(Some(100.0)), Some(cached))),
                    Err(e) => tx.send((app.id, Download::Failed(format!("{e:#}")), None)),
                };
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some((id, download, cached)) = rx.recv().await {
                let open = this.update(cx, |dashboard, cx| {
                    let name = dashboard.state.apps.app(&id).map(|a| a.name.clone()).unwrap_or_else(|| id.clone());
                    match cached {
                        Some(cached) => {
                            dashboard.state.push_log(Level::Info, format!("Downloaded {name} {}", cached.version));
                            dashboard.state.apps.downloads.remove(&id);
                            dashboard.state.apps.cached.insert(id, cached);
                        }
                        None => {
                            if let Download::Failed(error) = &download {
                                dashboard.state.push_log(Level::Error, format!("Couldn't download {name}: {error}"));
                            }
                            dashboard.state.apps.downloads.insert(id, download);
                        }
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

    pub(crate) fn send(&mut self, command: Command) {
        if self.state.demo {
            return;
        }
        match &self.commands {
            Some(commands) if commands.send(command).is_ok() => {}
            _ => self.state.push_log(Level::Error, "The background server isn't running.".into()),
        }
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_activity = self.state.page == Page::Dashboard;
        let overlay = self.render_install_overlay(cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .line_height(relative(1.25))
            .child(self.render_titlebar(window))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .child(self.render_sidebar(cx))
                    .child(self.render_page(window, cx))
                    .when(show_activity, |this| this.child(self.render_activity_panel())),
            )
            .children(overlay)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut ip_arg, mut demo, mut window_size, mut page) = (None, false, (1440.0f32, 900.0f32), Page::Dashboard);
    let mut demo_dialog = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ip" => ip_arg = args.next(),
            "--demo" => demo = true,
            "--dialog" => demo_dialog = true,
            "--page" => {
                page = match args.next().as_deref() {
                    Some("activity") => Page::Activity,
                    Some("apps") => Page::Apps,
                    Some("images") => Page::Images,
                    Some("settings") => Page::Settings,
                    Some("setup") => Page::Setup,
                    _ => Page::Dashboard,
                }
            }
            "--size" => {
                if let Some((w, h)) = args.next().as_deref().and_then(|s| s.split_once('x')) {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        window_size = (w, h);
                    }
                }
            }
            _ => {}
        }
    }

    let data_dir = server::paths::find_data_dir();
    let mut state = State::new(data_dir.clone(), demo);
    state.page = page;
    // First run: open on Setup until the boot server has what it needs.
    if !demo && page == Page::Dashboard && (!state.setup.tools_ready || !server::paths::check_boot_files(&data_dir.join("tftp")).ready()) {
        state.page = Page::Setup;
    }
    let server = if demo {
        demo::populate(&mut state);
        if demo_dialog {
            state.open_install(2);
        }
        None
    } else {
        let bind_ip = match ip_arg {
            Some(text) => text.parse::<Ipv4Addr>().map_err(|e| format!("--ip {text}: {e}")),
            None => server::detect_lan_ip().map_err(|e| e.to_string()),
        };
        Some(bind_ip.map(|bind_ip| server::start(server::Config { bind_ip, data_dir: PathBuf::from(&data_dir) })))
    };

    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        let fonts = assets::FONTS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect();
        if let Err(e) = cx.text_system().add_fonts(fonts) {
            eprintln!("couldn't load the Inter font: {e}");
        }
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(window_size.0), px(window_size.1)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("ShopImager".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(1100.), px(720.))),
                ..Default::default()
            },
            |_, cx| cx.new(|cx| Dashboard::new(server, state, cx)),
        )
        .expect("failed to open the ShopImager window");
        cx.activate(true);
    });
}