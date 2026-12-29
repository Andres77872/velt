use crate::state::{Managed, ManagedAudio, worker};
use tauri::{
    AppHandle, State,
    ipc::{Channel, Response},
};
use velt_core::{
    Result,
    audio::{
        AudioDevices, AudioSettings, DictationMode, DictationResult, FishTtsModel,
        VoiceCatalogPage, VoiceInputMode, VoiceSnapshot,
    },
    config::{Secret, SettingsView},
};

#[tauri::command]
pub(crate) async fn save_audio_settings(
    handle: AppHandle,
    app: State<'_, Managed>,
    audio: State<'_, ManagedAudio>,
    settings: AudioSettings,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let audio = audio.inner().clone();
    worker(move || {
        let view = app.config.save_audio_settings(settings)?;
        audio.sync_settings(&crate::voice::host(&handle), &view.audio);
        Ok(view)
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_fish_audio_key(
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
pub(crate) async fn test_fish_audio_key(
    audio: State<'_, ManagedAudio>,
    key: Option<String>,
    clear_key: bool,
) -> Result<()> {
    audio.inner().test_key(key, clear_key).await
}

#[tauri::command]
pub(crate) async fn list_audio_devices(audio: State<'_, ManagedAudio>) -> Result<AudioDevices> {
    let audio = audio.inner().clone();
    worker(move || audio.list_devices()).await
}

#[tauri::command]
pub(crate) async fn list_fish_voices(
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
pub(crate) async fn preview_voice(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    model: FishTtsModel,
    voice_id: String,
    speed: f32,
) -> Result<()> {
    audio
        .inner()
        .preview_voice(&crate::voice::host(&handle), model, voice_id, speed)
        .await
}

#[tauri::command]
pub(crate) async fn start_mic_test(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    device: Option<String>,
    on_level: Channel<Response>,
) -> Result<bool> {
    let audio = audio.inner().clone();
    worker(move || {
        audio.start_mic_test(
            &crate::voice::host(&handle),
            device,
            crate::voice::levels(on_level),
        )
    })
    .await
}

#[tauri::command]
pub(crate) fn stop_mic_test(handle: AppHandle, audio: State<'_, ManagedAudio>) {
    audio.inner().stop_mic_test(&crate::voice::host(&handle));
}

#[tauri::command]
pub(crate) async fn start_dictation(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    on_level: Channel<Response>,
    mode: Option<DictationMode>,
) -> Result<VoiceSnapshot> {
    let audio = audio.inner().clone();
    worker(move || {
        audio.start_dictation(
            &crate::voice::host(&handle),
            crate::voice::levels(on_level),
            mode,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn stop_dictation(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    cancel: bool,
    post_roll_ms: Option<u32>,
    silent: Option<bool>,
) -> Result<DictationResult> {
    audio
        .inner()
        .stop_dictation(&crate::voice::host(&handle), cancel, post_roll_ms, silent)
        .await
}

#[tauri::command]
pub(crate) async fn speak_turn(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    turn_id: String,
    on_level: Channel<Response>,
) -> Result<VoiceSnapshot> {
    audio
        .inner()
        .speak_turn(
            &crate::voice::host(&handle),
            turn_id,
            crate::voice::levels(on_level),
        )
        .await
}

#[tauri::command]
pub(crate) fn toggle_speech_pause(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
) -> VoiceSnapshot {
    audio
        .inner()
        .toggle_speech_pause(&crate::voice::host(&handle))
}

#[tauri::command]
pub(crate) fn stop_speech(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().stop_speech(&crate::voice::host(&handle))
}

#[tauri::command]
pub(crate) async fn start_voice_call(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    profile_id: String,
    on_level: Channel<Response>,
) -> Result<VoiceSnapshot> {
    audio
        .inner()
        .start_voice_call(
            &crate::voice::host(&handle),
            profile_id,
            crate::voice::levels(on_level),
        )
        .await
}

#[tauri::command]
pub(crate) fn stop_voice_call(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().stop_voice_call(&crate::voice::host(&handle))
}

#[tauri::command]
pub(crate) fn set_voice_mute(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    muted: bool,
) -> VoiceSnapshot {
    audio
        .inner()
        .set_voice_mute(&crate::voice::host(&handle), muted)
}

#[tauri::command]
pub(crate) fn set_call_input_mode(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
    mode: VoiceInputMode,
) -> VoiceSnapshot {
    audio
        .inner()
        .set_call_input_mode(&crate::voice::host(&handle), mode)
}

#[tauri::command]
pub(crate) fn voice_ptt_press(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().voice_ptt_press(&crate::voice::host(&handle))
}

#[tauri::command]
pub(crate) fn voice_ptt_release(
    handle: AppHandle,
    audio: State<'_, ManagedAudio>,
) -> VoiceSnapshot {
    audio
        .inner()
        .voice_ptt_release(&crate::voice::host(&handle))
}

#[tauri::command]
pub(crate) fn interrupt_voice(handle: AppHandle, audio: State<'_, ManagedAudio>) -> VoiceSnapshot {
    audio.inner().interrupt_voice(&crate::voice::host(&handle))
}
