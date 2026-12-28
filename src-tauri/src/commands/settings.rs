use crate::{
    desktop,
    state::{Managed, worker},
    tray,
};
use tauri::{AppHandle, State};
use velt_core::{
    Error, Result,
    config::{Appearance, Profile, SearchProvider, Secret, SettingsView, TextSize},
    locale::Language,
    provider::CatalogModel,
};

#[tauri::command]
pub(crate) async fn save_profile(
    app: State<'_, Managed>,
    profile: Profile,
    key: Option<String>,
    session_only: bool,
    clear_key: bool,
    session_key_source: Option<String>,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || {
        if let Some(source) = session_key_source {
            if key.is_some() || clear_key || !session_only {
                return Err(Error::message("error.connection_changed"));
            }
            return app.config.add_model_with_session_key(profile, &source);
        }
        app.config
            .save_profile(profile, key.map(Secret::new), session_only, clear_key)
    })
    .await
}

#[tauri::command]
pub(crate) async fn remove_profile(app: State<'_, Managed>, id: String) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.remove_profile(&id)).await
}

#[tauri::command]
pub(crate) async fn save_search_key(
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
pub(crate) async fn test_connection(app: State<'_, Managed>, id: String) -> Result<()> {
    app.inner().test_connection(id).await
}

#[tauri::command]
pub(crate) async fn test_connection_draft(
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
pub(crate) async fn list_models(
    app: State<'_, Managed>,
    profile: Profile,
    key: Option<String>,
    clear_key: bool,
) -> Result<Vec<CatalogModel>> {
    app.inner()
        .list_models(profile, key.map(Secret::new), clear_key)
        .await
}

#[tauri::command]
pub(crate) async fn set_shortcut(
    app: State<'_, Managed>,
    handle: AppHandle,
    shortcut: String,
) -> Result<()> {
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
pub(crate) async fn set_language(
    handle: AppHandle,
    app: State<'_, Managed>,
    language: Language,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let settings = worker(move || app.config.set_language(language)).await?;
    tray::sync_tray_menu(&handle);
    Ok(settings)
}

#[tauri::command]
pub(crate) async fn set_follow_ups(app: State<'_, Managed>, enabled: bool) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_follow_ups(enabled)).await
}

#[tauri::command]
pub(crate) async fn set_notify_when_hidden(
    app: State<'_, Managed>,
    enabled: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_notify_when_hidden(enabled)).await
}

#[tauri::command]
pub(crate) async fn set_hold_answer_start(
    app: State<'_, Managed>,
    enabled: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_hold_answer_start(enabled)).await
}

#[tauri::command]
pub(crate) async fn set_always_on_top(
    handle: AppHandle,
    app: State<'_, Managed>,
    enabled: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let settings = worker(move || app.config.set_always_on_top(enabled)).await?;
    desktop::set_always_on_top(&handle, enabled);
    Ok(settings)
}

/// The panel applies this itself: only it knows whether something is typed or in progress.
#[tauri::command]
pub(crate) async fn set_hide_on_blur(
    app: State<'_, Managed>,
    enabled: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_hide_on_blur(enabled)).await
}

#[tauri::command]
pub(crate) async fn set_appearance(
    app: State<'_, Managed>,
    appearance: Appearance,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_appearance(appearance)).await
}

#[tauri::command]
pub(crate) async fn set_text_size(app: State<'_, Managed>, size: TextSize) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_text_size(size)).await
}
