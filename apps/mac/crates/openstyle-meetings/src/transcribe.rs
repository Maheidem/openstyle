//! Sends the pieces of both tracks to the speech model (`transcriber.ts`).

use crate::{
    merge::Channel,
    segmenter::{Chunk, LEAST_VOICED_MS},
    tracks::Open,
};
use openstyle_providers::{speech::Word, text::is_vocab_leak};
use std::time::Duration;

/// For a shorter piece, the model writes the vocabulary back and not the few words.
const SHORTEST_WITH_HINT: f64 = 3000.0;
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

/// What the model heard.
#[derive(Clone, Debug, Default)]
pub struct Heard {
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub channel: Channel,
    /// In its channel.
    pub index: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: Option<String>,
    pub state: State,
    /// The time of each word, when the lane asked for it.
    pub words: Vec<Word>,
}

/// How one piece ends.
enum End {
    Heard(Heard),
    /// It failed too often.
    Failed,
    /// The model did not get it.
    Cancelled,
}

pub enum Fault {
    /// Another try can work.
    Again,
    /// No piece can work, for example without the model. The text is for the person.
    Stop(String),
}

/// The speech model of this meeting.
pub trait Ear: Sync {
    /// `hint`: with the vocabulary. `words`: also the time of each word.
    fn hear(
        &self,
        sound: Vec<u8>,
        hint: bool,
        words: bool,
    ) -> impl Future<Output = Result<Heard, Fault>> + Send;
    /// Waits while a dictation needs the same model.
    fn turn(&self) -> impl Future<Output = ()> + Send;
}

/// One channel with its pieces, in their order.
pub struct Lane {
    pub channel: Channel,
    pub track: Open,
    /// Ask for the time of each word.
    pub words: bool,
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
            if (work.cancelled)() {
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
                words: vec![],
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
                None => (chunk.end_ms - chunk.start_ms) as f64,
            };
            let hint = spoken >= SHORTEST_WITH_HINT;
            let heard = match work.hear(sound, hint, self.words).await? {
                End::Heard(heard) => heard,
                End::Failed => {
                    (work.done)(done(Some(String::new()), State::Failed));
                    continue;
                }
                End::Cancelled => break,
            };
            let text = heard.text.trim();
            (work.done)(if text.is_empty() {
                done(Some(String::new()), State::Empty)
            } else if is_vocab_leak(text, work.vocabulary) {
                done(None, State::Filtered)
            } else {
                Done {
                    words: heard.words,
                    ..done(Some(text.into()), State::Ok)
                }
            });
        }
        Ok(())
    }
}

pub struct Work<'w, E> {
    pub ear: &'w E,
    /// The words that the model got. A text of only these is no speech.
    pub vocabulary: &'w [String],
    /// Asked before each call of the model. A call that is on its way comes to its end.
    pub cancelled: &'w (dyn Fn() -> bool + Sync),
    /// Before the second try. It doubles for each next one.
    pub wait: Duration,
    pub done: &'w (dyn Fn(Done) + Sync),
}

impl<E: Ear> Work<'_, E> {
    async fn hear(&self, sound: Vec<u8>, hint: bool, words: bool) -> Result<End, String> {
        for n in 0..TRIES {
            if n > 0 {
                if (self.cancelled)() {
                    return Ok(End::Cancelled);
                }
                tokio::time::sleep(self.wait * 2u32.pow(n - 1)).await;
            }
            self.ear.turn().await;
            // Both waits can be long.
            if (self.cancelled)() {
                return Ok(End::Cancelled);
            }
            match self.ear.hear(sound.clone(), hint, words).await {
                Ok(heard) => return Ok(End::Heard(heard)),
                Err(Fault::Again) => {}
                Err(Fault::Stop(text)) => return Err(text),
            }
        }
        Ok(End::Failed)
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
    use crate::{segmenter::Speech, tracks};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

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
                words: false,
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
            Some(vec![Speech {
                start_ms: 0.0,
                end_ms: 5.0,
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

    /// A model that never answers, and a person who cancels in one of the waits.
    struct Waits<'c> {
        cancel: &'c AtomicBool,
        calls: AtomicUsize,
        /// In the wait for a dictation. Else in the pause after a fault.
        in_turn: bool,
    }

    impl Ear for Waits<'_> {
        async fn hear(&self, _: Vec<u8>, _: bool, _: bool) -> Result<Heard, Fault> {
            self.calls.fetch_add(1, Relaxed);
            self.cancel.store(!self.in_turn, Relaxed);
            Err(Fault::Again)
        }
        async fn turn(&self) {
            self.cancel.store(self.in_turn, Relaxed);
        }
    }

    #[tokio::test]
    async fn a_cancel_in_a_wait() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.wav");
        let mut track = tracks::Track::create(&file).unwrap();
        track.push_silence(64_000);
        track.finish().unwrap();
        for (in_turn, wanted) in [(true, 0), (false, 1)] {
            let cancel = AtomicBool::new(false);
            let ear = Waits {
                cancel: &cancel,
                calls: AtomicUsize::new(0),
                in_turn,
            };
            let rows = AtomicUsize::new(0);
            let chunk = |start_ms| Chunk {
                start_ms,
                end_ms: start_ms + 1_000,
                speaker: None,
                voiced_ms: None,
                speech_spans: None,
            };
            let mut lanes = [Lane {
                channel: Channel::System,
                track: tracks::open(&file).unwrap(),
                words: false,
                chunks: vec![chunk(0), chunk(2_000)],
            }];
            let work = Work {
                ear: &ear,
                vocabulary: &[],
                cancelled: &|| cancel.load(Relaxed),
                wait: Duration::from_millis(1),
                done: &|_| _ = rows.fetch_add(1, Relaxed),
            };
            work.run(&mut lanes, true).await.unwrap();
            assert_eq!(
                ear.calls.load(Relaxed),
                wanted,
                "the model gets nothing more"
            );
            assert_eq!(rows.load(Relaxed), 0, "and no piece looks as if it failed");
        }
    }
}
