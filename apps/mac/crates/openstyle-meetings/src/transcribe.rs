//! Sends the pieces of both tracks to the speech model (`transcriber.ts`).

use crate::{
    merge::Channel,
    segmenter::{Chunk, LEAST_VOICED_MS},
    tracks::Open,
};
use openstyle_providers::text::is_vocab_leak;
use std::{
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Duration,
};

/// For a shorter piece, the model writes the vocabulary back and not the few words.
const SHORTEST_WITH_HINT: i64 = 3000;
const TRIES: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ok,
    /// The model did not answer. The person can try it again.
    Failed,
    /// Nobody speaks.
    Empty,
    /// The text was only the vocabulary.
    Filtered,
}

/// The text of one piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub channel: Channel,
    /// In its channel.
    pub index: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: Option<String>,
    pub state: State,
}

pub enum Fault {
    /// Another try can work.
    Again,
    /// No piece can work, for example without the model. The text is for the person.
    Stop(String),
}

/// The speech model of this meeting.
pub trait Ear: Sync {
    /// `hint`: with the vocabulary.
    fn hear(
        &self,
        sound: Vec<u8>,
        hint: bool,
    ) -> impl Future<Output = Result<String, Fault>> + Send;
    /// Waits while a dictation needs the same model.
    fn turn(&self) -> impl Future<Output = ()> + Send;
}

/// One channel with its pieces, in their order.
pub struct Lane {
    pub channel: Channel,
    pub track: Open,
    pub chunks: Vec<Chunk>,
}

impl Lane {
    /// Nobody speaks here, so the model is not asked. For noise it would write "Okay.".
    fn is_silent(&self, chunk: &Chunk) -> bool {
        let no_speech = chunk.speech_spans.as_ref().is_some_and(Vec::is_empty);
        let quiet = chunk.voiced_ms.is_some_and(|ms| ms < LEAST_VOICED_MS);
        no_speech || self.channel == Channel::Mic && quiet
    }

    async fn run(&mut self, work: &Work<'_, impl Ear>) -> Result<(), String> {
        for index in 0..self.chunks.len() {
            if work.cancel.load(Relaxed) {
                break;
            }
            let chunk = self.chunks[index].clone();
            let done = |text, state| Done {
                channel: self.channel,
                index,
                start_ms: chunk.start_ms,
                end_ms: chunk.end_ms,
                text,
                state,
            };
            if self.is_silent(&chunk) {
                (work.done)(done(Some(String::new()), State::Empty));
                continue;
            }
            let sound = self
                .track
                .cut(chunk.start_ms, chunk.end_ms)
                .map_err(|e| e.to_string())?;
            let spoken = match &chunk.speech_spans {
                Some(spans) => spans.iter().map(|s| s.end_ms - s.start_ms).sum(),
                None => chunk.end_ms - chunk.start_ms,
            };
            match work.hear(sound, spoken >= SHORTEST_WITH_HINT).await? {
                Some(text) if text.is_empty() => (work.done)(done(Some(text), State::Empty)),
                Some(text) if is_vocab_leak(&text, work.vocabulary) => {
                    (work.done)(done(None, State::Filtered));
                }
                Some(text) => (work.done)(done(Some(text), State::Ok)),
                None => (work.done)(done(Some(String::new()), State::Failed)),
            }
        }
        Ok(())
    }
}

pub struct Work<'w, E> {
    pub ear: &'w E,
    /// The words that the model got. A text of only these is no speech.
    pub vocabulary: &'w [String],
    /// Asked between two pieces. A piece that is on its way comes to its end.
    pub cancel: &'w AtomicBool,
    /// Before the second try. It doubles for each next one.
    pub wait: Duration,
    pub done: &'w (dyn Fn(Done) + Sync),
}

impl<E: Ear> Work<'_, E> {
    /// `None`: it failed too often.
    async fn hear(&self, sound: Vec<u8>, hint: bool) -> Result<Option<String>, String> {
        for n in 0..TRIES {
            if n > 0 {
                tokio::time::sleep(self.wait * 2u32.pow(n - 1)).await;
            }
            self.ear.turn().await;
            match self.ear.hear(sound.clone(), hint).await {
                Ok(text) => return Ok(Some(text.trim().into())),
                Err(Fault::Again) => {}
                Err(Fault::Stop(text)) => return Err(text),
            }
        }
        Ok(None)
    }

    /// Both channels at the same time, or one after the other. An error is for the person: nothing more
    /// can work.
    pub async fn run(&self, lanes: &mut [Lane], together: bool) -> Result<(), String> {
        match lanes {
            [first, second] if together => {
                let (first, second) = tokio::join!(first.run(self), second.run(self));
                first.and(second)
            }
            lanes => {
                for lane in lanes {
                    lane.run(self).await?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{segmenter::Span, tracks};

    #[test]
    fn where_nobody_speaks() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.wav");
        tracks::Track::create(&file).unwrap().finish().unwrap();
        let silent = |channel, voiced_ms, speech_spans| {
            let track = tracks::open(&file).unwrap();
            let lane = Lane {
                channel,
                track,
                chunks: vec![],
            };
            lane.is_silent(&Chunk {
                start_ms: 0,
                end_ms: 900,
                speaker: None,
                voiced_ms,
                speech_spans,
            })
        };
        let speech = || {
            Some(vec![Span {
                start_ms: 0,
                end_ms: 5,
            }])
        };
        for channel in [Channel::Mic, Channel::System] {
            assert!(silent(channel, Some(900), Some(vec![])), "no speech found");
            assert!(!silent(channel, Some(60), speech()));
            assert!(!silent(channel, None, None), "nobody knows");
        }
        // Only the microphone has a room with noise.
        assert!(silent(Channel::Mic, Some(40), speech()));
        assert!(!silent(Channel::System, Some(40), speech()));
    }
}
