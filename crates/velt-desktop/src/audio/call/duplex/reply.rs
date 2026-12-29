use super::playback::Playback;
use tokio::sync::mpsc;
use velt_core::{
    Error, Result,
    audio::{
        filter::{self, StreamSpeechFilter},
        fish::duplex,
    },
    locale::Language,
};

/// The socket has exactly one writer. Fail a stalled connection instead of
/// accumulating an unlimited backlog of replies or blocking interruptions.
pub(super) struct Replies {
    pub tx: mpsc::Sender<Vec<u8>>,
    pub limit: usize,
}

impl Replies {
    fn send(&self, bytes: Vec<u8>) -> Result<()> {
        self.tx
            .try_send(bytes)
            .map_err(|_| Error::message("error.stream_interrupted"))
    }
}

pub(super) struct Reply {
    pub turn: String,
    pub id: String,
    pub playback: Option<Playback>,
    pub stopped: bool,
    pub heard: String,
    pub sent: bool,
    filter: StreamSpeechFilter,
    language: Language,
}

impl Reply {
    pub fn new(turn: String, serial: u64, language: Language) -> Self {
        Self {
            turn,
            id: format!("r-{serial}"),
            playback: None,
            stopped: false,
            heard: String::new(),
            sent: false,
            // Live 3 expects plain, speakable text.
            filter: StreamSpeechFilter::new(language, false),
            language,
        }
    }

    pub fn cancel(&mut self, out: &Replies) -> Result<()> {
        if self.sent && !self.stopped {
            out.send(duplex::cancel(&self.id)?)?;
        }
        self.playback = None;
        self.stopped = true;
        Ok(())
    }

    pub fn delta(&mut self, out: &Replies, text: &str) -> Result<()> {
        let pieces = self.filter.push_delta(text);
        self.send(out, pieces, false)
    }

    pub fn finish(&mut self, out: &Replies, answer: &str) -> Result<()> {
        let pieces = if self.sent {
            self.filter.finish()
        } else {
            let text = filter::prepare_read_aloud(answer, self.language, false);
            if text.is_empty() {
                return Ok(());
            }
            vec![(text, true)]
        };
        self.send(out, pieces, true)
    }

    fn send(&mut self, out: &Replies, pieces: Vec<(String, bool)>, last: bool) -> Result<()> {
        if pieces.is_empty() && last && self.sent {
            return out.send(duplex::reply(&self.id, "", false, true)?);
        }
        let mut pieces = pieces.into_iter().peekable();
        while let Some((text, flush)) = pieces.next() {
            let mut rest = text.as_str();
            while !rest.is_empty() {
                // The negotiated limit is in UTF-8 bytes.
                let (part, next) = rest.split_at(rest.floor_char_boundary(out.limit));
                let end = next.is_empty();
                out.send(duplex::reply(
                    &self.id,
                    part,
                    end && flush,
                    end && last && pieces.peek().is_none(),
                )?)?;
                self.sent = true;
                rest = next;
            }
        }
        Ok(())
    }
}
