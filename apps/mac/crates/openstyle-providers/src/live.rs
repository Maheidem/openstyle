//! One recording over a WebSocket: the machine of `stream.rs` with a real connection.

use crate::{
    bias::Hint,
    http::{self, Endpoint, Error, Http},
    speech::Request,
    stream::{self, Protocol, Setup, Step},
};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::{
    sync::mpsc::Receiver,
    time::{Instant, interval_at, sleep_until, timeout, timeout_at},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Error as Socket, Message, client::IntoClientRequest},
};

/// From the start until the provider takes sound: the token, the connection and its first answer.
/// Also for one message that the network does not take.
const READY: Duration = Duration::from_secs(10);

/// The most sound that waits for the provider, as in the Electron app: 50 seconds of the recorder,
/// 1.6 MB. When it is full, the file goes out.
pub const WAITING: usize = 500;

pub enum Sound {
    /// PCM16, 16 kHz mono, 100 to 250 ms.
    Chunk(Vec<u8>),
    /// The person has finished.
    End,
}

/// What one connection needs.
#[derive(Clone)]
pub struct Live<'a> {
    pub provider: &'a str,
    /// Without its provider in front.
    pub model: &'a str,
    pub endpoint: Option<&'a Endpoint>,
    pub languages: &'a [String],
    pub translate: bool,
    pub hint: Option<&'a Hint>,
    pub context: Option<&'a str>,
}

impl<'a> Live<'a> {
    pub fn of(r: &'a Request<'a>) -> Self {
        Self {
            provider: r.provider,
            model: r.model.split_once('/').map_or(r.model, |(_, m)| m),
            endpoint: r.endpoint.as_ref(),
            languages: &[],
            translate: false,
            hint: r.hint,
            context: r.context,
        }
    }

    /// The text of the recording. The sound waits in the channel until the provider can take it, so
    /// the first words are not lost. An error means: send the file.
    pub async fn run(&self, http: &Http, mut sound: Receiver<Sound>) -> Result<String, Error> {
        let late = Instant::now() + READY;
        let endpoint = self.endpoint.ok_or_else(|| self.setup("has no address"))?;
        let key = endpoint.key.as_deref().unwrap_or_default();
        let setup = Setup {
            provider: self.provider,
            model: self.model,
            key,
            languages: self.languages,
            translate: self.translate,
            hint: self.hint,
            context: self.context,
        };
        let mut protocol =
            Protocol::new(&setup).ok_or_else(|| self.setup("has no live connection"))?;
        let path = match self.provider {
            "deepgram" => "/listen",
            "elevenlabs" => "/speech-to-text/realtime",
            "soniox" => "/transcribe-websocket",
            _ => "/realtime",
        };
        let base = endpoint.base.replacen("http", "ws", 1);
        let mut url = stream::address(&format!("{base}{path}"), &setup);
        let header = match self.provider {
            "deepgram" => Some(format!("Token {key}")),
            "openai" => Some(format!("Bearer {key}")),
            "elevenlabs" => {
                let token = timeout_at(late, self.token(http, endpoint, key)).await;
                let token = token.map_err(|_| self.late(READY))??;
                url.query_pairs_mut().append_pair("token", &token);
                None
            }
            _ => None, // Soniox wants the key in the first message
        };
        let request = url.as_str().into_client_request();
        let mut request = request.map_err(|e| self.lost(e))?;
        if let Some(header) = header {
            let header = header.parse().map_err(|_| self.setup("has a wrong key"))?;
            request.headers_mut().insert("authorization", header);
        }
        let connection = timeout_at(late, connect_async(request)).await;
        let connection = connection.map_err(|_| self.late(READY))?;
        let (mut socket, _) = connection.map_err(|e| self.lost(e))?;

        let period = protocol.period().unwrap_or(Duration::from_secs(3600));
        let mut tick = interval_at(Instant::now() + period, period);
        let (mut ready, mut end) = (false, None);
        let mut steps = protocol.opened();
        loop {
            for step in steps.drain(..) {
                let message = match step {
                    Step::Text(text) => Message::text(text),
                    Step::Bytes(bytes) => Message::binary(bytes),
                    Step::Ready => {
                        ready = true;
                        continue;
                    }
                    Step::Partial(_) => continue, // the pill shows no text while the person speaks
                    Step::Final(text) => {
                        let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
                        return Ok(text);
                    }
                    Step::Fault(text) => {
                        let text = http::refusal(&text);
                        // OpenAI writes the key that it refuses. A very short one is in other words.
                        let text = match key.len() {
                            0..8 => text,
                            _ => text.replace(key, "[key]"),
                        };
                        return Err(Error::Answer(format!("{}: {text}", self.provider)));
                    }
                };
                let sent = timeout(READY, socket.send(message)).await;
                sent.map_err(|_| self.late(READY))?
                    .map_err(|e| self.lost(e))?;
            }
            let over = end.unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
            steps = tokio::select! {
                message = socket.next() => match message {
                    Some(Ok(Message::Text(text))) => protocol.message(&text),
                    Some(Ok(Message::Binary(bytes))) => {
                        protocol.message(&String::from_utf8_lossy(&bytes))
                    }
                    Some(Ok(Message::Close(_))) | None => return self.closed(&protocol, end.is_some()),
                    Some(Ok(_)) => vec![],
                    Some(Err(e)) => return self.closed(&protocol, end.is_some()).map_err(|_| self.lost(e)),
                },
                sound = sound.recv(), if ready && end.is_none() => match sound {
                    Some(Sound::Chunk(pcm)) => protocol.audio(&pcm),
                    // A sender that is gone is a cancel. This future goes away with it.
                    Some(Sound::End) | None => {
                        end = Some(Instant::now() + protocol.patience());
                        protocol.commit()
                    }
                },
                _ = tick.tick() => protocol.tick(),
                () = sleep_until(late), if !ready => return Err(self.late(READY)),
                () = sleep_until(over), if end.is_some() => {
                    // There can be a part of the text, but the file has all of it.
                    return Err(self.late(protocol.patience()));
                }
            };
        }
    }

    /// ElevenLabs and Soniox can close the connection instead of a last message.
    fn closed(&self, protocol: &Protocol, ended: bool) -> Result<String, Error> {
        let can = ended && matches!(self.provider, "elevenlabs" | "soniox");
        let rest = protocol.rest().filter(|_| can);
        rest.ok_or_else(|| Error::Unreachable(self.provider.into(), "the connection closed".into()))
    }

    /// The key of ElevenLabs is not for a WebSocket.
    async fn token(&self, http: &Http, endpoint: &Endpoint, key: &str) -> Result<String, Error> {
        let url = format!("{}/single-use-token/realtime_scribe", endpoint.base);
        // Without a length, the real server answers 411.
        let send = |c: &reqwest::Client| {
            let request = c.post(url).header("xi-api-key", key);
            request.header("content-length", "0")
        };
        let answer = http.once(self.provider, READY, send).await?;
        let token = answer["token"].as_str().map(Into::into);
        token.ok_or_else(|| Error::Answer("ElevenLabs gave no token".into()))
    }

    fn setup(&self, what: &str) -> Error {
        Error::Setup(format!("The provider {} {what}.", self.provider))
    }

    fn late(&self, limit: Duration) -> Error {
        Error::Timeout(self.provider.into(), limit)
    }

    /// No text here holds the address: it can have a token.
    fn lost(&self, error: Socket) -> Error {
        match error {
            Socket::Http(response) => {
                let body = response.body().as_deref().unwrap_or_default();
                let body = http::refusal(&String::from_utf8_lossy(body));
                Error::Refused(self.provider.into(), response.status().as_u16(), body)
            }
            other => Error::Unreachable(self.provider.into(), http::refusal(&other.to_string())),
        }
    }
}
