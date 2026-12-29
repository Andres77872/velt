use super::asr::AsrCtrl;
use crate::VoiceHost;
use crate::audio::{AudioService, speaker::SpeakerHandle};
use futures_util::{SinkExt, StreamExt};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_util::sync::CancellationToken;
use velt_core::{
    Result,
    audio::{AudioSettings, VoiceMode, VoicePhase, fish},
    locale::Message,
};

const LIVE_TTS_READ_TIMEOUT_STREAMING: Duration = Duration::from_secs(45);
const LIVE_TTS_READ_TIMEOUT_FINISHING: Duration = Duration::from_secs(20);

pub(super) enum TtsFeed {
    Text { text: String, flush: bool },
    Finish,
}

pub(super) enum TtsTaskEvent {
    Finished {
        gen_id: u64,
        error: Option<Message>,
        speaker_failed: bool,
    },
}

trait LiveTtsSink: Send + Sync + 'static {
    fn on_speaking(&self);
    fn push(&self, pcm: Vec<i16>) -> bool;
    fn has_failed(&self) -> bool;
    fn drain(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>>;
}

struct SpeakerTtsSink {
    service: Arc<AudioService>,
    handle: VoiceHost,
    speaker: Arc<SpeakerHandle>,
    epoch: u64,
}

impl LiveTtsSink for SpeakerTtsSink {
    fn on_speaking(&self) {
        self.service.update_state(&self.handle, |snap| {
            if snap.mode == VoiceMode::Call {
                snap.phase = VoicePhase::Speaking;
                snap.status = Some(Message::new("voice.state_speaking"));
            }
        });
    }

    fn push(&self, pcm: Vec<i16>) -> bool {
        self.speaker.push(self.epoch, pcm)
    }

    fn has_failed(&self) -> bool {
        self.speaker.has_failed()
    }

    fn drain(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.speaker.drain(self.epoch))
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_live_tts_task(
    service: Arc<AudioService>,
    handle: VoiceHost,
    key: String,
    settings: AudioSettings,
    preconnect: Option<fish::TtsPreconnect>,
    speaker: Arc<SpeakerHandle>,
    asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
    tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
    gen_id: u64,
    cancel: CancellationToken,
) -> (mpsc::UnboundedSender<TtsFeed>, CancellationToken) {
    let (tx, rx) = mpsc::unbounded_channel::<TtsFeed>();
    let tok = cancel.clone();
    let epoch = speaker.current_epoch();
    let sink = SpeakerTtsSink {
        service,
        handle,
        speaker,
        epoch,
    };
    tokio::spawn(run_live_tts_session_with(
        rx,
        sink,
        asr_ctrl_tx,
        tts_done_tx,
        gen_id,
        cancel,
        LIVE_TTS_READ_TIMEOUT_STREAMING,
        LIVE_TTS_READ_TIMEOUT_FINISHING,
        async move {
            match preconnect {
                Some(socket) => socket.start(&key, &settings).await,
                None => fish::connect_tts_live(&key, &settings).await,
            }
        },
    ));
    (tx, tok)
}

#[allow(clippy::too_many_arguments)]
async fn run_live_tts_session_with<S, Fut>(
    mut rx: mpsc::UnboundedReceiver<TtsFeed>,
    tts_sink: S,
    asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
    tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
    gen_id: u64,
    cancel: CancellationToken,
    read_timeout_streaming: Duration,
    read_timeout_finishing: Duration,
    connect_fut: Fut,
) where
    S: LiveTtsSink,
    Fut: std::future::Future<Output = Result<fish::FishWsStream>>,
{
    let ws = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        res = connect_fut => match res {
            Ok(ws) => ws,
            Err(err) => {
                let _ = tts_done_tx.send(TtsTaskEvent::Finished {
                    gen_id,
                    error: Some(err.0),
                    speaker_failed: tts_sink.has_failed(),
                });
                return;
            }
        },
    };

    let (mut sink, mut stream) = ws.split();
    let writer_cancel = cancel.child_token();
    let reader_cancel = cancel.child_token();
    let finish_sent = Arc::new(AtomicBool::new(false));
    let writer_failed = Arc::new(AtomicBool::new(false));

    let w_cancel = writer_cancel.clone();
    let w_reader_cancel = reader_cancel.clone();
    let w_finish = finish_sent.clone();
    let w_failed = writer_failed.clone();
    let writer = tokio::spawn(async move {
        while let Some(item) = tokio::select! {
            biased;
            _ = w_cancel.cancelled() => None,
            msg = rx.recv() => msg,
        } {
            match item {
                TtsFeed::Text { text, flush } => {
                    if let Ok(frame) = fish::encode_tts_text(&text)
                        && sink.send(WsMsg::Binary(frame.into())).await.is_err()
                    {
                        w_failed.store(true, Ordering::Release);
                        w_reader_cancel.cancel();
                        break;
                    }
                    if flush
                        && let Ok(f) = fish::encode_tts_control("flush")
                        && sink.send(WsMsg::Binary(f.into())).await.is_err()
                    {
                        w_failed.store(true, Ordering::Release);
                        w_reader_cancel.cancel();
                        break;
                    }
                }
                TtsFeed::Finish => {
                    w_finish.store(true, Ordering::Release);
                    if let Ok(stop) = fish::encode_tts_control("stop")
                        && sink.send(WsMsg::Binary(stop.into())).await.is_err()
                    {
                        w_failed.store(true, Ordering::Release);
                        w_reader_cancel.cancel();
                    }
                    break;
                }
            }
        }
        if w_cancel.is_cancelled()
            && !w_finish.load(Ordering::Acquire)
            && !w_failed.load(Ordering::Acquire)
            && let Ok(stop) = fish::encode_tts_control("stop")
        {
            let _ = tokio::time::timeout(
                Duration::from_millis(150),
                sink.send(WsMsg::Binary(stop.into())),
            )
            .await;
        }
    });

    let mut carry = None;
    let mut pcm = Vec::with_capacity(4096);
    let mut speaking_announced = false;
    let mut tts_error: Option<Message> = None;

    loop {
        let timeout_dur = if finish_sent.load(Ordering::Acquire) {
            read_timeout_finishing
        } else {
            read_timeout_streaming
        };
        let next = tokio::select! {
            biased;
            _ = reader_cancel.cancelled() => {
                if !cancel.is_cancelled() && writer_failed.load(Ordering::Acquire) {
                    tts_error = Some(Message::new("error.stream_interrupted"));
                }
                break;
            }
            timed = tokio::time::timeout(timeout_dur, stream.next()) => match timed {
                Ok(msg) => msg,
                Err(_) => {
                    tts_error = Some(Message::new("error.network_timeout"));
                    break;
                }
            },
        };
        let Some(frame_res) = next else {
            if !cancel.is_cancelled() {
                tts_error = Some(Message::new("error.stream_interrupted"));
            }
            break;
        };
        let frame = match frame_res {
            Ok(f) => f,
            Err(_) => {
                if !cancel.is_cancelled() {
                    tts_error = Some(Message::new("error.stream_interrupted"));
                }
                break;
            }
        };
        match frame {
            WsMsg::Binary(bin) => match fish::decode_tts_server_frame(&bin) {
                Ok(fish::TtsLiveFrame::Audio(bytes)) if !bytes.is_empty() => {
                    pcm.clear();
                    fish::decode_pcm16_bytes(&bytes, &mut carry, &mut pcm);
                    if !pcm.is_empty() {
                        if !speaking_announced {
                            speaking_announced = true;
                            let _ = asr_ctrl_tx.try_send(AsrCtrl::AgentSpeaking(true));
                            tts_sink.on_speaking();
                        }
                        if !tts_sink.push(pcm.clone()) {
                            break;
                        }
                    }
                }
                Ok(fish::TtsLiveFrame::Audio(_)) => {}
                Ok(fish::TtsLiveFrame::Finished) => break,
                Ok(fish::TtsLiveFrame::Error(msg)) => {
                    tts_error = Some(Message::new(if fish::is_voice_not_found_error(&msg) {
                        "error.voice_not_found"
                    } else {
                        "error.provider_stream"
                    }));
                    break;
                }
                Err(_) => {
                    tts_error = Some(Message::new("error.stream_event"));
                    break;
                }
            },
            WsMsg::Close(_) => {
                if !cancel.is_cancelled() {
                    tts_error = Some(Message::new("error.stream_interrupted"));
                }
                break;
            }
            WsMsg::Ping(_) | WsMsg::Pong(_) => continue,
            _ => {}
        }
    }

    // Never block waiting for the LLM if the reader exited early on error/timeout/close
    writer_cancel.cancel();
    let _ = tokio::time::timeout(Duration::from_millis(250), writer).await;

    if !cancel.is_cancelled() {
        if speaking_announced && tts_error.is_none() && !tts_sink.has_failed() {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {}
                _ = tts_sink.drain() => {}
            }
        }
        if !cancel.is_cancelled() {
            let speaker_failed = tts_sink.has_failed();
            if speaking_announced {
                let _ = asr_ctrl_tx.try_send(AsrCtrl::AgentSpeaking(false));
            }
            let _ = tts_done_tx.send(TtsTaskEvent::Finished {
                gen_id,
                error: tts_error,
                speaker_failed,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    struct MockTtsSink {
        speaking_called: Arc<AtomicBool>,
        failed: Arc<AtomicBool>,
        pushed_samples: Arc<AtomicU64>,
        fail_on_drain: bool,
        drain_entered: Option<Arc<tokio::sync::Notify>>,
        drain_release: Option<Arc<tokio::sync::Notify>>,
    }

    impl MockTtsSink {
        fn new(
            speaking_called: Arc<AtomicBool>,
            failed: Arc<AtomicBool>,
            pushed_samples: Arc<AtomicU64>,
        ) -> Self {
            Self {
                speaking_called,
                failed,
                pushed_samples,
                fail_on_drain: false,
                drain_entered: None,
                drain_release: None,
            }
        }
    }

    impl LiveTtsSink for MockTtsSink {
        fn on_speaking(&self) {
            self.speaking_called.store(true, Ordering::Release);
        }

        fn push(&self, pcm: Vec<i16>) -> bool {
            if self.failed.load(Ordering::Acquire) {
                return false;
            }
            self.pushed_samples
                .fetch_add(pcm.len() as u64, Ordering::Relaxed);
            true
        }

        fn has_failed(&self) -> bool {
            self.failed.load(Ordering::Acquire)
        }

        fn drain(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
            Box::pin(async move {
                if let Some(entered) = &self.drain_entered {
                    entered.notify_waiters();
                }
                if let Some(release) = &self.drain_release {
                    release.notified().await;
                }
                if self.fail_on_drain {
                    self.failed.store(true, Ordering::Release);
                }
            })
        }
    }

    #[test]
    fn live_tts_error_ws_close_and_timeout_recover_without_writer_deadlock() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Helper to build a tiny msgpack fixmap of string->string pairs
            let msgpack_str_map = |pairs: &[(&str, &str)]| -> Vec<u8> {
                let mut out = vec![0x80u8 | (pairs.len() as u8)];
                for &(k, v) in pairs {
                    out.push(0xa0 | (k.len() as u8));
                    out.extend_from_slice(k.as_bytes());
                    out.push(0xa0 | (v.len() as u8));
                    out.extend_from_slice(v.as_bytes());
                }
                out
            };

            // Case 1: Server sends finish(reason="error") BEFORE any audio while TtsFeed tx stays open
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let finish_err_frame = msgpack_str_map(&[("event", "finish"), ("reason", "error")]);
            let srv = tokio::spawn(async move {
                if let Ok((stream, _)) = listener.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(finish_err_frame.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx, feed_rx) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx, _asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx, mut done_rx) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let sink = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let cancel = CancellationToken::new();
            let task = tokio::spawn(run_live_tts_session_with(
                feed_rx,
                sink,
                asr_ctrl_tx,
                done_tx,
                7,
                cancel,
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
                    Ok(ws)
                },
            ));
            // Keep feed_tx alive (simulating an LLM still streaming): task MUST exit promptly without deadlocking on writer.await!
            let _keep_alive = feed_tx;
            let ev = tokio::time::timeout(Duration::from_secs(2), done_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                TtsTaskEvent::Finished {
                    gen_id,
                    error,
                    speaker_failed,
                } => {
                    assert_eq!(gen_id, 7);
                    assert!(!speaker_failed);
                    assert_eq!(error.unwrap().key, "error.provider_stream");
                }
            }
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap();
            srv.abort();

            // Case 2: Server sends audio then abrupt Close -> agent_speaking(true) then (false) + stream_interrupted
            let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url2 = format!("ws://{}", listener2.local_addr().unwrap());
            // MessagePack fixmap: {"event": "audio", "audio": bin8([1,0,2,0])}
            let mut audio_frame = vec![0x82u8];
            audio_frame.push(0xa5);
            audio_frame.extend_from_slice(b"event");
            audio_frame.push(0xa5);
            audio_frame.extend_from_slice(b"audio");
            audio_frame.push(0xa5);
            audio_frame.extend_from_slice(b"audio");
            audio_frame.push(0xc4);
            audio_frame.push(4);
            audio_frame.extend_from_slice(&[1, 0, 2, 0]);
            let srv2 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener2.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(audio_frame.into())).await;
                    let _ = ws.close(None).await;
                }
            });
            let (feed_tx2, feed_rx2) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx2, mut asr_ctrl_rx2) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx2, mut done_rx2) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let speaking2 = Arc::new(AtomicBool::new(false));
            let sink2 = MockTtsSink::new(
                speaking2.clone(),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let task2 = tokio::spawn(run_live_tts_session_with(
                feed_rx2,
                sink2,
                asr_ctrl_tx2,
                done_tx2,
                8,
                CancellationToken::new(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url2).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive2 = feed_tx2;
            let ev2 = tokio::time::timeout(Duration::from_secs(2), done_rx2.recv())
                .await
                .unwrap()
                .unwrap();
            match ev2 {
                TtsTaskEvent::Finished { gen_id, error, .. } => {
                    assert_eq!(gen_id, 8);
                    assert_eq!(error.unwrap().key, "error.stream_interrupted");
                }
            }
            assert!(speaking2.load(Ordering::Acquire));
            assert!(matches!(
                asr_ctrl_rx2.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(true))
            ));
            assert!(matches!(
                asr_ctrl_rx2.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(false))
            ));
            tokio::time::timeout(Duration::from_secs(2), task2)
                .await
                .unwrap()
                .unwrap();
            srv2.abort();

            // Case 3: Stalled socket hits read timeout -> error.network_timeout
            let listener3 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url3 = format!("ws://{}", listener3.local_addr().unwrap());
            let srv3 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener3.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    while ws.next().await.is_some() {}
                }
            });
            let (feed_tx3, feed_rx3) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx3, _asr_ctrl_rx3) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx3, mut done_rx3) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let sink3 = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let task3 = tokio::spawn(run_live_tts_session_with(
                feed_rx3,
                sink3,
                asr_ctrl_tx3,
                done_tx3,
                9,
                CancellationToken::new(),
                Duration::from_millis(120),
                Duration::from_millis(120),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url3).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive3 = feed_tx3;
            let ev3 = tokio::time::timeout(Duration::from_secs(2), done_rx3.recv())
                .await
                .unwrap()
                .unwrap();
            match ev3 {
                TtsTaskEvent::Finished { gen_id, error, .. } => {
                    assert_eq!(gen_id, 9);
                    assert_eq!(error.unwrap().key, "error.network_timeout");
                }
            }
            tokio::time::timeout(Duration::from_secs(2), task3)
                .await
                .unwrap()
                .unwrap();
            srv3.abort();

            // Case 4: Server sends Fish AsyncAPI errorEvent {"event":"error","error":"Reference not found"}
            let listener4 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url4 = format!("ws://{}", listener4.local_addr().unwrap());
            let ref_err_frame =
                msgpack_str_map(&[("event", "error"), ("error", "Reference not found")]);
            let srv4 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener4.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(ref_err_frame.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx4, feed_rx4) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx4, _asr_ctrl_rx4) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx4, mut done_rx4) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let sink4 = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let task4 = tokio::spawn(run_live_tts_session_with(
                feed_rx4,
                sink4,
                asr_ctrl_tx4,
                done_tx4,
                12,
                CancellationToken::new(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url4).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive4 = feed_tx4;
            let ev4 = tokio::time::timeout(Duration::from_secs(2), done_rx4.recv())
                .await
                .unwrap()
                .unwrap();
            match ev4 {
                TtsTaskEvent::Finished { gen_id, error, .. } => {
                    assert_eq!(gen_id, 12);
                    assert_eq!(error.unwrap().key, "error.voice_not_found");
                }
            }
            tokio::time::timeout(Duration::from_secs(2), task4)
                .await
                .unwrap()
                .unwrap();
            srv4.abort();
        });
    }

    #[test]
    fn live_tts_reports_speaker_failure_during_drain_and_aborts_on_cancel() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let msgpack_str_map = |pairs: &[(&str, &str)]| -> Vec<u8> {
                let mut out = vec![0x80u8 | (pairs.len() as u8)];
                for &(k, v) in pairs {
                    out.push(0xa0 | (k.len() as u8));
                    out.extend_from_slice(k.as_bytes());
                    out.push(0xa0 | (v.len() as u8));
                    out.extend_from_slice(v.as_bytes());
                }
                out
            };
            let make_audio_frame = || -> Vec<u8> {
                let mut f = vec![0x82u8];
                f.push(0xa5);
                f.extend_from_slice(b"event");
                f.push(0xa5);
                f.extend_from_slice(b"audio");
                f.push(0xa5);
                f.extend_from_slice(b"audio");
                f.push(0xc4);
                f.push(4);
                f.extend_from_slice(&[1, 0, 2, 0]);
                f
            };
            let finish_stop_frame = msgpack_str_map(&[("event", "finish"), ("reason", "stop")]);

            // Case 1: Speaker fails DURING drain().await after WS already sent finish(stop)
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let audio_frame = make_audio_frame();
            let finish_frame = finish_stop_frame.clone();
            let srv = tokio::spawn(async move {
                if let Ok((stream, _)) = listener.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(audio_frame.into())).await;
                    let _ = ws.send(WsMsg::Binary(finish_frame.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx, feed_rx) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx, mut asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx, mut done_rx) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let mut sink = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            sink.fail_on_drain = true;
            let task = tokio::spawn(run_live_tts_session_with(
                feed_rx,
                sink,
                asr_ctrl_tx,
                done_tx,
                10,
                CancellationToken::new(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive = feed_tx;
            let ev = tokio::time::timeout(Duration::from_secs(2), done_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                TtsTaskEvent::Finished {
                    gen_id,
                    error,
                    speaker_failed,
                } => {
                    assert_eq!(gen_id, 10);
                    assert!(error.is_none());
                    assert!(
                        speaker_failed,
                        "speaker failure occurring during drain().await must be reported"
                    );
                }
            }
            assert!(matches!(
                asr_ctrl_rx.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(true))
            ));
            assert!(matches!(
                asr_ctrl_rx.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(false))
            ));
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap();
            srv.abort();

            // Case 2: Cancellation mid-drain exits promptly without duplicate AgentSpeaking(false) or Finished
            let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url2 = format!("ws://{}", listener2.local_addr().unwrap());
            let audio_frame2 = make_audio_frame();
            let finish_frame2 = finish_stop_frame;
            let srv2 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener2.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(audio_frame2.into())).await;
                    let _ = ws.send(WsMsg::Binary(finish_frame2.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx2, feed_rx2) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx2, mut asr_ctrl_rx2) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx2, mut done_rx2) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let drain_entered = Arc::new(tokio::sync::Notify::new());
            let drain_release = Arc::new(tokio::sync::Notify::new());
            let mut sink2 = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            sink2.drain_entered = Some(drain_entered.clone());
            sink2.drain_release = Some(drain_release);
            let cancel2 = CancellationToken::new();
            let task2 = tokio::spawn(run_live_tts_session_with(
                feed_rx2,
                sink2,
                asr_ctrl_tx2,
                done_tx2,
                11,
                cancel2.clone(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url2).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive2 = feed_tx2;
            tokio::time::timeout(Duration::from_secs(2), drain_entered.notified())
                .await
                .unwrap();
            cancel2.cancel();
            tokio::time::timeout(Duration::from_secs(2), task2)
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                asr_ctrl_rx2.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(true))
            ));
            assert!(asr_ctrl_rx2.try_recv().is_err());
            assert!(done_rx2.try_recv().is_err());
            srv2.abort();
        });
    }
}
