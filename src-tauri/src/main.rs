mod audio;
mod audio_io;
mod desktop;
mod updater;
mod vault;

use audio::AudioService;
use desktop::{Desktop, ShortcutStatus};
use updater::{TrayUpdateState, UpdaterService};
use velt_core::{
    Error, Result,
    attachments::{self, MAX_ATTACHMENTS, MAX_IMPORT_BYTES},
    audio::{
        AudioDevices, AudioSettings, DictationMode, DictationResult, FishTtsModel,
        VoiceCatalogPage, VoiceInputMode, VoiceSnapshot,
    },
    config::{Config, Profile, SearchProvider, Secret, SettingsView},
    locale::{Language, Message},
    provider::CatalogModel,
    session::{Ask, Assistant, Snapshot},
    skills::{self, SkillFile, SkillSummary, Skills},
    update::UpdateSnapshot,
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::{
    AppHandle, Emitter, Manager, State, WindowEvent,
    ipc::{Channel, InvokeBody, Request, Response},
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use vault::NativeVault;

type Managed = Arc<Assistant>;
type ManagedUpdater = Arc<UpdaterService>;
type ManagedAudio = Arc<AudioService>;
#[derive(Serialize)]
struct Bootstrap {
    session: Snapshot,
    settings: SettingsView,
    skills: Vec<SkillSummary>,
    shortcut: ShortcutStatus,
    update: UpdateSnapshot,
    voice: VoiceSnapshot,
}

async fn worker<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|_| Error::message("error.worker"))?
}

#[tauri::command]
async fn bootstrap(
    handle: AppHandle,
    app: State<'_, Managed>,
    updater: State<'_, ManagedUpdater>,
    audio: State<'_, ManagedAudio>,
) -> Result<Bootstrap> {
    let app = app.inner().clone();
    let updater = updater.inner().clone();
    let audio = audio.inner().clone();
    worker(move || {
        let settings = app.config.view();
        Ok(Bootstrap {
            session: app.snapshot(),
            skills: app.skills.list(&settings.disabled_skills),
            settings,
            shortcut: desktop::status(&handle),
            update: updater.snapshot(),
            voice: audio.snapshot(),
        })
    })
    .await
}

#[tauri::command]
async fn save_profile(
    app: State<'_, Managed>,
    profile: Profile,
    key: Option<String>,
    session_only: bool,
    clear_key: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || {
        app.config
            .save_profile(profile, key.map(Secret::new), session_only, clear_key)
    })
    .await
}

#[tauri::command]
async fn select_profile(app: State<'_, Managed>, id: String) -> Result<()> {
    let app = app.inner().clone();
    worker(move || app.config.select_profile(&id)).await
}

#[tauri::command]
async fn remove_profile(app: State<'_, Managed>, id: String) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.remove_profile(&id)).await
}

#[tauri::command]
async fn save_search_key(
    app: State<'_, Managed>,
    provider: SearchProvider,
    key: Option<String>,
    session_only: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || {
        app.config
            .save_search_key(provider, key.map(Secret::new), session_only)
    })
    .await
}

#[tauri::command]
async fn test_connection(app: State<'_, Managed>, id: String) -> Result<()> {
    app.inner().test_connection(id).await
}

#[tauri::command]
async fn test_connection_draft(
    app: State<'_, Managed>,
    profile: Profile,
    key: Option<String>,
    clear_key: bool,
) -> Result<()> {
    app.inner()
        .test_connection_draft(profile, key.map(Secret::new), clear_key)
        .await
}

#[tauri::command]
async fn list_models(
    app: State<'_, Managed>,
    profile: Profile,
    key: Option<String>,
    clear_key: bool,
) -> Result<Vec<CatalogModel>> {
    Ok(app
        .inner()
        .list_models(profile, key.map(Secret::new), clear_key)
        .await)
}

#[tauri::command]
async fn set_shortcut(app: State<'_, Managed>, handle: AppHandle, shortcut: String) -> Result<()> {
    if shortcut.len() > 64
        || shortcut
            .parse::<tauri_plugin_global_shortcut::Shortcut>()
            .is_err()
    {
        return Err(Error::message("error.shortcut"));
    }
    let app = app.inner().clone();
    let requested = shortcut.clone();
    worker(move || app.config.set_shortcut(requested)).await?;
    desktop::bind(&handle, shortcut);
    Ok(())
}

#[tauri::command]
async fn set_language(
    handle: AppHandle,
    app: State<'_, Managed>,
    language: Language,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let settings = worker(move || app.config.set_language(language)).await?;
    sync_tray_menu(&handle);
    Ok(settings)
}

#[tauri::command]
fn get_update_state(updater: State<'_, ManagedUpdater>) -> UpdateSnapshot {
    updater.snapshot()
}

#[tauri::command]
async fn check_for_updates(
    handle: AppHandle,
    updater: State<'_, ManagedUpdater>,
) -> Result<UpdateSnapshot> {
    Ok(updater.inner().check(&handle, true).await)
}

#[tauri::command]
async fn set_auto_update_check(
    app: State<'_, Managed>,
    enabled: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_auto_update_check(enabled)).await
}

#[tauri::command]
async fn skip_update_version(
    handle: AppHandle,
    app: State<'_, Managed>,
    updater: State<'_, ManagedUpdater>,
    version: Option<String>,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let settings = worker(move || app.config.set_skipped_version(version)).await?;
    updater.sync_skipped(&handle);
    Ok(settings)
}

#[tauri::command]
async fn install_update(
    handle: AppHandle,
    updater: State<'_, ManagedUpdater>,
) -> Result<UpdateSnapshot> {
    updater.inner().install(&handle).await
}

#[tauri::command]
fn cancel_update_download(updater: State<'_, ManagedUpdater>) -> UpdateSnapshot {
    updater.cancel_download()
}

#[tauri::command]
fn restart_for_update(handle: AppHandle, updater: State<'_, ManagedUpdater>) -> Result<()> {
    updater.restart(&handle)
}

#[tauri::command]
fn open_release_page(handle: AppHandle, updater: State<'_, ManagedUpdater>) -> Result<()> {
    updater.open_release_page(&handle)
}

#[tauri::command]
fn draft(app: State<'_, Managed>, text: String) {
    app.save_draft(text);
}

#[tauri::command]
fn get_session(app: State<'_, Managed>) -> Snapshot {
    app.snapshot()
}

#[tauri::command]
async fn ask(app: State<'_, Managed>, input: Ask) -> Result<Snapshot> {
    app.inner().ask(input).await
}

#[tauri::command]
async fn retry(app: State<'_, Managed>, without_search: bool) -> Result<Snapshot> {
    app.inner().retry(without_search).await
}

#[tauri::command]
fn stop(app: State<'_, Managed>) -> Snapshot {
    app.stop()
}

#[tauri::command]
fn new_chat(handle: AppHandle, app: State<'_, Managed>, audio: State<'_, ManagedAudio>) -> Snapshot {
    audio.on_new_chat(&handle);
    app.new_chat()
}

#[tauri::command]
fn hide_panel(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    window: tauri::WebviewWindow,
) -> Result<()> {
    audio.on_panel_hidden(&handle);
    window
        .hide()
        .map_err(|_| Error::message("error.panel_hide"))
}

#[tauri::command]
fn quit(handle: AppHandle, audio: State<'_, ManagedAudio>) {
    audio.shutdown(&handle);
    handle.exit(0);
}

#[tauri::command]
async fn save_audio_settings(
    app: State<'_, Managed>,
    audio: State<'_, ManagedAudio>,
    settings: AudioSettings,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let audio = audio.inner().clone();
    worker(move || {
        let view = app.config.save_audio_settings(settings)?;
        audio.sync_settings(&view.audio);
        Ok(view)
    })
    .await
}

#[tauri::command]
async fn save_fish_audio_key(
    app: State<'_, Managed>,
    key: Option<String>,
    session_only: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || {
        app.config
            .save_fish_audio_key(key.map(Secret::new), session_only)
    })
    .await
}

#[tauri::command]
async fn test_fish_audio_key(
    audio: State<'_, ManagedAudio>,
    key: Option<String>,
    clear_key: bool,
) -> Result<()> {
    audio.inner().test_key(key, clear_key).await
}

#[tauri::command]
async fn list_audio_devices(audio: State<'_, ManagedAudio>) -> Result<AudioDevices> {
    let audio = audio.inner().clone();
    worker(move || audio.list_devices()).await
}

#[tauri::command]
async fn list_fish_voices(
    audio: State<'_, ManagedAudio>,
    query: String,
    language: Option<String>,
    self_only: bool,
    licensed_only: bool,
    page: u32,
) -> Result<VoiceCatalogPage> {
    audio
        .inner()
        .list_voices(query, language, self_only, licensed_only, page)
        .await
}

#[tauri::command]
async fn preview_voice(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    model: FishTtsModel,
    voice_id: String,
    speed: f32,
) -> Result<()> {
    audio
        .inner()
        .preview_voice(&handle, model, voice_id, speed)
        .await
}

#[tauri::command]
async fn start_mic_test(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    device: Option<String>,
    on_level: Channel<Response>,
) -> Result<bool> {
    let audio = audio.inner().clone();
    worker(move || audio.start_mic_test(&handle, device, on_level)).await
}

#[tauri::command]
fn stop_mic_test(handle: AppHandle, audio: State<'_, ManagedAudio>) {
    audio.inner().stop_mic_test(&handle);
}

#[tauri::command]
async fn start_dictation(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    on_level: Channel<Response>,
    mode: Option<DictationMode>,
) -> Result<VoiceSnapshot> {
    let audio = audio.inner().clone();
    worker(move || audio.start_dictation(&handle, on_level, mode)).await
}

#[tauri::command]
async fn stop_dictation(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    cancel: bool,
    post_roll_ms: Option<u32>,
    silent: Option<bool>,
) -> Result<DictationResult> {
    audio
        .inner()
        .stop_dictation(&handle, cancel, post_roll_ms, silent)
        .await
}

#[tauri::command]
async fn speak_turn(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    turn_id: String,
    on_level: Channel<Response>,
) -> Result<VoiceSnapshot> {
    audio.inner().speak_turn(&handle, turn_id, on_level).await
}

#[tauri::command]
fn toggle_speech_pause(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().toggle_speech_pause(&handle)
}

#[tauri::command]
fn stop_speech(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().stop_speech(&handle)
}

#[tauri::command]
async fn start_voice_call(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    profile_id: String,
    on_level: Channel<Response>,
) -> Result<VoiceSnapshot> {
    audio
        .inner()
        .start_voice_call(&handle, profile_id, on_level)
        .await
}

#[tauri::command]
fn stop_voice_call(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().stop_voice_call(&handle)
}

#[tauri::command]
fn set_voice_mute(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    muted: bool,
) -> VoiceSnapshot {
    audio.inner().set_voice_mute(&handle, muted)
}

#[tauri::command]
fn set_call_input_mode(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    mode: VoiceInputMode,
) -> VoiceSnapshot {
    audio.inner().set_call_input_mode(&handle, mode)
}

#[tauri::command]
fn voice_ptt_press(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().voice_ptt_press(&handle)
}

#[tauri::command]
fn voice_ptt_release(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().voice_ptt_release(&handle)
}

#[tauri::command]
fn interrupt_voice(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().interrupt_voice(&handle)
}

#[tauri::command]
async fn attach_file(handle: AppHandle, app: State<'_, Managed>) -> Result<Snapshot> {
    let app = app.inner().clone();
    worker(move || {
        let language = app.config.language();
        let selected = handle
            .dialog()
            .file()
            .set_title(language.text("native.attach_title"))
            .add_filter(
                language.text("native.attach_filter"),
                &[
                    "png", "jpg", "jpeg", "webp", "txt", "md", "rs", "json", "log",
                ],
            )
            .add_filter(language.text("native.all_files"), &["*"])
            .blocking_pick_file();
        let Some(path) = selected else {
            return Ok(app.snapshot());
        };
        let path = path
            .into_path()
            .map_err(|_| Error::message("error.local_file"))?;
        app.add_attachment(attachments::from_file(&path)?)
    })
    .await
}

#[tauri::command]
async fn attach_image(request: Request<'_>, app: State<'_, Managed>) -> Result<Snapshot> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(Error::message("error.image_body"));
    };
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(Error::message("error.source_image_size"));
    }
    let bytes = bytes.clone();
    let app = app.inner().clone();
    worker(move || {
        let name = app.config.language().text("native.screenshot");
        app.add_attachment(attachments::from_image(name, bytes)?)
    })
    .await
}

#[tauri::command]
async fn clipboard_image(handle: AppHandle, app: State<'_, Managed>) -> Result<Snapshot> {
    #[cfg(target_os = "linux")]
    if let Some(item) = desktop::read_clipboard_image(&handle).await {
        let app = app.inner().clone();
        return worker(move || {
            let name = app.config.language().text("native.screenshot");
            let attachment = match item {
                desktop::ClipboardImage::Encoded(bytes) => attachments::from_image(name, bytes)?,
                desktop::ClipboardImage::File(path) => attachments::from_image_file(&path)?,
            };
            app.add_attachment(attachment)
        })
        .await;
    }
    let app = app.inner().clone();
    worker(move || {
        let image = handle
            .clipboard()
            .read_image()
            .map_err(|_| Error::message("error.clipboard_image"))?;
        let mut attachment =
            attachments::from_rgba(image.width(), image.height(), image.rgba().to_vec())?;
        attachment.name = app.config.language().text("native.screenshot").to_owned();
        app.add_attachment(attachment)
    })
    .await
}

#[tauri::command]
async fn clipboard_text(handle: AppHandle, app: State<'_, Managed>) -> Result<Snapshot> {
    #[cfg(target_os = "linux")]
    if let Some(text) = desktop::read_clipboard_text(&handle).await {
        let app = app.inner().clone();
        return worker(move || {
            let name = app.config.language().text("native.clipboard_text");
            app.add_attachment(attachments::from_text(name, text)?)
        })
        .await;
    }
    let app = app.inner().clone();
    worker(move || {
        let text = handle
            .clipboard()
            .read_text()
            .map_err(|_| Error::message("error.clipboard_text"))?;
        let name = app.config.language().text("native.clipboard_text");
        app.add_attachment(attachments::from_text(name, text)?)
    })
    .await
}

#[tauri::command]
fn remove_attachment(app: State<'_, Managed>, id: String) -> Snapshot {
    app.remove_attachment(&id)
}

#[tauri::command]
async fn attach_paths(app: State<'_, Managed>, paths: Vec<String>) -> Result<Snapshot> {
    if paths.is_empty() {
        return Ok(app.snapshot());
    }
    if paths.len() > MAX_ATTACHMENTS {
        return Err(Error::message("error.attachment_limit"));
    }
    let app = app.inner().clone();
    worker(move || {
        let mut items = Vec::with_capacity(paths.len());
        for raw in &paths {
            items.push(attachments::from_file(Path::new(raw))?);
        }
        app.add_attachments(items)
    })
    .await
}

#[tauri::command]
fn get_attachment_image(app: State<'_, Managed>, id: String) -> Result<Response> {
    let (bytes, _) = app.attachment_image(&id)?;
    Ok(Response::new(bytes))
}

#[tauri::command]
async fn copy_text(handle: AppHandle, value: String) -> Result<()> {
    if value.len() > 256 * 1024 {
        return Err(Error::message("error.copy_size"));
    }
    worker(move || {
        handle
            .clipboard()
            .write_text(value)
            .map_err(|_| Error::message("error.clipboard_write"))
    })
    .await
}

#[tauri::command]
fn open_citation(
    handle: AppHandle,
    app: State<'_, Managed>,
    turn_id: String,
    id: String,
) -> Result<()> {
    let url = app.citation_url(&turn_id, &id)?;
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|_| Error::message("error.citation_open"))
}

#[tauri::command]
async fn read_skill(app: State<'_, Managed>, name: String) -> Result<SkillFile> {
    let app = app.inner().clone();
    worker(move || app.skills.read(&name, app.config.skill_enabled(&name))).await
}

#[tauri::command]
async fn save_skill(
    app: State<'_, Managed>,
    markdown: String,
    revision: Option<String>,
) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    worker(move || {
        app.skills.save(&markdown, revision.as_deref(), true)?;
        Ok(app.skills.list(&app.config.view().disabled_skills))
    })
    .await
}

#[tauri::command]
async fn toggle_skill(
    app: State<'_, Managed>,
    name: String,
    enabled: bool,
) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    worker(move || {
        app.skills.read(&name, enabled)?;
        app.config.set_skill_enabled(&name, enabled)?;
        Ok(app.skills.list(&app.config.view().disabled_skills))
    })
    .await
}

#[tauri::command]
async fn import_skill(handle: AppHandle, app: State<'_, Managed>) -> Result<Option<String>> {
    let app = app.inner().clone();
    worker(move || {
        let selected = handle
            .dialog()
            .file()
            .set_title(app.config.language().text("native.import_title"))
            .add_filter("Markdown", &["md"])
            .blocking_pick_file();
        selected
            .map(|path| {
                path.into_path()
                    .map_err(|_| Error::message("error.local_file"))
                    .and_then(|path| skills::load_import(&path))
            })
            .transpose()
    })
    .await
}

#[tauri::command]
async fn skill_reference(
    handle: AppHandle,
    app: State<'_, Managed>,
    name: String,
) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    worker(move || {
        let selected = handle
            .dialog()
            .file()
            .set_title(app.config.language().text("native.reference_title"))
            .add_filter("Markdown", &["md"])
            .blocking_pick_file();
        if let Some(path) = selected {
            app.skills.add_reference(
                &name,
                &path
                    .into_path()
                    .map_err(|_| Error::message("error.local_file"))?,
            )?;
        }
        Ok(app.skills.list(&app.config.view().disabled_skills))
    })
    .await
}

#[tauri::command]
async fn export_skill(handle: AppHandle, app: State<'_, Managed>, name: String) -> Result<()> {
    let app = app.inner().clone();
    worker(move || {
        let selected = handle
            .dialog()
            .file()
            .set_title(app.config.language().text("native.export_title"))
            .blocking_pick_folder();
        if let Some(path) = selected {
            let path = path
                .into_path()
                .map_err(|_| Error::message("error.local_folder"))?;
            app.skills.export(&name, &path)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn delete_skill(app: State<'_, Managed>, name: String) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    worker(move || {
        app.skills.delete(&name)?;
        app.config.remove_skill_state(&name)?;
        Ok(app.skills.list(&app.config.view().disabled_skills))
    })
    .await
}

#[tauri::command]
async fn remove_skill_reference(
    app: State<'_, Managed>,
    name: String,
    filename: String,
) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    worker(move || {
        app.skills.remove_reference(&name, &filename)?;
        Ok(app.skills.list(&app.config.view().disabled_skills))
    })
    .await
}

fn tray_menu(
    app: &AppHandle,
    language: Language,
    update_state: &TrayUpdateState,
    mic_active: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(
        app,
        "show",
        language.text("native.open"),
        true,
        None::<&str>,
    )?;
    let stop_mic = if mic_active {
        Some(MenuItem::with_id(
            app,
            "stop-mic",
            language.text("native.stop_mic"),
            true,
            None::<&str>,
        )?)
    } else {
        None
    };
    let update_item = match update_state {
        TrayUpdateState::None => None,
        TrayUpdateState::Available(version) => {
            let label = Message::new("native.update_available")
                .with("version", version)
                .render(language);
            Some(MenuItem::with_id(app, "update-view", label, true, None::<&str>)?)
        }
        TrayUpdateState::ReadyToRestart(version) => {
            let label = Message::new("native.update_restart")
                .with("version", version)
                .render(language);
            Some(MenuItem::with_id(app, "update-restart", label, true, None::<&str>)?)
        }
    };
    let quit = MenuItem::with_id(
        app,
        "quit",
        language.text("native.quit"),
        true,
        None::<&str>,
    )?;
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&open];
    if let Some(ref mic) = stop_mic {
        items.push(mic);
    }
    if let Some(ref upd) = update_item {
        items.push(upd);
    }
    items.push(&quit);
    Menu::with_items(app, &items)
}

pub(crate) fn sync_tray_menu(handle: &AppHandle) {
    let Some(tray) = handle.tray_by_id("velt") else {
        return;
    };
    let language = handle.state::<Managed>().config.language();
    let update_state = handle.state::<ManagedUpdater>().tray_state();
    let mic_active = handle.state::<ManagedAudio>().is_mic_active();
    if let Ok(menu) = tray_menu(handle, language, &update_state, mic_active) {
        let _ = tray.set_menu(Some(menu));
    }
    let tooltip = if mic_active {
        format!("Velt · {}", language.text("voice.state_listening"))
    } else {
        "Velt".to_owned()
    };
    let _ = tray.set_tooltip(Some(tooltip));
}

fn tray(app: &AppHandle, language: Language) -> tauri::Result<()> {
    let menu = tray_menu(app, language, &TrayUpdateState::None, false)?;
    let mut builder = TrayIconBuilder::with_id("velt")
        .menu(&menu)
        .tooltip("Velt")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => desktop::reveal(app, None),
            "stop-mic" => {
                app.state::<ManagedAudio>().shutdown(app);
                sync_tray_menu(app);
            }
            "update-view" => {
                desktop::reveal(app, None);
                let _ = app.emit_to("main", "open-settings-updates", ());
            }
            "update-restart" => {
                desktop::reveal(app, None);
                let _ = app.emit_to("main", "request-update-restart", ());
            }
            "quit" => {
                app.state::<ManagedAudio>().shutdown(app);
                app.exit(0);
            }
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn activation_token(args: &[String]) -> Option<String> {
    args.iter()
        .find_map(|arg| arg.strip_prefix("--activation-token="))
        .filter(|token| token.len() < 1024)
        .map(str::to_owned)
}

fn main() {
    let context = tauri::generate_context!();
    if std::env::args()
        .nth(1)
        .is_some_and(|arg| matches!(arg.as_str(), "--version" | "-V" | "version"))
    {
        println!("velt v{}", context.package_info().version);
        return;
    }

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            desktop::reveal(app, activation_token(&args));
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let config = Config::open(
                app.path().app_config_dir()?.join("settings.json"),
                Box::new(NativeVault),
            )?;
            let shortcut = config.view().shortcut;
            let language = config.language();
            let library: PathBuf = app.path().app_local_data_dir()?.join("skills");
            let events = handle.clone();
            let assistant = Arc::new(Assistant::new(config, Skills::new(library), move |event| {
                let _ = events.emit_to("main", "assistant-event", event);
            })?);
            let updater = UpdaterService::new(&handle, Arc::clone(&assistant));
            let audio = Arc::new(AudioService::new(Arc::clone(&assistant))?);
            app.manage(assistant);
            app.manage(Arc::clone(&updater));
            app.manage(audio);
            app.manage(Desktop::new(shortcut.clone()));
            if desktop::init(&handle).is_ok() {
                desktop::bind(&handle, shortcut);
            }
            let _ = tray(&handle, language);
            updater.start_background(handle.clone());
            let args: Vec<String> = std::env::args().collect();
            if !args.iter().any(|arg| arg == "--background") {
                desktop::reveal(
                    &handle,
                    activation_token(&args).or_else(|| std::env::var("XDG_ACTIVATION_TOKEN").ok()),
                );
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let handle = window.app_handle();
                handle.state::<ManagedAudio>().on_panel_hidden(handle);
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            save_profile,
            select_profile,
            remove_profile,
            save_search_key,
            test_connection,
            test_connection_draft,
            list_models,
            set_shortcut,
            set_language,
            get_update_state,
            check_for_updates,
            set_auto_update_check,
            skip_update_version,
            install_update,
            cancel_update_download,
            restart_for_update,
            open_release_page,
            draft,
            get_session,
            ask,
            retry,
            stop,
            new_chat,
            hide_panel,
            quit,
            save_audio_settings,
            save_fish_audio_key,
            test_fish_audio_key,
            list_audio_devices,
            list_fish_voices,
            preview_voice,
            start_mic_test,
            stop_mic_test,
            start_dictation,
            stop_dictation,
            speak_turn,
            toggle_speech_pause,
            stop_speech,
            start_voice_call,
            stop_voice_call,
            set_voice_mute,
            set_call_input_mode,
            voice_ptt_press,
            voice_ptt_release,
            interrupt_voice,
            attach_file,
            attach_image,
            attach_paths,
            get_attachment_image,
            clipboard_image,
            clipboard_text,
            remove_attachment,
            copy_text,
            open_citation,
            read_skill,
            save_skill,
            toggle_skill,
            import_skill,
            skill_reference,
            remove_skill_reference,
            delete_skill,
            export_skill
        ])
        .run(context);
    if let Err(error) = result {
        eprintln!("Velt could not start: {error}");
        std::process::exit(1);
    }
}
