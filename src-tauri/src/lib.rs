mod commands;
mod desktop;
mod notifications;
mod portable;
mod state;
mod tray;
mod updater;
mod voice;

use desktop::Desktop;
use std::{path::PathBuf, sync::Arc};
use tauri::{Emitter, Manager, WindowEvent};
use velt_core::{
    commands::{CommandUsageStore, Commands},
    config::Config,
    locale::Language,
    session::Assistant,
    skills::Skills,
};
use velt_desktop::{audio::AudioService, vault::NativeVault};

fn desktop_language() -> Language {
    sys_locale::get_locales()
        .find_map(
            |locale| match locale.split('-').next()?.to_ascii_lowercase().as_str() {
                "es" => Some(Language::Spanish),
                "en" => Some(Language::English),
                _ => None,
            },
        )
        .unwrap_or_default()
}

fn activation_token(args: &[String]) -> Option<String> {
    args.iter()
        .find_map(|arg| arg.strip_prefix("--activation-token="))
        .filter(|token| token.len() < 1024)
        .map(str::to_owned)
}

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    let mut context = tauri::generate_context!();
    if args
        .get(1)
        .is_some_and(|arg| matches!(arg.as_str(), "--version" | "-V" | "version"))
    {
        println!("velt v{}", context.package_info().version);
        return;
    }

    let portable_mode = match portable::configure(&mut context, &args) {
        Ok(enabled) => enabled,
        Err(message) => {
            portable::report_startup_error(&message);
            std::process::exit(1);
        }
    };

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let token = activation_token(&args);
            match desktop::Opening::from_launch_args(&args) {
                desktop::Opening::Quick => desktop::toggle_quick(app, token),
                opening => desktop::reveal(app, token, opening),
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            let config_dir = app.path().app_config_dir()?;
            let local_data_dir = app.path().app_local_data_dir()?;
            let config = Config::open_with_language(
                config_dir.join("settings.json"),
                Box::new(NativeVault),
                desktop_language(),
            )?;
            let settings = config.view();
            let shortcuts = desktop::Bindings::new(settings.shortcut, settings.call_shortcut);
            let opening = desktop::Opening::from_launch_args(&args);
            let show = !args.iter().skip(1).any(|arg| arg == "--background");
            let initial_call = show && opening == desktop::Opening::Call;
            let always_on_top = config.always_on_top();
            let language = config.language();
            let library: PathBuf = local_data_dir.join("skills");
            let prompt_commands = Commands::open(config_dir.join("commands.json"))?;
            let command_usage = CommandUsageStore::open(local_data_dir.join("command_usage.json"));
            let events = handle.clone();
            let notices = notifications::AnswerNotices::default();
            let assistant = Arc::new(Assistant::with_commands(
                config,
                Skills::new(library),
                prompt_commands,
                command_usage,
                move |event| {
                    notices.observe(&events, &event);
                    let _ = events.emit_to("main", "assistant-event", event);
                },
            )?);
            let updater = updater::service(&handle, Arc::clone(&assistant), portable_mode);
            let audio = Arc::new(AudioService::new(Arc::clone(&assistant))?);
            app.manage(assistant);
            app.manage(Arc::clone(&updater));
            app.manage(audio);
            app.manage(Desktop::new(&shortcuts, always_on_top, initial_call));
            notifications::init(&handle);
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_always_on_top(always_on_top);
                desktop::attach_window_hooks(&handle, &window);
            }
            if desktop::init(&handle).is_ok() {
                desktop::bind(&handle, shortcuts);
            }
            let _ = tray::init(&handle, language);
            updater.start_background(
                tauri::async_runtime::handle().inner(),
                updater::events(&handle),
            );
            #[cfg(feature = "spike")]
            desktop::spike::start(&handle);
            if show {
                desktop::reveal(
                    &handle,
                    activation_token(&args).or_else(|| std::env::var("XDG_ACTIVATION_TOKEN").ok()),
                    // A cold call travels in bootstrap after WebView subscriptions are ready.
                    if initial_call {
                        desktop::Opening::Panel
                    } else {
                        opening
                    },
                );
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                desktop::hide_window(window.app_handle());
            }
            WindowEvent::Focused(focused) => {
                if *focused {
                    notifications::dismiss(window.app_handle());
                }
                desktop::on_window_focus_changed(window.app_handle(), *focused);
            }
            WindowEvent::DragDrop(event) => {
                desktop::on_window_drag_drop(window.app_handle(), event);
            }
            WindowEvent::Moved(position) => {
                desktop::on_window_moved(window.app_handle(), *position);
            }
            WindowEvent::Resized(size) => {
                desktop::on_window_resized(window.app_handle(), *size);
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::announce_answer_ready,
            commands::settings::save_profile,
            commands::settings::remove_profile,
            commands::settings::save_search_key,
            commands::settings::test_connection,
            commands::settings::test_connection_draft,
            commands::settings::list_models,
            commands::settings::set_shortcut,
            commands::settings::set_language,
            commands::settings::set_follow_ups,
            commands::settings::set_notify_when_hidden,
            commands::settings::set_hold_answer_start,
            commands::settings::set_always_on_top,
            commands::settings::set_hide_on_blur,
            commands::settings::set_appearance,
            commands::settings::set_text_size,
            commands::updates::get_update_state,
            commands::updates::check_for_updates,
            commands::updates::set_auto_update_check,
            commands::updates::skip_update_version,
            commands::updates::install_update,
            commands::updates::cancel_update_download,
            commands::updates::restart_for_update,
            commands::updates::open_release_page,
            commands::chat::draft,
            commands::chat::get_session,
            commands::chat::ask,
            commands::chat::retry,
            commands::chat::regenerate,
            commands::chat::preview_exchange,
            commands::chat::export_exchange,
            commands::chat::stop,
            commands::chat::new_chat,
            commands::chat::previous_chat_mismatch,
            commands::chat::change_chat,
            commands::hide_panel,
            commands::quit,
            commands::audio::save_audio_settings,
            commands::audio::save_fish_audio_key,
            commands::audio::test_fish_audio_key,
            commands::audio::list_audio_devices,
            commands::audio::list_fish_voices,
            commands::audio::preview_voice,
            commands::audio::start_mic_test,
            commands::audio::stop_mic_test,
            commands::audio::start_dictation,
            commands::audio::stop_dictation,
            commands::audio::speak_turn,
            commands::audio::toggle_speech_pause,
            commands::audio::stop_speech,
            commands::audio::start_voice_call,
            commands::audio::stop_voice_call,
            commands::audio::set_voice_mute,
            commands::audio::set_call_input_mode,
            commands::audio::voice_ptt_press,
            commands::audio::voice_ptt_release,
            commands::audio::interrupt_voice,
            commands::attachments::attach_file,
            commands::attachments::attach_image,
            commands::attachments::attach_paths,
            commands::attachments::attach_text,
            commands::attachments::get_attachment_image,
            commands::attachments::clipboard_image,
            commands::attachments::clipboard_text,
            commands::attachments::clipboard_probe,
            commands::attachments::remove_attachment,
            commands::chat::copy_text,
            commands::chat::open_citation,
            commands::skills::read_skill,
            commands::skills::save_skill,
            commands::skills::toggle_skill,
            commands::skills::import_skill,
            commands::skills::skill_reference,
            commands::skills::remove_skill_reference,
            commands::skills::delete_skill,
            commands::skills::export_skill,
            commands::prompt_commands::list_commands,
            commands::prompt_commands::save_command,
            commands::prompt_commands::toggle_command,
            commands::prompt_commands::reset_command,
            commands::prompt_commands::delete_command,
            commands::prompt_commands::export_commands,
            commands::prompt_commands::import_commands
        ])
        .run(context);
    if let Err(error) = result {
        if portable::is_webview_runtime_missing(&error) {
            eprintln!("Velt could not start: {error}");
        } else {
            portable::report_startup_error(&error.to_string());
        }
        std::process::exit(1);
    }
}
