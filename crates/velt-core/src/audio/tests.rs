use super::*;
use crate::locale::Message;

#[test]
fn settings_normalize_clamps_bounds_and_free_latency() {
    let mut s = AudioSettings {
        tts_model: FishTtsModel::S3ProFree,
        tts_latency: FishLatency::Low,
        voice_id: "  abc123  ".into(),
        voice_name: " Warm\nVoice ".into(),
        tts_speed: 3.0,
        drama_temperature: -0.5,
        drama_top_p: 2.0,
        stt_language: Some(" ES ".into()),
        dictation_silence_ms: 99_999,
        ..AudioSettings::default()
    };
    s.normalize().unwrap();
    assert_eq!(s.tts_latency, FishLatency::Balanced);
    assert_eq!(s.voice_id, "abc123");
    assert_eq!(s.voice_name, "WarmVoice");
    assert_eq!(s.tts_speed, 1.5);
    assert_eq!(s.drama_temperature, 0.0);
    assert_eq!(s.drama_top_p, 1.0);
    assert_eq!(s.stt_language.as_deref(), Some("es"));
    assert_eq!(s.dictation_silence_ms, MAX_DICTATION_SILENCE_MS);
}

#[test]
fn legacy_audio_settings_json_deserializes_with_dictation_defaults() {
    let legacy = serde_json::json!({
        "tts_model": "s3-pro",
        "auto_send_dictation": true,
        "voice_input_mode": "push_to_talk"
    });
    let mut parsed: AudioSettings = serde_json::from_value(legacy).unwrap();
    parsed.normalize().unwrap();
    assert_eq!(parsed.dictation_mode, DictationMode::Toggle);
    assert_eq!(parsed.dictation_shortcut, DictationShortcut::PrimaryShiftV);
    assert_eq!(parsed.dictation_silence_ms, DEFAULT_DICTATION_SILENCE_MS);
    assert!(parsed.dictation_sounds);
    assert!(parsed.auto_send_dictation);
    assert_eq!(parsed.voice_input_mode, VoiceInputMode::PushToTalk);
}

#[test]
fn dictation_shortcut_defaults_to_shift_v_and_keeps_saved_shift_space() {
    // Ctrl+Shift+Space is the default global shortcut, so dictation must not default to it.
    assert_eq!(
        AudioSettings::default().dictation_shortcut,
        DictationShortcut::PrimaryShiftV
    );
    assert_eq!(
        serde_json::to_value(DictationShortcut::PrimaryShiftV).unwrap(),
        "primary_shift_v"
    );
    let saved: AudioSettings =
        serde_json::from_value(serde_json::json!({"dictation_shortcut": "primary_shift_space"}))
            .unwrap();
    assert_eq!(
        saved.dictation_shortcut,
        DictationShortcut::PrimaryShiftSpace
    );
    assert_eq!(
        serde_json::to_value(&saved).unwrap()["dictation_shortcut"],
        "primary_shift_space"
    );
}

#[test]
fn dictation_modes_and_shortcuts_round_trip_json() {
    for mode in [
        DictationMode::Toggle,
        DictationMode::PushToTalk,
        DictationMode::Hybrid,
        DictationMode::AutoStop,
    ] {
        for shortcut in [
            DictationShortcut::Disabled,
            DictationShortcut::PrimaryShiftSpace,
            DictationShortcut::PrimaryShiftV,
            DictationShortcut::CtrlSpace,
            DictationShortcut::AltSpace,
            DictationShortcut::RightCtrl,
            DictationShortcut::F8,
        ] {
            let mut s = AudioSettings {
                dictation_mode: mode,
                dictation_shortcut: shortcut,
                dictation_silence_ms: 200,
                dictation_sounds: false,
                ..AudioSettings::default()
            };
            s.normalize().unwrap();
            assert_eq!(s.dictation_silence_ms, MIN_DICTATION_SILENCE_MS);
            let json = serde_json::to_string(&s).unwrap();
            let back: AudioSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(back, s);
        }
    }
}

#[test]
fn settings_reject_invalid_voice_id_with_whitespace() {
    let mut s = AudioSettings {
        voice_id: "bad id".into(),
        ..AudioSettings::default()
    };
    assert_eq!(s.normalize().unwrap_err().0.key, "error.voice_id_invalid");
}

#[test]
fn voice_event_mic_test_ended_serializes_tagged_snake_case() {
    let clean = serde_json::to_value(VoiceEvent::MicTestEnded { error: None }).unwrap();
    assert_eq!(clean["kind"], "mic_test_ended");
    assert!(clean["error"].is_null());

    let failed = serde_json::to_value(VoiceEvent::MicTestEnded {
        error: Some(Message::new("error.audio_device")),
    })
    .unwrap();
    assert_eq!(failed["kind"], "mic_test_ended");
    assert_eq!(failed["error"]["key"], "error.audio_device");
}
