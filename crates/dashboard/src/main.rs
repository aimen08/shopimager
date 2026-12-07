//! ShopImager: the window on the store PC. It runs the network-boot server in the background and shows every
//! client PC that boots from the network.
//!
//!   shopimager.exe [--ip <store PC address>] [--demo] [--page dashboard|activity|images|settings] [--size 1536x1024]

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod clock;
mod demo;
mod netinfo;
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
use server::{Command, Event, Level};
use state::{BOOTING_EXPIRY, Page, State, WindowsImage};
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
                    let open = this.update(cx, |dashboard, cx| {
                        dashboard.state.boot_files = Some(files);
                        dashboard.state.windows_image = image;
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
        div()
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
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut ip_arg, mut demo, mut window_size, mut page) = (None, false, (1440.0f32, 900.0f32), Page::Dashboard);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ip" => ip_arg = args.next(),
            "--demo" => demo = true,
            "--page" => {
                page = match args.next().as_deref() {
                    Some("activity") => Page::Activity,
                    Some("images") => Page::Images,
                    Some("settings") => Page::Settings,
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
    let server = if demo {
        demo::populate(&mut state);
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