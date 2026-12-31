//! The audio frames of `macos-meeting-capture`: one byte for the channel (`M` or `S`), four bytes
//! for the length (little-endian), then 16 kHz mono PCM16.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Mic,
    System,
}

/// The stream lost its place. The caller must stop the helper.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("the audio stream is out of step (byte {channel:#04x}, length {length})")]
pub struct OutOfStep {
    pub channel: u8,
    pub length: usize,
}

const HEADER: usize = 5;
/// About 30 s of audio. The helper sends far less in one frame.
const LONGEST: usize = 1 << 20;

/// Keeps the rest of a frame between two reads of the pipe.
#[derive(Default)]
pub struct Frames(Vec<u8>);

impl Frames {
    pub fn push(
        &mut self,
        bytes: &[u8],
        mut frame: impl FnMut(Channel, Vec<u8>),
    ) -> Result<(), OutOfStep> {
        self.0.extend_from_slice(bytes);
        let mut at = 0;
        while let Some(&first) = self.0.get(at) {
            let channel = match first {
                b'M' => Channel::Mic,
                b'S' => Channel::System,
                channel => return Err(OutOfStep { channel, length: 0 }),
            };
            let Some(length) = self.0.get(at + 1..at + HEADER) else {
                break;
            };
            let length = u32::from_le_bytes(length.try_into().expect("4 bytes")) as usize;
            if length > LONGEST {
                return Err(OutOfStep {
                    channel: first,
                    length,
                });
            }
            let Some(audio) = self.0.get(at + HEADER..at + HEADER + length) else {
                break;
            };
            frame(channel, audio.to_vec());
            at += HEADER + length;
        }
        self.0.drain(..at);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_can_split_at_each_byte() {
        let stream = b"M\x04\0\0\0abcdS\0\0\0\0M\x02\0\0\0xy";
        for size in 1..=stream.len() {
            let (mut frames, mut seen) = (Frames::default(), vec![]);
            for part in stream.chunks(size) {
                frames.push(part, |c, a| seen.push((c, a))).unwrap();
            }
            assert_eq!(
                seen,
                [
                    (Channel::Mic, b"abcd".to_vec()),
                    (Channel::System, vec![]),
                    (Channel::Mic, b"xy".to_vec())
                ]
            );
        }
    }

    #[test]
    fn a_wrong_channel_or_length_is_an_error() {
        let push = |bytes: &[u8]| Frames::default().push(bytes, |_, _| {});
        assert_eq!(push(b"X").unwrap_err().channel, b'X');
        assert!(push(b"M\xff\xff\xff\xff").is_err());
    }
}
