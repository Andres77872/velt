use futures_util::{SinkExt, StreamExt};
use std::{collections::VecDeque, time::Duration};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_util::sync::CancellationToken;
use velt_core::{
    Result,
    audio::{VoiceInputMode, fish},
    locale::Message,
};

const MAX_RECONNECT_BUFFERED_INPUTS: usize = 16; // ~640 ms @ 40 ms frames
const ASR_WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AsrInputMsg {
    Audio { epoch: u64, data: Vec<u8> },
    Finalize { epoch: u64 },
}

impl AsrInputMsg {
    const fn epoch(&self) -> u64 {
        match self {
            Self::Audio { epoch, .. } | Self::Finalize { epoch } => *epoch,
        }
    }
}

pub(super) enum AsrCtrl {
    AgentSpeaking(bool),
}

pub(super) enum AsrBridgeEvent {
    Event(fish::AsrRealtimeEvent),
    Fatal(Message),
}

async fn send_ws_binary(
    ws: &mut fish::FishWsStream,
    bin: Vec<u8>,
    cancel: &CancellationToken,
) -> bool {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => false,
        res = tokio::time::timeout(ASR_WS_SEND_TIMEOUT, ws.send(WsMsg::Binary(bin.into()))) => {
            matches!(res, Ok(Ok(())))
        }
    }
}

async fn send_asr_input(
    ws: &mut fish::FishWsStream,
    msg: &AsrInputMsg,
    cancel: &CancellationToken,
) -> bool {
    let frame = match msg {
        AsrInputMsg::Audio { data, .. } => fish::encode_asr_audio(data),
        AsrInputMsg::Finalize { .. } => fish::encode_asr_control("finalize"),
    };
    match frame {
        Ok(bin) => send_ws_binary(ws, bin, cancel).await,
        Err(_) => true,
    }
}

pub(super) async fn close_asr_ws_gracefully(mut ws: fish::FishWsStream) {
    if let Ok(done) = fish::encode_asr_control("audio_done") {
        let _ = tokio::time::timeout(
            Duration::from_millis(150),
            ws.send(WsMsg::Binary(done.into())),
        )
        .await;
    }
    let _ = tokio::time::timeout(Duration::from_millis(150), ws.close(None)).await;
}

async fn emit_asr_fatal(
    asr_event_tx: &mpsc::Sender<AsrBridgeEvent>,
    cancel: &CancellationToken,
    msg: Message,
) {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {}
        _ = asr_event_tx.send(AsrBridgeEvent::Fatal(msg)) => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_asr_transport(
    key: String,
    initial_mode: VoiceInputMode,
    initial_ws: fish::FishWsStream,
    asr_input_rx: mpsc::Receiver<AsrInputMsg>,
    asr_ctrl_rx: mpsc::Receiver<AsrCtrl>,
    mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
    asr_event_tx: mpsc::Sender<AsrBridgeEvent>,
    cancel: CancellationToken,
) {
    run_asr_transport_with(
        initial_mode,
        initial_ws,
        asr_input_rx,
        asr_ctrl_rx,
        mode_rx,
        asr_event_tx,
        cancel,
        move |manual_ptt| {
            let key = key.clone();
            async move { fish::connect_asr_realtime(&key, manual_ptt).await }
        },
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn run_asr_transport_with<F, Fut>(
    initial_mode: VoiceInputMode,
    initial_ws: fish::FishWsStream,
    mut asr_input_rx: mpsc::Receiver<AsrInputMsg>,
    mut asr_ctrl_rx: mpsc::Receiver<AsrCtrl>,
    mut mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
    asr_event_tx: mpsc::Sender<AsrBridgeEvent>,
    cancel: CancellationToken,
    mut connect_ws: F,
) where
    F: FnMut(bool) -> Fut,
    Fut: std::future::Future<Output = Result<fish::FishWsStream>>,
{
    let mut active_epoch = 0u64;
    let mut active_mode = initial_mode;
    let mut agent_speaking = false;
    let mut mode_closed = false;
    let mut asr_ws = Some(initial_ws);
    let mut keepalive = tokio::time::interval(Duration::from_secs(15));
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let (latest_epoch, latest_mode) = *mode_rx.borrow();
        if asr_ws.is_none() || latest_mode != active_mode || latest_epoch != active_epoch {
            let mut pending_inputs = VecDeque::<AsrInputMsg>::new();
            loop {
                let (target_epoch, target_mode) = *mode_rx.borrow_and_update();
                if asr_ws.is_some() && target_mode == active_mode {
                    active_epoch = target_epoch;
                    break;
                }
                if let Some(old_ws) = asr_ws.take() {
                    close_asr_ws_gracefully(old_ws).await;
                }
                pending_inputs.retain(|msg| msg.epoch() == target_epoch);
                while let Ok(msg) = asr_input_rx.try_recv() {
                    if msg.epoch() == target_epoch {
                        if pending_inputs.len() >= MAX_RECONNECT_BUFFERED_INPUTS {
                            pending_inputs.pop_front();
                        }
                        pending_inputs.push_back(msg);
                    }
                }
                while let Ok(AsrCtrl::AgentSpeaking(speaking)) = asr_ctrl_rx.try_recv() {
                    agent_speaking = speaking;
                }

                let manual_ptt = target_mode == VoiceInputMode::PushToTalk;
                let connect_fut = connect_ws(manual_ptt);
                tokio::pin!(connect_fut);

                let mut superseded = false;
                let connect_res = loop {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return,
                        changed = mode_rx.changed(), if !mode_closed => {
                            match changed {
                                Ok(()) => {
                                    superseded = true;
                                    break None;
                                }
                                Err(_) => {
                                    mode_closed = true;
                                }
                            }
                        }
                        ctrl = asr_ctrl_rx.recv() => {
                            let Some(AsrCtrl::AgentSpeaking(speaking)) = ctrl else {
                                return;
                            };
                            agent_speaking = speaking;
                        }
                        msg = asr_input_rx.recv() => {
                            let Some(msg) = msg else {
                                if !cancel.is_cancelled() {
                                    emit_asr_fatal(
                                        &asr_event_tx,
                                        &cancel,
                                        Message::new("error.audio_device"),
                                    )
                                    .await;
                                }
                                return;
                            };
                            if msg.epoch() == target_epoch {
                                if pending_inputs.len() >= MAX_RECONNECT_BUFFERED_INPUTS {
                                    pending_inputs.pop_front();
                                }
                                pending_inputs.push_back(msg);
                            }
                        }
                        res = &mut connect_fut => break Some(res),
                    }
                };
                if superseded {
                    continue;
                }
                let Some(connect_res) = connect_res else {
                    return;
                };
                match connect_res {
                    Ok(mut new_ws) => {
                        if agent_speaking
                            && let Ok(frame) = fish::encode_asr_agent_speaking(true)
                            && !send_ws_binary(&mut new_ws, frame, &cancel).await
                        {
                            emit_asr_fatal(
                                &asr_event_tx,
                                &cancel,
                                Message::new("error.stream_interrupted"),
                            )
                            .await;
                            return;
                        }
                        while let Some(msg) = pending_inputs.pop_front() {
                            if msg.epoch() == target_epoch
                                && !send_asr_input(&mut new_ws, &msg, &cancel).await
                            {
                                emit_asr_fatal(
                                    &asr_event_tx,
                                    &cancel,
                                    Message::new("error.stream_interrupted"),
                                )
                                .await;
                                return;
                            }
                        }
                        active_epoch = target_epoch;
                        active_mode = target_mode;
                        asr_ws = Some(new_ws);
                        keepalive.reset();
                        break;
                    }
                    Err(err) => {
                        emit_asr_fatal(&asr_event_tx, &cancel, err.0).await;
                        return;
                    }
                }
            }
        }

        let ws = asr_ws.as_mut().expect("active ASR WebSocket");
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                if let Some(old_ws) = asr_ws.take() {
                    close_asr_ws_gracefully(old_ws).await;
                }
                return;
            }
            changed = mode_rx.changed(), if !mode_closed => {
                if changed.is_err() {
                    mode_closed = true;
                }
                // On Ok(()), loop top closes old WS and reconnects with the latest mode.
            }
            ctrl = asr_ctrl_rx.recv() => {
                let Some(AsrCtrl::AgentSpeaking(speaking)) = ctrl else {
                    if let Some(old_ws) = asr_ws.take() {
                        close_asr_ws_gracefully(old_ws).await;
                    }
                    return;
                };
                agent_speaking = speaking;
                if let Ok(frame) = fish::encode_asr_agent_speaking(speaking)
                    && !send_ws_binary(ws, frame, &cancel).await
                {
                    emit_asr_fatal(
                        &asr_event_tx,
                        &cancel,
                        Message::new("error.stream_interrupted"),
                    )
                    .await;
                    return;
                }
            }
            msg = asr_input_rx.recv() => {
                let Some(msg) = msg else {
                    if !cancel.is_cancelled() {
                        emit_asr_fatal(
                            &asr_event_tx,
                            &cancel,
                            Message::new("error.audio_device"),
                        )
                        .await;
                    }
                    return;
                };
                if msg.epoch() != active_epoch {
                    continue;
                }
                if !send_asr_input(ws, &msg, &cancel).await {
                    emit_asr_fatal(
                        &asr_event_tx,
                        &cancel,
                        Message::new("error.stream_interrupted"),
                    )
                    .await;
                    return;
                }
            }
            _ = keepalive.tick() => {
                if let Ok(ka) = fish::encode_asr_control("keepalive")
                    && !send_ws_binary(ws, ka, &cancel).await
                {
                    emit_asr_fatal(
                        &asr_event_tx,
                        &cancel,
                        Message::new("error.stream_interrupted"),
                    )
                    .await;
                    return;
                }
            }
            frame = ws.next() => {
                let Some(frame) = frame else {
                    if !cancel.is_cancelled() {
                        emit_asr_fatal(
                            &asr_event_tx,
                            &cancel,
                            Message::new("error.stream_interrupted"),
                        )
                        .await;
                    }
                    return;
                };
                match frame {
                    Ok(WsMsg::Binary(bin)) => {
                        if let Ok(ev) = fish::decode_asr_server_frame(&bin) {
                            let sent = tokio::select! {
                                biased;
                                _ = cancel.cancelled() => return,
                                res = asr_event_tx.send(AsrBridgeEvent::Event(ev)) => res.is_ok(),
                            };
                            if !sent {
                                return;
                            }
                        }
                    }
                    Ok(WsMsg::Close(_)) | Err(_) => {
                        if !cancel.is_cancelled() {
                            emit_asr_fatal(
                                &asr_event_tx,
                                &cancel,
                                Message::new("error.stream_interrupted"),
                            )
                            .await;
                        }
                        return;
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velt_core::Error;

    #[test]
    fn asr_input_msg_preserves_fifo_order_and_epoch_filtering() {
        let (tx, mut rx) = mpsc::channel::<AsrInputMsg>(8);
        tx.try_send(AsrInputMsg::Audio {
            epoch: 0,
            data: vec![1, 2],
        })
        .unwrap();
        tx.try_send(AsrInputMsg::Finalize { epoch: 0 }).unwrap();
        tx.try_send(AsrInputMsg::Audio {
            epoch: 1,
            data: vec![3, 4],
        })
        .unwrap();
        tx.try_send(AsrInputMsg::Finalize { epoch: 1 }).unwrap();

        let mut received = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            received.push(msg);
        }
        assert_eq!(
            received,
            vec![
                AsrInputMsg::Audio {
                    epoch: 0,
                    data: vec![1, 2],
                },
                AsrInputMsg::Finalize { epoch: 0 },
                AsrInputMsg::Audio {
                    epoch: 1,
                    data: vec![3, 4],
                },
                AsrInputMsg::Finalize { epoch: 1 },
            ]
        );
        let epoch_1: Vec<_> = received.into_iter().filter(|m| m.epoch() == 1).collect();
        assert_eq!(epoch_1.len(), 2);
        assert!(matches!(epoch_1[0], AsrInputMsg::Audio { epoch: 1, .. }));
        assert!(matches!(epoch_1[1], AsrInputMsg::Finalize { epoch: 1 }));
    }

    #[test]
    fn asr_transport_reconnects_on_midcall_mode_switch_restores_speaking_and_drops_stale_epochs() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let ws_url = format!("ws://{addr}");
            let (server_log_tx, mut server_log_rx) =
                mpsc::unbounded_channel::<(usize, String)>();

            let cfg_manual = fish::encode_asr_config(true).unwrap();
            let cfg_auto = fish::encode_asr_config(false).unwrap();
            let spk_true = fish::encode_asr_agent_speaking(true).unwrap();
            let audio_4 = fish::encode_asr_audio(&[7u8; 4]).unwrap();
            let audio_6 = fish::encode_asr_audio(&[9u8; 6]).unwrap();
            let audio_8 = fish::encode_asr_audio(&[5u8; 8]).unwrap();
            let fin_frame = fish::encode_asr_control("finalize").unwrap();
            let done_frame = fish::encode_asr_control("audio_done").unwrap();

            // MessagePack fixmap: {"type": "committed", "text": "Switched to auto"}
            let mut committed_frame = vec![0x82u8];
            for s in ["type", "committed", "text", "Switched to auto"] {
                committed_frame.push(0xa0 | (s.len() as u8));
                committed_frame.extend_from_slice(s.as_bytes());
            }

            // Mock Fish Realtime ASR server accepting multiple sequential WS connections.
            let server = tokio::spawn(async move {
                let mut conn_idx = 0usize;
                while let Ok((stream, _)) = listener.accept().await {
                    let idx = conn_idx;
                    conn_idx += 1;
                    let log_tx = server_log_tx.clone();
                    let cfg_manual = cfg_manual.clone();
                    let cfg_auto = cfg_auto.clone();
                    let spk_true = spk_true.clone();
                    let audio_4 = audio_4.clone();
                    let audio_6 = audio_6.clone();
                    let audio_8 = audio_8.clone();
                    let fin_frame = fin_frame.clone();
                    let done_frame = done_frame.clone();
                    let committed_frame = committed_frame.clone();
                    tokio::spawn(async move {
                        let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                            return;
                        };
                        while let Some(Ok(frame)) = ws.next().await {
                            let WsMsg::Binary(bin) = frame else { continue };
                            let slice = bin.as_ref();
                            let label = if slice == cfg_manual.as_slice() {
                                "config:manual:eager=false"
                            } else if slice == cfg_auto.as_slice() {
                                "config:auto:eager=true"
                            } else if slice == spk_true.as_slice() {
                                "agent_speaking:true"
                            } else if slice == audio_4.as_slice() {
                                "audio:4"
                            } else if slice == audio_6.as_slice() {
                                "audio:6"
                            } else if slice == audio_8.as_slice() {
                                "audio:8"
                            } else if slice == fin_frame.as_slice() {
                                "finalize"
                            } else if slice == done_frame.as_slice() {
                                "audio_done"
                            } else {
                                "other"
                            };
                            let _ = log_tx.send((idx, label.to_owned()));
                            if label == "audio:8" && idx == 1 {
                                let _ = ws
                                    .send(WsMsg::Binary(committed_frame.clone().into()))
                                    .await;
                            }
                            if label == "audio_done" {
                                break;
                            }
                        }
                    });
                }
            });

            let connect_mock = |url: String, manual_ptt: bool| async move {
                let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
                let cfg = fish::encode_asr_config(manual_ptt).unwrap();
                ws.send(WsMsg::Binary(cfg.into())).await.unwrap();
                Ok(ws)
            };

            let initial_ws = connect_mock(ws_url.clone(), true).await.unwrap();
            let (asr_input_tx, asr_input_rx) = mpsc::channel::<AsrInputMsg>(32);
            let (asr_ctrl_tx, asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(16);
            let (mode_tx, mode_rx) = watch::channel((0u64, VoiceInputMode::PushToTalk));
            let (asr_event_tx, mut asr_event_rx) = mpsc::channel::<AsrBridgeEvent>(16);
            let cancel = CancellationToken::new();

            let url_for_reconnect = ws_url.clone();
            let transport = tokio::spawn(run_asr_transport_with(
                VoiceInputMode::PushToTalk,
                initial_ws,
                asr_input_rx,
                asr_ctrl_rx,
                mode_rx,
                asr_event_tx,
                cancel.clone(),
                move |manual_ptt| connect_mock(url_for_reconnect.clone(), manual_ptt),
            ));

            // 1. In PTT mode (epoch 0): send agent_speaking(true), audio, finalize
            asr_ctrl_tx.send(AsrCtrl::AgentSpeaking(true)).await.unwrap();
            asr_input_tx
                .send(AsrInputMsg::Audio {
                    epoch: 0,
                    data: vec![7u8; 4],
                })
                .await
                .unwrap();
            asr_input_tx
                .send(AsrInputMsg::Finalize { epoch: 0 })
                .await
                .unwrap();

            let mut conn0_events = Vec::new();
            while conn0_events.len() < 4 {
                let ev = tokio::time::timeout(Duration::from_secs(2), server_log_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
                conn0_events.push(ev);
            }
            assert_eq!(
                conn0_events,
                vec![
                    (0, "config:manual:eager=false".to_owned()),
                    (0, "agent_speaking:true".to_owned()),
                    (0, "audio:4".to_owned()),
                    (0, "finalize".to_owned()),
                ]
            );

            // 2. Switch mid-call PTT -> Auto (epoch 1), queue stale epoch-0 audio + fresh epoch-1 audio
            mode_tx.send_replace((1, VoiceInputMode::HandsFree));
            asr_input_tx
                .send(AsrInputMsg::Audio {
                    epoch: 0,
                    data: vec![9u8; 6],
                })
                .await
                .unwrap();
            asr_input_tx
                .send(AsrInputMsg::Audio {
                    epoch: 1,
                    data: vec![5u8; 8],
                })
                .await
                .unwrap();

            // Expect Committed event from conn #1
            let bridge = tokio::time::timeout(Duration::from_secs(2), asr_event_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match bridge {
                AsrBridgeEvent::Event(fish::AsrRealtimeEvent::Committed { text, user_turn }) => {
                    assert_eq!(text, "Switched to auto");
                    assert!(user_turn);
                }
                _ => panic!("expected Committed event after Auto reconnect"),
            }

            // Collect server log entries for graceful close of conn #0 and setup of conn #1
            let mut rest = Vec::new();
            while let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(200), server_log_rx.recv()).await
            {
                rest.push(ev);
            }
            assert!(rest.contains(&(0, "audio_done".to_owned())));
            assert!(rest.contains(&(1, "config:auto:eager=true".to_owned())));
            assert!(rest.contains(&(1, "agent_speaking:true".to_owned())));
            assert!(rest.contains(&(1, "audio:8".to_owned())));
            // Stale epoch-0 audio (len 6) must NEVER reach conn #1
            assert!(!rest.contains(&(1, "audio:6".to_owned())));

            cancel.cancel();
            drop(asr_event_rx);
            drop(asr_ctrl_tx);
            tokio::time::timeout(Duration::from_secs(2), transport)
                .await
                .unwrap()
                .unwrap();
            server.abort();
        });
    }

    #[test]
    fn asr_transport_emits_fatal_on_server_close_and_dsp_channel_drop() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Case 1: Server sends WsMsg::Close -> Fatal("error.stream_interrupted")
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let ws_url = format!("ws://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                if let Ok((stream, _)) = listener.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.close(None).await;
                }
            });
            let (ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
            let (_in_tx, in_rx) = mpsc::channel::<AsrInputMsg>(8);
            let (_ctrl_tx, ctrl_rx) = mpsc::channel::<AsrCtrl>(8);
            let (_mode_tx, mode_rx) = watch::channel((0u64, VoiceInputMode::HandsFree));
            let (ev_tx, mut ev_rx) = mpsc::channel::<AsrBridgeEvent>(8);
            let cancel = CancellationToken::new();

            let transport = tokio::spawn(run_asr_transport_with(
                VoiceInputMode::HandsFree,
                ws,
                in_rx,
                ctrl_rx,
                mode_rx,
                ev_tx,
                cancel.clone(),
                |_| async { Err(Error::message("error.network_connect")) },
            ));
            let ev = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                AsrBridgeEvent::Fatal(msg) => assert_eq!(msg.key, "error.stream_interrupted"),
                _ => panic!("expected Fatal on WS Close"),
            }
            tokio::time::timeout(Duration::from_secs(2), transport)
                .await
                .unwrap()
                .unwrap();
            server.abort();

            // Case 2: DSP capture thread drops asr_input_tx -> Fatal("error.audio_device")
            let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let ws_url2 = format!("ws://{}", listener2.local_addr().unwrap());
            let server2 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener2.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    while ws.next().await.is_some() {}
                }
            });
            let (ws2, _) = tokio_tungstenite::connect_async(&ws_url2).await.unwrap();
            let (in_tx2, in_rx2) = mpsc::channel::<AsrInputMsg>(8);
            let (_ctrl_tx2, ctrl_rx2) = mpsc::channel::<AsrCtrl>(8);
            let (_mode_tx2, mode_rx2) = watch::channel((0u64, VoiceInputMode::HandsFree));
            let (ev_tx2, mut ev_rx2) = mpsc::channel::<AsrBridgeEvent>(8);
            let cancel2 = CancellationToken::new();

            let transport2 = tokio::spawn(run_asr_transport_with(
                VoiceInputMode::HandsFree,
                ws2,
                in_rx2,
                ctrl_rx2,
                mode_rx2,
                ev_tx2,
                cancel2,
                |_| async { Err(Error::message("error.network_connect")) },
            ));
            drop(in_tx2);
            let ev2 = tokio::time::timeout(Duration::from_secs(2), ev_rx2.recv())
                .await
                .unwrap()
                .unwrap();
            match ev2 {
                AsrBridgeEvent::Fatal(msg) => assert_eq!(msg.key, "error.audio_device"),
                _ => panic!("expected Fatal error.audio_device on DSP drop"),
            }
            tokio::time::timeout(Duration::from_secs(2), transport2)
                .await
                .unwrap()
                .unwrap();
            server2.abort();
        });
    }
}
