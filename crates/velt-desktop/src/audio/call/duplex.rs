//! Optional Fish Duplex call engine. Live 3 manages speaking turns and PCM.
//! The selected Velt profile still runs the language model and its tools.
mod playback;
mod reply;
mod transport;

use super::{
    asr::AsrInputMsg,
    orchestrator::{EarlyAttempts, is_hangup_command},
};
use crate::{
    VoiceHost,
    audio::{
        AudioService,
        speaker::SpeakerHandle,
        state::{CallInterrupt, set_call_listening},
    },
};
use futures_util::{StreamExt, future::BoxFuture};
use playback::Playback;
use reply::{Replies, Reply};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{broadcast, mpsc, watch},
    time::{Instant, interval},
};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_util::sync::CancellationToken;
use transport::{Microphone, write_stream};
use velt_core::{
    Error, Result,
    audio::{
        VOICE_IDLE_TIMEOUT, VOICE_MAX_SESSION, VoiceEvent, VoiceInputMode, VoicePhase,
        VoiceSnapshot, filter,
        fish::{
            self,
            duplex::{self, Event},
        },
    },
    locale::Message,
    session::{Ask, TurnLifecycle, VoicePreflight},
};

struct Prediction {
    turn: String,
    eager: String,
    text: String,
    expires: Instant,
    model: Option<VoicePreflight>,
}

struct Call<'a> {
    service: &'a AudioService,
    handle: &'a VoiceHost,
    speaker: &'a Arc<SpeakerHandle>,
    busy: &'a AtomicBool,
    profile: String,
    out: Replies,
    rate: u32,
    serial: u64,
    prediction: Option<Prediction>,
    attempts: EarlyAttempts,
    speaking_since: Option<Instant>,
    activity: Instant,
    reply: Option<Reply>,
    drain: Option<BoxFuture<'static, ()>>,
    capture: CancellationToken,
}

impl Call<'_> {
    fn update(&self, change: impl FnOnce(&mut VoiceSnapshot)) {
        {
            let mut state = self.service.state.lock().unwrap();
            if !state
                .call
                .as_ref()
                .is_some_and(|call| Arc::ptr_eq(&call.speaker, self.speaker))
            {
                return;
            }
            change(&mut state.snapshot);
        }
        self.service.emit_state(self.handle);
    }

    fn caption(&self, text: String, is_final: bool) {
        self.handle.emit(VoiceEvent::LiveCaption { text, is_final });
    }

    fn phase(&self, phase: VoicePhase, key: &'static str) {
        self.busy.store(true, Ordering::Release);
        self.update(|snap| {
            snap.phase = phase;
            snap.status = Some(Message::new(key));
            snap.error = None;
        });
    }

    fn listen(&self, error: Option<Message>) {
        self.busy.store(false, Ordering::Release);
        self.update(|snap| {
            set_call_listening(snap);
            snap.error = error;
        });
    }

    fn stop_playback(&mut self) {
        self.drain = None;
        self.speaker.interrupt();
    }

    // A committed question or hangup takes ownership immediately. The embedded
    // agent receipt covers the interval before a late reply.done arrives.
    fn supersede(&mut self, agent: Option<duplex::Agent>) -> Result<()> {
        if self.drain.is_some() || self.reply.as_ref().is_some_and(|r| r.playback.is_some()) {
            self.stop_playback();
        }
        if let Some(mut reply) = self.reply.take() {
            reply.cancel(&self.out)?;
            let heard = agent
                .filter(|a| a.reply_id.as_deref() == Some(&reply.id))
                .map_or(reply.heard, |a| a.heard_text);
            self.service
                .assistant
                .record_voice_delivery(&reply.turn, &heard, true);
        }
        Ok(())
    }

    fn interrupt(&mut self, remote: Option<String>) -> Result<()> {
        // Fish may report the onset and the settled cut. Flush just once.
        if let Some(reply) = &mut self.reply
            && reply.stopped
        {
            if let Some(heard) = remote {
                reply.heard = heard;
            }
            return Ok(());
        }
        self.stop_playback();
        if let Some(reply) = &mut self.reply {
            if let Some(heard) = remote {
                reply.heard = heard;
                reply.playback = None;
                reply.stopped = true;
            } else {
                reply.cancel(&self.out)?;
            }
            self.service
                .assistant
                .record_voice_delivery(&reply.turn, &reply.heard, true);
            // If the LLM was still thinking, Fish has no reply to acknowledge.
            if !reply.sent {
                self.reply = None;
            }
        }
        self.listen(None);
        Ok(())
    }

    fn begin_prediction(&mut self) {
        if let Some(p) = &mut self.prediction
            && p.model.is_none()
            && Instant::now() < p.expires
            && !self.capture.is_cancelled()
        {
            p.model = self
                .service
                .assistant
                .preflight_voice(&self.profile, &p.text);
        }
    }

    fn start_reply(&mut self, id: String) {
        self.serial += 1;
        self.reply = Some(Reply::new(
            id,
            self.serial,
            self.service.assistant.config.language(),
        ));
        self.phase(VoicePhase::Thinking, "voice.state_thinking");
    }

    fn lifecycle(&mut self, event: TurnLifecycle) -> Result<()> {
        let Some(reply) = &mut self.reply else {
            return Ok(());
        };
        if reply.stopped {
            return Ok(());
        }
        match event {
            TurnLifecycle::Delta { id, text } if id == reply.turn => {
                self.activity = Instant::now();
                reply.delta(&self.out, &text)?;
            }
            TurnLifecycle::ToolStarted { id } if id == reply.turn => {
                self.phase(VoicePhase::ToolRunning, "voice.state_tool");
            }
            TurnLifecycle::AnswerReset { id } if id == reply.turn => {
                reply.cancel(&self.out)?;
                self.stop_playback();
                self.start_reply(id);
            }
            TurnLifecycle::Complete {
                id,
                answer,
                end_call,
            } if id == reply.turn => {
                self.activity = Instant::now();
                reply.finish(&self.out, &answer)?;
                if !reply.sent {
                    self.reply = None;
                    self.listen(None);
                }
                if end_call {
                    self.capture.cancel();
                    self.prediction = None;
                    self.update(|snap| {
                        snap.mic_active = false;
                        snap.ptt_active = false;
                        snap.status = Some(Message::new("voice.state_ending"));
                    });
                    self.handle.sync_tray();
                }
            }
            TurnLifecycle::Stopped { ref id } | TurnLifecycle::Failed { ref id, .. }
                if *id == reply.turn =>
            {
                reply.cancel(&self.out)?;
                self.reply = None;
                self.stop_playback();
                self.listen(match event {
                    TurnLifecycle::Failed { status, .. } => Some(status),
                    _ => None,
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn receipt(&mut self, id: String, status: String, heard: String) -> Result<()> {
        if self.reply.as_ref().is_none_or(|r| r.id != id) {
            return Ok(());
        }
        let mut reply = self.reply.take().unwrap();
        let interrupted = reply.stopped || status != "completed";
        self.service
            .assistant
            .record_voice_delivery(&reply.turn, &heard, interrupted);
        self.activity = Instant::now();
        if !interrupted && let Some(mut playback) = reply.playback.take() {
            playback.feed(self.speaker, &[], true)?;
            let speaker = self.speaker.clone();
            self.drain = Some(Box::pin(async move { speaker.drain(playback.epoch).await }));
        } else {
            if !reply.stopped {
                self.stop_playback();
            }
            self.listen((status == "failed").then(|| Message::new("error.provider_stream")));
        }
        Ok(())
    }

    async fn handle_event(&mut self, event: Event, hands_free: bool, muted: bool) -> Result<bool> {
        match event {
            Event::Audio { data } => {
                // The stream includes continuous silence and autonomous
                // backchannels. Play only audio belonging to our active reply.
                if let Some(player) = self.reply.as_mut().and_then(|r| r.playback.as_mut()) {
                    player.feed(self.speaker, &data, false)?;
                    self.activity = Instant::now();
                }
            }
            Event::Started { reply_id } => {
                if let Some(reply) = &mut self.reply
                    && reply.id == reply_id
                    && !reply.stopped
                {
                    reply.playback = Some(Playback::new(self.rate, self.speaker.current_epoch()));
                    self.phase(VoicePhase::Speaking, "voice.state_speaking");
                }
            }
            Event::Interrupted {
                reply_id,
                heard_text,
            } if self.reply.as_ref().is_some_and(|r| r.id == reply_id) => {
                self.interrupt(Some(heard_text))?;
            }
            Event::Done {
                reply_id,
                status,
                heard_text,
            } => {
                self.receipt(reply_id, status, heard_text)?;
                if hands_free && !muted && self.reply.is_none() && self.drain.is_none() {
                    self.begin_prediction();
                }
            }
            Event::Error {
                recoverable: false, ..
            } => return Err(Error::message("error.provider_stream")),
            Event::Error {
                recoverable: true, ..
            } => {
                self.update(|snap| snap.error = Some(Message::new("error.duplex_protocol")));
            }
            _ if self.capture.is_cancelled() => {}
            Event::SpeechStarted => {
                // A cough or echo also raises this event. Fish decides whether
                // to interrupt the caller's current reply.
                self.speaking_since.get_or_insert_with(Instant::now);
            }
            Event::Interim { text } if !muted && filter::has_call_content(&text) => {
                self.activity = Instant::now();
                self.speaking_since.get_or_insert(self.activity);
                self.caption(text, false);
            }
            Event::Eager {
                turn_id,
                eager_id,
                text,
            } if hands_free
                && !muted
                && self.reply.as_ref().is_none_or(|reply| reply.stopped)
                && self.drain.is_none()
                && self.attempts.available()
                && filter::has_call_content(&text)
                && !is_hangup_command(&text) =>
            {
                self.attempts.started();
                self.prediction = Some(Prediction {
                    turn: turn_id,
                    eager: eager_id,
                    text,
                    model: None,
                    expires: Instant::now()
                        + Duration::from_millis(u64::from(fish::FISH_ASR_AUTO_SILENCE_TIMEOUT_MS)),
                });
                // An eager hint can land between reply.interrupted and
                // reply.done. Defer it until history has the final receipt.
                if self.reply.is_none() {
                    self.begin_prediction();
                }
            }
            Event::Resumed { eager_id }
                if self
                    .prediction
                    .as_ref()
                    .is_some_and(|p| p.eager == eager_id) =>
            {
                self.prediction = None;
                self.attempts.resumed();
            }
            Event::Dropped { turn_id }
                if self.prediction.as_ref().is_none_or(|p| p.turn == turn_id) =>
            {
                self.prediction = None;
                self.speaking_since = None;
                self.attempts = EarlyAttempts::default();
                self.caption(String::new(), true);
            }
            Event::Committed {
                turn_id,
                kind,
                text,
                approved_eager_id,
                agent,
            } => {
                let early = self.prediction.take();
                self.attempts = EarlyAttempts::default();
                let spoken_ms = self
                    .speaking_since
                    .take()
                    .map(|t| t.elapsed().as_millis() as u64);
                if kind != "turn" || !filter::has_call_content(&text) {
                    self.caption(String::new(), true);
                    return Ok(true);
                }
                self.activity = Instant::now();
                self.caption(text.clone(), true);
                self.supersede(agent)?;
                if is_hangup_command(&text) {
                    return Ok(false);
                }
                let model = early
                    .filter(|p| {
                        p.turn == turn_id
                            && p.text == text
                            && approved_eager_id.as_ref() == Some(&p.eager)
                            && self.activity < p.expires
                            && !muted
                            && hands_free
                    })
                    .and_then(|p| p.model);
                let ask = Ask {
                    profile_id: self.profile.clone(),
                    question: text,
                    skill: None,
                    references: vec![],
                    voice_mode: true,
                    spoken_ms,
                };
                self.busy.store(true, Ordering::Release);
                match self.service.assistant.ask_with_preflight(ask, model).await {
                    Ok(snap) => match snap.active_id {
                        Some(id) => self.start_reply(id),
                        None => self.listen(None),
                    },
                    Err(e) => self.listen(Some(e.0)),
                }
            }
            _ => {}
        }
        Ok(true)
    }
}

impl AudioService {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_duplex_call(
        self: Arc<Self>,
        handle: VoiceHost,
        profile: String,
        session: duplex::Session,
        inputs: mpsc::Receiver<AsrInputMsg>,
        mut mode: watch::Receiver<(u64, VoiceInputMode)>,
        mut interrupts: mpsc::Receiver<CallInterrupt>,
        speaker: Arc<SpeakerHandle>,
        muted: Arc<AtomicBool>,
        busy: Arc<AtomicBool>,
        capture: CancellationToken,
        cancel: CancellationToken,
    ) {
        let (sink, mut events) = session.ws.split();
        let (tx, rx) = mpsc::channel(64);
        let microphone = Microphone {
            inputs,
            mode: mode.clone(),
            muted: muted.clone(),
            stopped: capture.clone(),
        };
        let mut writer = tokio::spawn(write_stream(sink, microphone, rx, cancel.clone()));
        let mut lifecycle = self.assistant.subscribe_lifecycle();
        let start = Instant::now();
        let maximum = VOICE_MAX_SESSION.min(Duration::from_secs(session.max_seconds));
        let mut tick = interval(Duration::from_millis(250));
        let mut call = Call {
            service: &self,
            handle: &handle,
            speaker: &speaker,
            busy: &busy,
            profile,
            out: Replies {
                tx,
                limit: session.max_text_bytes,
            },
            rate: session.output_rate,
            serial: 0,
            prediction: None,
            attempts: EarlyAttempts::default(),
            speaking_since: None,
            activity: start,
            reply: None,
            drain: None,
            capture,
        };

        let result: Result<()> = async {
            loop {
                if call.capture.is_cancelled() && call.reply.is_none() && call.drain.is_none() {
                    return Ok(());
                }
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Ok(()),
                    result = &mut writer => {
                        return result.map_err(|_| Error::message("error.worker"))?;
                    }
                    Some(CallInterrupt::Stop) = interrupts.recv() => {
                        call.prediction = None;
                        call.interrupt(None)?;
                        if call.capture.is_cancelled() {
                            return Ok(());
                        }
                    }
                    changed = mode.changed() => {
                        if changed.is_err() {
                            return Ok(());
                        }
                        call.prediction = None;
                        call.speaking_since = None;
                    }
                    _ = async { call.drain.as_mut().unwrap().await }, if call.drain.is_some() => {
                        call.drain = None;
                        call.listen(None);
                    }
                    _ = tick.tick() => {
                        if speaker.has_failed() {
                            return Err(Error::message("error.audio_device"));
                        }
                        if call.activity.elapsed() >= VOICE_IDLE_TIMEOUT || start.elapsed() >= maximum {
                            return Ok(());
                        }
                        if muted.load(Ordering::Acquire)
                            || call.prediction.as_ref().is_some_and(|p| Instant::now() >= p.expires) {
                            call.prediction = None;
                        }
                    }
                    message = events.next() => {
                        let event = match message {
                            Some(Ok(WsMsg::Binary(packet))) => duplex::decode(&packet)?,
                            Some(Ok(WsMsg::Ping(_) | WsMsg::Pong(_))) => continue,
                            _ => return Err(Error::message("error.stream_interrupted")),
                        };
                        let hands_free = mode.borrow().1 == VoiceInputMode::HandsFree;
                        if !call.handle_event(event, hands_free, muted.load(Ordering::Acquire)).await? {
                            return Ok(());
                        }
                    }
                    event = lifecycle.recv() => match event {
                        Ok(event) => call.lifecycle(event)?,
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            call.interrupt(None)?;
                            call.listen(Some(Message::new("error.stream_interrupted")));
                        }
                        Err(broadcast::error::RecvError::Closed) => return Ok(()),
                    }
                }
            }
        }.await;
        cancel.cancel();
        call.prediction = None;
        if let Some(reply) = call.reply.take() {
            self.assistant
                .record_voice_delivery(&reply.turn, &reply.heard, true);
        }
        busy.store(false, Ordering::Release);
        if !writer.is_finished() {
            let _ = writer.await;
        }
        self.finish_call(&handle, &speaker, result.err().map(|e| e.0));
    }
}
