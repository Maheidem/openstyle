//! What `macos-meeting-capture` says: the sound on its output, and one line for each event on its error
//! output (`meeting-capture-protocol.ts`).

use crate::merge::Channel;

/// A frame of the helper holds far less than a second. A longer one means that the stream is broken.
const LONGEST: usize = 1 << 20;

/// Takes the sound apart: one byte for the channel, four for the length, and then the samples.
#[derive(Default)]
pub struct Frames(Vec<u8>);

#[derive(Debug, PartialEq)]
pub struct Broken;

impl Frames {
    /// The frames that are complete now, in their order. After an error the helper must stop.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<(Channel, Vec<u8>)>, Broken> {
        self.0.extend(bytes);
        let (mut out, mut rest) = (vec![], &self.0[..]);
        while let Some((&first, after)) = rest.split_first() {
            let channel = match first {
                b'M' => Channel::Mic,
                b'S' => Channel::System,
                _ => return Err(Broken),
            };
            let Some((length, after)) = after.split_first_chunk() else {
                break;
            };
            let length = u32::from_le_bytes(*length) as usize;
            if length > LONGEST {
                return Err(Broken);
            }
            let Some((sound, after)) = after.split_at_checked(length) else {
                break;
            };
            out.push((channel, sound.to_vec()));
            rest = after;
        }
        let done = self.0.len() - rest.len();
        self.0.drain(..done);
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Ready,
    /// How loud a channel is, from 0 to 1.
    Level(Channel, f64),
    /// The clock of the Mac and the samples of the system channel until then.
    Sync {
        wallclock_ms: f64,
        samples: f64,
    },
    /// So many frames are lost since the start.
    Lost(u64),
    /// The microphone is gone. The other channel goes on.
    MicLost,
    /// The helper ends.
    Fault(String),
    /// For the log only.
    Other,
}

pub fn line(text: &str) -> Line {
    let text = text.trim();
    let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
    let numbers = || -> Option<Vec<f64>> {
        let all = rest.split_whitespace().map(|n| n.parse().ok());
        all.map(|n| n.filter(|n: &f64| n.is_finite())).collect()
    };
    match (word, numbers().as_deref()) {
        ("READY", _) => Line::Ready,
        ("LEVEL", Some([level])) => Line::Level(Channel::System, *level),
        ("LEVEL_MIC", Some([level])) => Line::Level(Channel::Mic, *level),
        ("SYNC", Some([wallclock_ms, _, samples])) => Line::Sync {
            wallclock_ms: *wallclock_ms,
            samples: *samples,
        },
        ("OVERRUN", Some([lost])) => Line::Lost(*lost as u64),
        ("ERR_MIC_LOST", _) => Line::MicLost,
        _ if word.starts_with("ERR_") => Line::Fault(text.into()),
        _ => Line::Other,
    }
}
