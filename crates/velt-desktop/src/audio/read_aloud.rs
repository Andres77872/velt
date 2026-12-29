use super::{
    AudioService,
    speaker::SpeakerHandle,
    state::{ActiveReadAloud, PendingReadAloud},
};
use crate::{LevelSink, VoiceHost};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use velt_core::{
    Error, Result,
    audio::{AudioSettings, FishTtsModel, VoiceMode, VoicePhase, VoiceSnapshot, filter, fish},
    locale::Message,
};

impl AudioService {
    fn reserve_read_aloud(&self, handle: &VoiceHost) -> Result<(u64, CancellationToken)> {
        let op_id = self.alloc_id();
        let cancel = CancellationToken::new();
        let mut stopped_prev = false;
        {
            let mut st = self.state.lock().unwrap();
            if st.has_active_voice_session() {
                return Err(Error::message("error.voice_busy"));
            }
            if let Some(pending) = st.read_aloud_starting.take() {
                pending.cancel.cancel();
            }
            if let Some(ra) = st.read_aloud.take() {
                ra.cancel.cancel();
                ra.speaker.interrupt();
                ra.speaker.shutdown();
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = None;
                stopped_prev = true;
            }
            st.read_aloud_starting = Some(PendingReadAloud {
                id: op_id,
                cancel: cancel.clone(),
            });
        }
        if stopped_prev {
            self.emit_state(handle);
        }
        Ok((op_id, cancel))
    }

    fn clear_read_aloud_reservation(&self, op_id: u64) {
        let mut st = self.state.lock().unwrap();
        if st
            .read_aloud_starting
            .as_ref()
            .is_some_and(|p| p.id == op_id)
        {
            st.read_aloud_starting = None;
        }
    }

    pub async fn preview_voice(
        self: &Arc<Self>,
        handle: &VoiceHost,
        model: FishTtsModel,
        voice_id: String,
        speed: f32,
    ) -> Result<()> {
        let (op_id, cancel) = self.reserve_read_aloud(handle)?;
        let key = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.clear_read_aloud_reservation(op_id);
                return Ok(());
            }
            res = self.load_fish_key() => match res {
                Ok(key) => key,
                Err(err) => {
                    self.clear_read_aloud_reservation(op_id);
                    return Err(err);
                }
            }
        };
        let mut settings = self.assistant.config.audio_settings();
        settings.tts_model = model;
        settings.voice_id = voice_id;
        settings.tts_speed = speed;
        if let Err(err) = settings.normalize() {
            self.clear_read_aloud_reservation(op_id);
            return Err(err);
        }
        let sample = self
            .assistant
            .config
            .language()
            .text("voice.preview_sample")
            .to_owned();
        self.launch_read_aloud(
            handle,
            op_id,
            cancel,
            key.as_str().to_owned(),
            settings,
            sample,
            None,
            None,
        )
        .await
    }

    pub async fn speak_turn(
        self: &Arc<Self>,
        handle: &VoiceHost,
        turn_id: String,
        on_level: LevelSink,
    ) -> Result<VoiceSnapshot> {
        let (op_id, cancel) = self.reserve_read_aloud(handle)?;
        let key = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.clear_read_aloud_reservation(op_id);
                return Ok(self.snapshot());
            }
            res = self.load_fish_key() => match res {
                Ok(key) => key,
                Err(err) => {
                    self.clear_read_aloud_reservation(op_id);
                    return Err(err);
                }
            }
        };
        let settings = self.assistant.config.audio_settings();
        let raw_answer = match self.assistant.turn_answer(&turn_id) {
            Ok(ans) => ans,
            Err(err) => {
                self.clear_read_aloud_reservation(op_id);
                return Err(err);
            }
        };
        let language = self.assistant.config.language();
        let spoken = filter::prepare_read_aloud(&raw_answer, language, settings.expressive_cues);
        if spoken.trim().is_empty() {
            self.clear_read_aloud_reservation(op_id);
            return Err(Error::message("error.audio_empty_text"));
        }
        self.launch_read_aloud(
            handle,
            op_id,
            cancel,
            key.as_str().to_owned(),
            settings,
            spoken,
            Some(turn_id),
            Some(on_level),
        )
        .await?;
        Ok(self.snapshot())
    }

    #[allow(clippy::too_many_arguments)]
    async fn launch_read_aloud(
        self: &Arc<Self>,
        handle: &VoiceHost,
        op_id: u64,
        cancel: CancellationToken,
        key: String,
        settings: AudioSettings,
        text: String,
        turn_id: Option<String>,
        on_level: Option<LevelSink>,
    ) -> Result<()> {
        let out_dev = settings.output_device.clone();
        let speaker_res = tokio::task::spawn_blocking(move || {
            SpeakerHandle::spawn(out_dev, None, None, on_level)
        })
        .await
        .map_err(|_| Error::message("error.worker"))?;
        let speaker = match speaker_res {
            Ok(s) => Arc::new(s),
            Err(err) => {
                self.clear_read_aloud_reservation(op_id);
                return Err(err);
            }
        };

        let committed = {
            let mut st = self.state.lock().unwrap();
            let valid = st
                .read_aloud_starting
                .as_ref()
                .is_some_and(|p| p.id == op_id)
                && !cancel.is_cancelled()
                && !st.has_active_voice_session();
            if valid {
                st.read_aloud_starting = None;
                st.read_aloud = Some(ActiveReadAloud {
                    cancel: cancel.clone(),
                    speaker: speaker.clone(),
                    paused: false,
                });
                st.snapshot = VoiceSnapshot {
                    mode: VoiceMode::ReadAloud,
                    phase: VoicePhase::Loading,
                    model: settings.tts_model,
                    call_engine: settings.call_engine,
                    input_mode: settings.voice_input_mode,
                    dictation_mode: settings.dictation_mode,
                    turn_id: turn_id.clone(),
                    mic_active: false,
                    muted: false,
                    ptt_active: false,
                    status: Some(Message::new("voice.loading")),
                    error: None,
                };
                true
            } else {
                if st
                    .read_aloud_starting
                    .as_ref()
                    .is_some_and(|p| p.id == op_id)
                {
                    st.read_aloud_starting = None;
                }
                false
            }
        };
        if !committed {
            speaker.shutdown();
            return Ok(());
        }
        self.emit_state(handle);

        let service = self.clone();
        let app_handle = handle.clone();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            let epoch = speaker.current_epoch();
            let mut started_speaking = false;
            let spk_for_cb = speaker.clone();
            let svc_for_cb = service.clone();
            let h_for_cb = app_handle.clone();
            let result = fish::tts_rest_stream(
                &service.client,
                &key,
                &settings,
                &text,
                &cancel_clone,
                |pcm| {
                    if !started_speaking {
                        started_speaking = true;
                        let changed = {
                            let mut st = svc_for_cb.state.lock().unwrap();
                            mark_read_aloud_speaking(&mut st, &spk_for_cb)
                        };
                        if changed {
                            svc_for_cb.emit_state(&h_for_cb);
                        }
                    }
                    spk_for_cb.push(epoch, pcm.to_vec())
                },
            )
            .await;

            if !cancel_clone.is_cancelled() && result.is_ok() && !speaker.has_failed() {
                speaker.drain(epoch).await;
            }
            let speaker_failed = speaker.has_failed();
            speaker.shutdown();

            let mut finish_err = None;
            if !cancel_clone.is_cancelled() {
                if let Err(err) = result {
                    finish_err = Some(err.0);
                } else if speaker_failed {
                    finish_err = Some(Message::new("error.audio_device"));
                }
            }
            let emitted = {
                let mut st = service.state.lock().unwrap();
                let is_same = st
                    .read_aloud
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(&r.speaker, &speaker));
                if is_same {
                    st.read_aloud = None;
                    st.snapshot = VoiceSnapshot {
                        mode: VoiceMode::Idle,
                        phase: if finish_err.is_some() {
                            VoicePhase::Error
                        } else {
                            VoicePhase::Idle
                        },
                        model: settings.tts_model,
                        call_engine: settings.call_engine,
                        input_mode: settings.voice_input_mode,
                        dictation_mode: settings.dictation_mode,
                        turn_id: None,
                        mic_active: false,
                        muted: false,
                        ptt_active: false,
                        status: None,
                        error: finish_err,
                    };
                }
                is_same
            };
            if emitted {
                service.emit_state(&app_handle);
            }
        });
        Ok(())
    }

    pub fn toggle_speech_pause(&self, handle: &VoiceHost) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            let next_paused = if let Some(ra) = st.read_aloud.as_mut() {
                ra.paused = !ra.paused;
                ra.speaker.set_paused(ra.paused);
                Some(ra.paused)
            } else {
                None
            };
            if let Some(paused) = next_paused {
                st.snapshot.phase = if paused {
                    VoicePhase::Paused
                } else {
                    VoicePhase::Speaking
                };
                st.snapshot.status = Some(Message::new(if paused {
                    "voice.pause"
                } else {
                    "voice.state_speaking"
                }));
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn stop_speech(&self, handle: &VoiceHost) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(pending) = st.read_aloud_starting.take() {
                pending.cancel.cancel();
            }
            if let Some(ra) = st.read_aloud.take() {
                ra.cancel.cancel();
                ra.speaker.interrupt();
                ra.speaker.shutdown();
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = None;
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }
}

fn transition_read_aloud_to_speaking(
    snapshot: &mut VoiceSnapshot,
    is_active_unpaused: bool,
) -> bool {
    if is_active_unpaused
        && snapshot.mode == VoiceMode::ReadAloud
        && snapshot.phase == VoicePhase::Loading
    {
        snapshot.phase = VoicePhase::Speaking;
        snapshot.status = Some(Message::new("voice.state_speaking"));
        true
    } else {
        false
    }
}

fn mark_read_aloud_speaking(
    st: &mut super::state::AudioState,
    speaker: &Arc<SpeakerHandle>,
) -> bool {
    let is_active_unpaused = st
        .read_aloud
        .as_ref()
        .is_some_and(|r| Arc::ptr_eq(&r.speaker, speaker) && !r.paused);
    transition_read_aloud_to_speaking(&mut st.snapshot, is_active_unpaused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_pcm_does_not_overwrite_paused_read_aloud_phase() {
        let mut snap = VoiceSnapshot {
            mode: VoiceMode::ReadAloud,
            phase: VoicePhase::Loading,
            status: Some(Message::new("voice.loading")),
            ..VoiceSnapshot::default()
        };
        // Normal unpaused loading transitions to Speaking
        assert!(transition_read_aloud_to_speaking(&mut snap, true));
        assert_eq!(snap.phase, VoicePhase::Speaking);
        assert_eq!(snap.status.as_ref().unwrap().key, "voice.state_speaking");

        // User paused while Loading: first PCM must NOT flip UI back to Speaking
        let mut paused_snap = VoiceSnapshot {
            mode: VoiceMode::ReadAloud,
            phase: VoicePhase::Paused,
            status: Some(Message::new("voice.pause")),
            ..VoiceSnapshot::default()
        };
        assert!(!transition_read_aloud_to_speaking(&mut paused_snap, false));
        assert_eq!(paused_snap.phase, VoicePhase::Paused);
        assert_eq!(paused_snap.status.as_ref().unwrap().key, "voice.pause");

        // Even if phase is still Loading while active session was marked paused, keep Loading/Paused untouched
        let mut loading_paused = VoiceSnapshot {
            mode: VoiceMode::ReadAloud,
            phase: VoicePhase::Loading,
            status: Some(Message::new("voice.loading")),
            ..VoiceSnapshot::default()
        };
        assert!(!transition_read_aloud_to_speaking(
            &mut loading_paused,
            false
        ));
        assert_eq!(loading_paused.phase, VoicePhase::Loading);
    }
}
