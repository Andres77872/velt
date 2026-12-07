use crate::state::{Managed, dialog_worker, worker};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use velt_core::{
    Error, Result,
    skills::{self, SkillFile, SkillSummary},
};

#[tauri::command]
pub(crate) async fn read_skill(app: State<'_, Managed>, name: String) -> Result<SkillFile> {
    let app = app.inner().clone();
    worker(move || app.skills.read(&name, app.config.skill_enabled(&name))).await
}

#[tauri::command]
pub(crate) async fn save_skill(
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
pub(crate) async fn toggle_skill(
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
pub(crate) async fn import_skill(
    handle: AppHandle,
    app: State<'_, Managed>,
) -> Result<Option<String>> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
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
pub(crate) async fn skill_reference(
    handle: AppHandle,
    app: State<'_, Managed>,
    name: String,
) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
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
pub(crate) async fn export_skill(
    handle: AppHandle,
    app: State<'_, Managed>,
    name: String,
) -> Result<()> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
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
pub(crate) async fn delete_skill(
    app: State<'_, Managed>,
    name: String,
) -> Result<Vec<SkillSummary>> {
    let app = app.inner().clone();
    worker(move || {
        app.skills.delete(&name)?;
        app.config.remove_skill_state(&name)?;
        Ok(app.skills.list(&app.config.view().disabled_skills))
    })
    .await
}

#[tauri::command]
pub(crate) async fn remove_skill_reference(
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
