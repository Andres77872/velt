use super::speaker::SpeakerHandle;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64},
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use velt_core::{
    audio::{AudioSettings, DictationMode, VoiceInputMode, VoiceMode, VoicePhase, VoiceSnapshot},
    locale::Message,
};

pub(super) fn set_call_listening(snap: &mut VoiceSnapshot) {
    if snap.mode == VoiceMode::Call {
        snap.phase = if snap.muted {
            VoicePhase::Muted
        } else {
            VoicePhase::Listening
        };
        snap.status = Some(Message::new(if snap.muted {
            "voice.state_muted"
        } else {
            "voice.state_listening"
        }));
    }
}

pub(super) fn pack_call_mode(epoch: u64, mode: VoiceInputMode) -> u64 {
    (epoch << 1) | u64::from(mode == VoiceInputMode::PushToTalk)
}

pub(super) fn unpack_call_mode(raw: u64) -> (u64, VoiceInputMode) {
    let mode = if (raw & 1) == 1 {
        VoiceInputMode::PushToTalk
    } else {
        VoiceInputMode::HandsFree
    };
    (raw >> 1, mode)
}

pub(super) struct ThreadDoneGuard(pub(super) watch::Sender<bool>);

impl Drop for ThreadDoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

pub(super) struct ActiveDictation {
    pub(super) id: u64,
    pub(super) cancel: CancellationToken,
    /// `u32::MAX` = keep recording; `0` = stop immediately; `N` = capture N post-roll frames then stop.
    pub(super) stop_after_frames: Arc<AtomicU32>,
    pub(super) samples: Arc<Mutex<Vec<i16>>>,
    pub(super) done_rx: watch::Receiver<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MicTestCommit {
    Committed,
    Cancelled,
    Busy,
}

pub(super) struct ActiveMicTest {
    pub(super) id: u64,
    pub(super) stop_flag: Arc<AtomicBool>,
}

pub(super) struct PendingReadAloud {
    pub(super) id: u64,
    pub(super) cancel: CancellationToken,
}

pub(super) struct ActiveReadAloud {
    pub(super) cancel: CancellationToken,
    pub(super) speaker: Arc<SpeakerHandle>,
    pub(super) paused: bool,
}

pub(super) struct ConnectingCall {
    pub(super) id: u64,
    pub(super) cancel: CancellationToken,
}

/// Explicit interruption is immediate. A local voice onset is provisional
/// and must refer to the same playback generation that was audible.
#[derive(Clone, Copy)]
pub(super) enum CallInterrupt {
    Stop,
    Pause(u64),
    Resume,
}

pub(super) struct ActiveCall {
    pub(super) cancel: CancellationToken,
    pub(super) muted: Arc<AtomicBool>,
    pub(super) ptt_active: Arc<AtomicBool>,
    pub(super) mode_state: Arc<AtomicU64>, // packed (epoch << 1) | ptt_bit
    pub(super) mode_tx: watch::Sender<(u64, VoiceInputMode)>,
    pub(super) speaker: Arc<SpeakerHandle>,
    pub(super) interrupt_tx: mpsc::Sender<CallInterrupt>,
}

pub(super) struct AudioState {
    pub(super) snapshot: VoiceSnapshot,
    pub(super) mic_test: Option<ActiveMicTest>,
    pub(super) mic_test_starting: Option<u64>,
    pub(super) dictation: Option<ActiveDictation>,
    pub(super) dictation_starting: Option<(u64, CancellationToken)>,
    pub(super) dictation_transcribe: Option<(u64, CancellationToken)>,
    pub(super) read_aloud: Option<ActiveReadAloud>,
    pub(super) read_aloud_starting: Option<PendingReadAloud>,
    pub(super) call: Option<ActiveCall>,
    pub(super) call_connecting: Option<ConnectingCall>,
}

impl AudioState {
    pub(super) fn new(snapshot: VoiceSnapshot) -> Self {
        Self {
            snapshot,
            mic_test: None,
            mic_test_starting: None,
            dictation: None,
            dictation_starting: None,
            dictation_transcribe: None,
            read_aloud: None,
            read_aloud_starting: None,
            call: None,
            call_connecting: None,
        }
    }

    pub(super) fn has_active_voice_session(&self) -> bool {
        self.call.is_some()
            || self.call_connecting.is_some()
            || self.dictation.is_some()
            || self.dictation_starting.is_some()
            || self.dictation_transcribe.is_some()
    }

    pub(super) fn is_mic_active(&self) -> bool {
        self.snapshot.mic_active
            || self.call_connecting.is_some()
            || self.dictation_starting.is_some()
            || self.mic_test.is_some()
            || self.mic_test_starting.is_some()
    }

    pub(super) fn commit_mic_test(
        &mut self,
        test_id: u64,
        stop_flag: Arc<AtomicBool>,
    ) -> MicTestCommit {
        if self.mic_test_starting != Some(test_id) {
            return MicTestCommit::Cancelled;
        }
        self.mic_test_starting = None;
        if self.has_active_voice_session() {
            return MicTestCommit::Busy;
        }
        self.mic_test = Some(ActiveMicTest {
            id: test_id,
            stop_flag,
        });
        MicTestCommit::Committed
    }

    pub(super) fn clear_mic_test(&mut self, test_id: u64) -> bool {
        let matches = self.mic_test.as_ref().is_some_and(|m| m.id == test_id);
        if matches {
            self.mic_test = None;
        }
        matches
    }

    pub(super) fn commit_dictation(
        &mut self,
        active: ActiveDictation,
        settings: &AudioSettings,
        active_mode: DictationMode,
    ) -> bool {
        let session_id = active.id;
        let valid = self
            .dictation_starting
            .as_ref()
            .is_some_and(|(id, _)| *id == session_id)
            && !active.cancel.is_cancelled();
        if valid {
            self.dictation_starting = None;
            self.dictation = Some(active);
            self.snapshot = VoiceSnapshot {
                mode: VoiceMode::Dictation,
                phase: VoicePhase::Recording,
                model: settings.tts_model,
                call_engine: settings.call_engine,
                input_mode: settings.voice_input_mode,
                dictation_mode: active_mode,
                turn_id: None,
                mic_active: true,
                muted: false,
                ptt_active: active_mode == DictationMode::PushToTalk,
                status: Some(Message::new(if active_mode == DictationMode::AutoStop {
                    "voice.state_listening_auto"
                } else {
                    "voice.state_recording"
                })),
                error: None,
            };
            true
        } else {
            if self
                .dictation_starting
                .as_ref()
                .is_some_and(|(id, _)| *id == session_id)
            {
                self.dictation_starting = None;
            }
            false
        }
    }

    pub(super) fn fail_dictation(
        &mut self,
        session_id: u64,
        error: Message,
    ) -> Option<ActiveDictation> {
        if self.dictation.as_ref().is_none_or(|d| d.id != session_id) {
            return None;
        }
        let active = self.dictation.take();
        self.snapshot.mic_active = false;
        self.snapshot.ptt_active = false;
        self.snapshot.mode = VoiceMode::Idle;
        self.snapshot.phase = VoicePhase::Error;
        self.snapshot.status = None;
        self.snapshot.error = Some(error);
        active
    }

    pub(super) fn finish_transcribe(&mut self, session_id: u64, error: Option<Message>) -> bool {
        let matches = self
            .dictation_transcribe
            .as_ref()
            .is_some_and(|(id, _)| *id == session_id);
        if matches {
            self.dictation_transcribe = None;
            self.snapshot.mode = VoiceMode::Idle;
            self.snapshot.phase = if error.is_some() {
                VoicePhase::Error
            } else {
                VoicePhase::Idle
            };
            self.snapshot.mic_active = false;
            self.snapshot.muted = false;
            self.snapshot.ptt_active = false;
            self.snapshot.turn_id = None;
            self.snapshot.status = None;
            self.snapshot.error = error;
        }
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack_call_mode_round_trips_epoch_and_mode() {
        for epoch in [0u64, 1, 2, 42, 10_000, (1u64 << 62) - 1] {
            for mode in [VoiceInputMode::HandsFree, VoiceInputMode::PushToTalk] {
                let packed = pack_call_mode(epoch, mode);
                assert_eq!(unpack_call_mode(packed), (epoch, mode));
            }
        }
    }

    #[test]
    fn audio_state_reservations_block_concurrent_voice_sessions_and_reset_status() {
        let mut st = AudioState::new(VoiceSnapshot::default());
        assert!(!st.has_active_voice_session());

        let tok = CancellationToken::new();
        st.call_connecting = Some(ConnectingCall {
            id: 1,
            cancel: tok.clone(),
        });
        assert!(st.has_active_voice_session());
        st.call_connecting = None;
        assert!(!st.has_active_voice_session());

        st.dictation_starting = Some((2, tok.clone()));
        assert!(st.has_active_voice_session());
        st.dictation_starting = None;

        st.dictation_transcribe = Some((3, tok));
        assert!(st.has_active_voice_session());
        st.dictation_transcribe = None;
        assert!(!st.has_active_voice_session());

        let mut snap = VoiceSnapshot {
            mode: VoiceMode::Call,
            phase: VoicePhase::Thinking,
            muted: false,
            status: Some(Message::new("voice.state_thinking")),
            ..VoiceSnapshot::default()
        };
        set_call_listening(&mut snap);
        assert_eq!(snap.phase, VoicePhase::Listening);
        assert_eq!(snap.status.as_ref().unwrap().key, "voice.state_listening");

        snap.muted = true;
        snap.phase = VoicePhase::Speaking;
        set_call_listening(&mut snap);
        assert_eq!(snap.phase, VoicePhase::Muted);
        assert_eq!(snap.status.as_ref().unwrap().key, "voice.state_muted");
    }

    #[test]
    fn dictation_mic_test_and_transcribe_ownership_prevent_races_and_clobbers() {
        let mut st = AudioState::new(VoiceSnapshot::default());
        let settings = AudioSettings::default();

        // 1. Commit-first dictation allows immediate frame-0 failure to clean up completely
        let cancel1 = CancellationToken::new();
        st.dictation_starting = Some((1, cancel1.clone()));
        assert!(st.is_mic_active());
        let (_done_tx, done_rx) = watch::channel(false);
        assert!(st.commit_dictation(
            ActiveDictation {
                id: 1,
                cancel: cancel1,
                stop_after_frames: Arc::new(AtomicU32::new(u32::MAX)),
                samples: Arc::new(Mutex::new(Vec::new())),
                done_rx,
            },
            &settings,
            DictationMode::AutoStop,
        ));
        assert_eq!(st.snapshot.mode, VoiceMode::Dictation);
        assert_eq!(st.snapshot.phase, VoicePhase::Recording);
        assert!(
            st.fail_dictation(1, Message::new("error.audio_device"))
                .is_some()
        );
        assert!(st.dictation.is_none());
        assert_eq!(st.snapshot.mode, VoiceMode::Idle);
        assert_eq!(st.snapshot.phase, VoicePhase::Error);
        assert!(!st.is_mic_active());

        // 2. Cancelled mic test start returns Cancelled (not Busy) and never leaks is_mic_active()
        st.mic_test_starting = Some(10);
        assert!(st.is_mic_active());
        st.mic_test_starting = None; // simulated stop_mic_test during CaptureStream::open
        assert_eq!(
            st.commit_mic_test(10, Arc::new(AtomicBool::new(false))),
            MicTestCommit::Cancelled
        );
        assert!(st.mic_test.is_none());
        assert!(!st.is_mic_active());

        // Committed mic test clears cleanly on immediate capture failure
        st.mic_test_starting = Some(11);
        assert_eq!(
            st.commit_mic_test(11, Arc::new(AtomicBool::new(false))),
            MicTestCommit::Committed
        );
        assert!(st.is_mic_active());
        assert!(st.clear_mic_test(11));
        assert!(!st.is_mic_active());

        // 3. Atomic finish_transcribe never clobbers a newly started session after cancel
        let t_cancel = CancellationToken::new();
        st.dictation_transcribe = Some((20, t_cancel));
        st.snapshot.mode = VoiceMode::Dictation;
        st.snapshot.phase = VoicePhase::Transcribing;
        // Simulate cancel + brand-new call starting before old transcription finishes
        st.dictation_transcribe = None;
        st.snapshot.mode = VoiceMode::Call;
        st.snapshot.phase = VoicePhase::Listening;
        st.snapshot.mic_active = true;
        st.snapshot.error = None;
        assert!(!st.finish_transcribe(20, Some(Message::new("error.audio_empty"))));
        assert_eq!(st.snapshot.mode, VoiceMode::Call);
        assert_eq!(st.snapshot.phase, VoicePhase::Listening);
        assert!(st.snapshot.mic_active);
        assert!(st.snapshot.error.is_none());

        // 4. Owned finish_transcribe with error.audio_empty transitions atomically to Error
        st.dictation_transcribe = Some((21, CancellationToken::new()));
        st.snapshot.mode = VoiceMode::Dictation;
        st.snapshot.phase = VoicePhase::Transcribing;
        st.snapshot.mic_active = false;
        assert!(st.finish_transcribe(21, Some(Message::new("error.audio_empty"))));
        assert!(st.dictation_transcribe.is_none());
        assert_eq!(st.snapshot.mode, VoiceMode::Idle);
        assert_eq!(st.snapshot.phase, VoicePhase::Error);
        assert_eq!(st.snapshot.error.as_ref().unwrap().key, "error.audio_empty");
    }
}
