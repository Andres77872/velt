#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod clipboard;
mod engine;
mod identity;
mod installation;
mod instance;
mod notifications;
mod panel;
mod portable;
mod right_ctrl;
mod shortcuts;
mod storage;
mod style;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(not(target_os = "linux"))]
#[path = "tray_native.rs"]
mod tray;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
use x11::X11 as WindowControl;
#[cfg(not(target_os = "linux"))]
mod window_control;
#[cfg(not(target_os = "linux"))]
use window_control::WindowControl;

use engine::Engine;
use gpui_kit::{prelude::*, *};
use instance::{Instance, Launch};
use panel::Panel;
use std::{borrow::Cow, rc::Rc};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(windows)]
    if args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--version" | "-V" | "version" | "--help" | "--font-license" | "-h"
        )
    }) {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    if let Err(error) = run(&args) {
        portable::report_startup_error(&format!("{error:#}"));
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> anyhow::Result<()> {
    let Some(mode) = Launch::parse(args)? else {
        return Ok(());
    };
    let portable = portable::configure(args)?;
    #[cfg(target_os = "linux")]
    if let Some(token) = args
        .iter()
        .find_map(|a| a.strip_prefix("--activation-token="))
        .filter(|s| !s.is_empty() && s.len() < 1024)
    {
        // GPUI consumes the environment token on startup. No threads have started yet.
        unsafe {
            std::env::set_var("XDG_ACTIVATION_TOKEN", token);
        }
    }
    let Some(instance) = Instance::start(mode, portable.as_deref())? else {
        return Ok(());
    };
    let (refresh, changes) = async_channel::bounded(1);
    let startup = Rc::new(std::cell::RefCell::new(None));
    let result = startup.clone();
    let restart = Rc::new(std::cell::Cell::new(None));
    let requested = restart.clone();
    #[cfg(windows)]
    {
        use windows::{Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID, core::HSTRING};
        let id = HSTRING::from(identity::app_id());
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(&id);
        }
    }
    let app = gpui_kit::application()
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(gpui_kit::assets::AllAssets);
    #[cfg(target_os = "macos")]
    {
        let reopen = instance.launch.clone();
        app.on_reopen(move |_| {
            let _ = reopen.try_send(Launch::Panel);
        });
    }
    app.run(move |cx| {
        gpui_kit::init(cx);
        // Desktop hotkeys and the native menu must be created on the
        // main thread once the operating system event loop is running.
        let engine = match Engine::open(portable.as_deref(), refresh, instance.launch.clone(), cx) {
            Ok(engine) => Rc::new(engine),
            Err(error) => {
                *result.borrow_mut() = Some(error);
                cx.quit();
                return;
            }
        };
        let shutdown = engine.clone();
        cx.on_app_quit(move |_| {
            shutdown.shutdown();
            async {}
        })
        .detach();
        if let Err(err) = cx.text_system().add_fonts(vec![
            // GPUI's Linux font matcher picks a face, not an axis of a variable font.
            Cow::Borrowed(include_bytes!("../fonts/geist-400.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/geist-500.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/geist-600.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/geist-mono-500.ttf")),
        ]) {
            eprintln!("Could not load Geist: {err}");
        }
        cx.spawn(async move |cx| {
            // Wayland can destroy the surface between activations. The assistant
            // and its Tokio runtime live outside both the window and its view.
            let mut current: Option<(AnyWindowHandle, WeakEntity<Panel>)> = None;
            while let Ok((mode, token)) = instance.requests.recv().await {
                if mode == Launch::StopMic {
                    engine.stop_audio();
                    continue;
                }
                if matches!(mode, Launch::Quit | Launch::Restart) {
                    if matches!(
                        engine.updates.snapshot().state,
                        velt_core::update::UpdateStatus::Installing { .. }
                    ) {
                        continue;
                    }
                    if mode == Launch::Restart {
                        let Ok(binary) = engine.updates.prepare_restart() else {
                            continue;
                        };
                        requested.set(Some(binary));
                    }
                    engine.shutdown();
                    cx.update(|cx| cx.quit());
                    break;
                }
                if let Some((handle, view)) = &current
                    && handle
                        .update(cx, |_, window, cx| {
                            let _ = view.update(cx, |panel, cx| {
                                panel.reveal(mode, token.as_deref(), window, cx)
                            });
                        })
                        .is_ok()
                {
                    continue;
                }
                let settings = engine.assistant.config.view();
                let quick = mode == Launch::Quick
                    && engine.audio.snapshot().mode == velt_core::audio::VoiceMode::Idle
                    && panel::can_compact(&settings, &engine.assistant.snapshot());
                let engine = engine.clone();
                let changes = changes.clone();
                let opening = cx.update(move |cx| {
                    let height = if quick {
                        panel::compact_height(&settings)
                    } else {
                        520.
                    };
                    // GPUI Kit 1.2 adds a 20 px client-side shadow on each side.
                    // Wayland needs the full buffer size before the first configure.
                    let wayland = cfg!(target_os = "linux")
                        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
                    let shadow = if wayland { 40. } else { 0. };
                    let bounds =
                        Bounds::centered(None, size(px(704. + shadow), px(height + shadow)), cx);
                    let opts = WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        app_id: Some(identity::app_id().into()),
                        titlebar: None,
                        window_background: WindowBackgroundAppearance::Transparent,
                        window_decorations: Some(WindowDecorations::Client),
                        window_min_size: Some(size(px(420.), px(panel::compact_height(&settings)))),
                        ..Default::default()
                    };
                    gpui_kit::open_window(opts, cx, move |window, cx| {
                        window.set_window_title(identity::title());
                        #[cfg(target_os = "linux")]
                        if let Some(token) = token {
                            window.on_next_frame(move |window, _| {
                                wayland::activate(window, token);
                            });
                        }
                        // X11 without a compositor has no client-side shadow.
                        let pad = gpui_kit::component::window_paddings(window);
                        let outer = size(
                            px(704.) + pad.left + pad.right,
                            px(height) + pad.top + pad.bottom,
                        );
                        if outer != bounds.size {
                            window.on_next_frame(move |window, _| window.resize(outer));
                        }
                        cx.new(|cx| Panel::new(engine, changes, quick, mode, window, cx))
                    })
                });
                match opening.await {
                    Ok((handle, view)) => current = Some((handle, view.downgrade())),
                    Err(err) => {
                        eprintln!("Could not open the GPUI window: {err:#}");
                        cx.update(|cx| cx.quit());
                        break;
                    }
                }
            }
            drop(instance);
        })
        .detach();
    });
    #[cfg(target_os = "linux")]
    if let Some(binary) = restart.take() {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new(binary);
        if args.iter().any(|s| s == "--portable") {
            command.arg("--portable");
        }
        return Err(command.exec().into());
    }
    startup.take().map_or(Ok(()), Err)
}
