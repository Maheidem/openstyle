//! Sends a question to a language model and checks the answer (`llm/gateway.ts`, `llm/call-unit.ts`). One
//! question is at most two requests. Each request leaves a record, also after a fault and a cancel.

use crate::{
    data::LlmModel,
    format::Format,
    http::{self, Endpoint, Error, Http},
    lanes::{Lanes, Place as Taken},
    local::{Keep, Programs},
    pool::{self, Shared},
    profile::{Mode, Profile},
    sampling::Resolved,
    structured::{self, Ask, Change, Fault, Heard, Turn, Usage},
    talk::{Ended, Talk},
};
use openstyle_model::secrets::hide;
use reqwest::{StatusCode, header::HeaderMap};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;

/// The model of one step, with all that a request needs.
#[derive(Clone, Debug)]
pub struct Target {
    pub profile: Profile,
    pub values: Resolved,
    /// `None` for a local model, and for a provider without its key.
    pub endpoint: Option<Endpoint>,
    pub keep: Keep,
    /// For one answer.
    pub limit: Duration,
}

/// One question.
pub struct Unit<'a> {
    /// Its name in the record: `chunk:3`.
    pub key: &'a str,
    pub node: &'a str,
    pub system: &'a str,
    pub turns: &'a [Turn],
    pub format: &'a Format,
    pub most: u32,
}

/// Why the work ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Halt {
    #[default]
    No,
    /// The person wants it.
    Cancelled,
    /// The run took too long.
    Deadline,
}

/// A good answer.
#[derive(Clone, Debug)]
pub struct Answer {
    /// In its format.
    pub value: Value,
    pub finish_raw: String,
    pub row: Option<(i64, i64)>,
    pub usage: Usage,
    /// The model that answered.
    pub model: String,
}

/// One request, after its end.
#[derive(Clone, Debug)]
pub struct Record {
    pub key: String,
    pub node: String,
    /// The fault of the first try, when this is the second one.
    pub again: Option<&'static str>,
    pub provider: String,
    pub requested: String,
    pub messages: Value,
    pub schema: (&'static str, i64, Value),
    pub params: Value,
    /// `None`: no answer came.
    pub heard: Option<Heard>,
    pub parsed: Option<Value>,
    pub queued_ms: i64,
    pub latency_ms: i64,
    /// Its kind and its text.
    pub fault: Option<(&'static str, String)>,
    pub started_at: i64,
    pub finished_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Line,
    Works,
}

/// Tells the run that a question is in this state, until this value goes, also after a cancel.
struct Tells<'a, R: Run>(&'a R, Place);

impl<'a, R: Run> Tells<'a, R> {
    fn new(run: &'a R, place: Place) -> Self {
        run.place(place, true);
        Self(run, place)
    }
}

impl<R: Run> Drop for Tells<'_, R> {
    fn drop(&mut self) {
        self.0.place(self.1, false);
    }
}

/// The run that asks.
pub trait Run: Sync {
    /// Ends when no dictation needs this Mac.
    fn calm(&self) -> impl Future<Output = ()> + Send;
    /// Something went wrong that all other questions of the run would also meet.
    fn stopped(&self) -> bool;
    fn stop(&self, kind: &'static str);
    /// Before each request.
    fn starts(&self, key: &str);
    /// A question stands in line (`Line`), or it has its place (`Works`). `true` at the start, `false` at the end.
    fn place(&self, place: Place, on: bool);
    /// The id of the row and the number of the try. `None`: it could not be written.
    fn ends(&self, record: Record) -> Option<(i64, i64)>;
    /// The answer that this question got before the app stopped.
    fn finished(&self, key: &str) -> Option<Answer>;
}

pub struct Gateway {
    http: Http,
    pool: Shared,
    lanes: Arc<Lanes>,
    /// Models that refused a way to tell the format. The next one that works.
    modes: Mutex<HashMap<String, Mode>>,
    /// Steps of a model that need the raw completion of llama.cpp.
    raw: Mutex<HashSet<String>>,
    /// When to ask models.dev again, and what it said.
    registry: tokio::sync::Mutex<Option<(Instant, Option<Arc<Value>>)>>,
    /// `None`: nothing may go out.
    registry_url: Option<String>,
}

type Sent = (StatusCode, HeaderMap, String);

fn lock<T>(of: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as i64)
}

/// Waits for a reason to end. Without one it waits for ever.
async fn halted(halt: &watch::Receiver<Halt>) -> Halt {
    let mut halt = halt.clone();
    let found = halt.wait_for(|h| *h != Halt::No).await.map(|h| *h);
    match found {
        Ok(reason) => reason,
        Err(_) => std::future::pending().await,
    }
}

/// `cancelled` and `late`: what to say for each reason.
fn ended(reason: Halt, cancelled: &str, late: &str) -> Box<Fault> {
    Box::new(match reason {
        Halt::Deadline => Fault::new("deadline_exceeded", late),
        _ => Fault::new("cancelled", cancelled),
    })
}

fn not_started(reason: Halt) -> Box<Fault> {
    let cancelled = "The call was cancelled before it started.";
    ended(
        reason,
        cancelled,
        "The run deadline passed before the call started.",
    )
}

/// The person or the memory of this Mac has to change something first. Nothing was sent.
fn setup(error: Error, model: Option<&LlmModel>) -> Box<Fault> {
    let unusable = |reason: &str| {
        Fault::new(
            "model_unavailable",
            format!("No usable AI model ({reason}). Check Settings > Models."),
        )
    };
    let mut fault = match (error, model) {
        // The screen reads the name of the model out of it.
        (Error::Missing(id), Some(m)) => Fault::new(
            "model_missing",
            format!("model_missing|mlx-llm|{id}|{}", m.card.name),
        ),
        (Error::NoRoom(_), _) => unusable("not_enough_memory"),
        (Error::Worker(_), _) => unusable("engine_start_failed"),
        _ => unusable("unsupported_provider"),
    };
    fault.for_all = true;
    fault.into()
}

impl Gateway {
    pub fn new(http: Http, pool: Shared, lanes: Arc<Lanes>, programs: &Programs) -> Self {
        let site = programs.hub.as_deref().unwrap_or("https://models.dev");
        Self {
            http,
            pool,
            lanes,
            modes: Mutex::default(),
            raw: Mutex::default(),
            registry: tokio::sync::Mutex::default(),
            registry_url: (!programs.offline).then(|| format!("{site}/api.json")),
        }
    }

    /// The limits of the cloud models. It asks at most every six hours, and it tells nobody which model
    /// this is for. When models.dev does not answer, it waits five minutes before the next try, and the
    /// older answer stays good. `None`: there is none.
    pub async fn registry(&self) -> Option<Arc<Value>> {
        const FRESH: Duration = Duration::from_secs(6 * 60 * 60);
        const LIMIT: Duration = Duration::from_secs(3);
        const AFTER_A_FAULT: Duration = Duration::from_secs(5 * 60);
        let url = self.registry_url.as_ref()?;
        let mut kept = self.registry.lock().await;
        if let Some((next, all)) = &*kept
            && Instant::now() < *next
        {
            return all.clone();
        }
        // This client follows no redirect, and it takes no endless answer.
        let sent = self.http.once("models.dev", LIMIT, |c| c.get(url)).await;
        let (wait, all) = match sent {
            Ok(all) => (FRESH, Some(Arc::new(all))),
            Err(_) => (AFTER_A_FAULT, kept.take().and_then(|(_, old)| old)),
        };
        *kept = Some((Instant::now() + wait, all.clone()));
        all
    }

    /// The server of the person is there. Any answer counts.
    pub async fn is_there(&self, endpoint: &Endpoint) -> bool {
        const LIMIT: Duration = Duration::from_secs(5);
        let url = format!("{}/models", endpoint.base);
        let send = |c: &reqwest::Client| http::with_key(c.get(&url), endpoint.key.as_deref());
        self.http.send("server", LIMIT, send).await.is_ok()
    }

    fn mode(&self, profile: &Profile) -> Mode {
        let known = lock(&self.modes).get(&key(profile)).copied();
        let ladder = Mode::ladder(&profile.provider);
        let place = |m: Mode| ladder.iter().position(|l| *l == m);
        // Never back up: the registry can have said that a better one does not work.
        known
            .filter(|k| place(*k) > place(profile.mode))
            .unwrap_or(profile.mode)
    }

    /// Asks, and after some faults asks once again. A question that was answered before the app stopped
    /// is not asked again.
    pub async fn ask(
        &self,
        target: &Target,
        unit: &Unit<'_>,
        run: &impl Run,
        halt: &watch::Receiver<Halt>,
    ) -> Result<Answer, Box<Fault>> {
        if let Some(answer) = run.finished(unit.key)
            && let Ok(value) = unit.format.read(&answer.value)
        {
            return Ok(Answer { value, ..answer });
        }
        let first = match self.once(target, unit, run, halt, None).await {
            Err(fault) if fault.retry.is_some() && !run.stopped() => fault,
            result => return result,
        };
        // No place is taken in this wait.
        let wait = first.retry.as_ref().map_or(Duration::ZERO, |r| r.wait);
        tokio::select! {
            biased;
            reason = halted(halt) => {
                let text = "Cancelled during the retry wait.";
                return Err(ended(reason, text, "The run deadline passed during the retry wait."));
            }
            () = tokio::time::sleep(wait) => {}
        }
        self.once(target, unit, run, halt, Some(&first)).await
    }

    async fn once(
        &self,
        target: &Target,
        unit: &Unit<'_>,
        run: &impl Run,
        halt: &watch::Receiver<Halt>,
        before: Option<&Fault>,
    ) -> Result<Answer, Box<Fault>> {
        let profile = &target.profile;
        let provider = &*profile.provider;
        let change = before.and_then(|f| f.retry.as_ref()).map(|r| r.change);
        let mode = self.mode(profile);
        let mut turns = unit.turns.to_vec();
        if let Some(wrong) = before.and_then(|f| f.wrong.as_ref())
            && change == Some(Change::SayWhatWasWrong)
        {
            turns.push(structured::correction(wrong));
        }
        let local = (provider == "local-mlx-llm").then(|| pool::find(&profile.model));
        let local = match local {
            Some(None) => return Err(setup(Error::Missing(profile.model.clone()), None)),
            Some(found) => found,
            None => None,
        };
        let name = match local {
            Some(model) => model.hf_id.clone(),
            None => http::wire_model(provider, &profile.model),
        };
        if local.is_none() && target.endpoint.is_none() {
            return Err(setup(Error::Setup(String::new()), None));
        }
        let step = format!("{}\0{}", key(profile), unit.node);
        let raw = profile.is_server()
            && (change == Some(Change::RawCompletion) || lock(&self.raw).contains(&step));
        let ask = Ask {
            system: unit.system,
            turns: &turns,
            format: unit.format,
            most: unit.most.min(profile.most.unwrap_or(u32::MAX)).max(1),
        };
        let request = structured::request(profile, mode, &name, &target.values, &ask, raw);
        let tokens = structured::tokens(&request.system, &turns);
        if let Some(fault) = structured::too_long(profile, tokens, ask.most) {
            return Err(fault.into());
        }

        let waits = Instant::now();
        let (lane, most) = http::lane(provider, &profile.model, target.endpoint.as_ref());
        let _place = tokio::select! {
            biased;
            reason = halted(halt) => return Err(not_started(reason)),
            place = async {
                let _line = Tells::new(run, Place::Line);
                self.lanes.patient(&lane, most, async || run.calm().await).await
            } => place,
        };
        let _works = Tells::new(run, Place::Works);
        if run.stopped() {
            return Err(not_started(Halt::Cancelled));
        }
        if let Some(model) = local {
            // First the start, which can need a minute. It does not count as a try.
            let start = self.pool.with(model, target.keep, async |_| Ok(()));
            tokio::select! {
                biased;
                reason = halted(halt) => return Err(not_started(reason)),
                started = start => started.map_err(|e| setup(e, local))?,
            }
        }

        run.starts(unit.key);
        let (started_at, starts) = (now(), Instant::now());
        let again = before.is_some();
        let send = self.send(target, local, &name, &request.body, raw);
        let (result, heard) = tokio::select! {
            biased;
            reason = halted(halt) => {
                let late = "The run deadline passed during the call.";
                (Err(ended(reason, "The call was cancelled.", late)), None)
            }
            sent = send => match sent {
                Ok(sent) => self.judge(profile, mode, &name, &ask, sent, again, raw),
                Err(Error::Timeout(..)) => (Err(structured::timeout(profile, again).into()), None),
                Err(_) => (Err(structured::unreachable(again).into()), None),
            },
        };
        if let Some(model) = local.filter(|_| *halt.borrow() != Halt::No) {
            self.pool.stop_abandoned(model).await;
        }
        if raw && result.is_ok() {
            lock(&self.raw).insert(step); // the next question of this step starts there
        }
        if let Err(fault) = &result
            && let Some(lower) = mode.lower(provider)
            && fault.format_refused
        {
            lock(&self.modes).insert(key(profile), lower);
        }
        let mut messages = vec![json!({ "role": "system", "content": request.system })];
        messages.extend(turns.iter().map(Turn::json));
        let (parsed, fault) = match &result {
            Ok(value) => (Some(value.clone()), None),
            Err(f) => (f.rest.clone(), Some((f.kind, f.message.clone()))),
        };
        let row = run.ends(Record {
            key: unit.key.into(),
            node: unit.node.into(),
            again: before.map(|f| f.kind),
            provider: provider.into(),
            requested: name.clone(),
            messages: messages.into(),
            schema: (unit.format.name, unit.format.version, unit.format.schema()),
            params: request.params,
            heard: heard.clone(),
            parsed,
            queued_ms: (starts - waits).as_millis() as i64,
            latency_ms: starts.elapsed().as_millis() as i64,
            fault,
            started_at,
            finished_at: now(),
        });
        let finish_raw = heard.as_ref().and_then(|h| h.finish_raw.clone());
        let usage = heard.as_ref().map(|h| h.usage).unwrap_or_default();
        let model = heard.as_ref().and_then(|h| h.served.as_deref().map(hide));
        let model = model.unwrap_or(name);
        match result {
            Ok(value) => Ok(Answer {
                value,
                finish_raw: finish_raw.unwrap_or_default(),
                row,
                usage,
                model,
            }),
            Err(mut fault) => {
                // Still in its place, so that the next question of the run does not go out.
                if fault.for_all && fault.retry.is_none() {
                    run.stop(fault.kind);
                }
                fault.sent = true;
                fault.row = row;
                fault.usage = usage;
                fault.model = Some(model);
                fault.finish = heard.map(|h| h.finish);
                fault.finish_raw = finish_raw;
                Err(fault)
            }
        }
    }

    /// The next free place of this model, before all work on meetings: the person waits for the answer.
    pub async fn place_for_person(&self, target: &Target) -> Taken {
        let profile = &target.profile;
        let endpoint = target.endpoint.as_ref();
        let (lane, most) = http::lane(&profile.provider, &profile.model, endpoint);
        self.lanes.urgent(&lane, most).await
    }

    /// The name of the model on the wire.
    pub fn wire_name(&self, profile: &Profile) -> Result<String, Error> {
        if profile.provider != "local-mlx-llm" {
            return Ok(http::wire_model(&profile.provider, &profile.model));
        }
        let model = pool::find(&profile.model);
        model
            .map(|m| m.hf_id.clone())
            .ok_or_else(|| Error::Missing(profile.model.clone()))
    }

    /// One answer of a conversation. `hear` gets each new part of its text. A provider that is busy gets two more
    /// tries, but never after the first part. `target.limit`: the longest silence.
    pub async fn talk(
        &self,
        target: &Target,
        talk: &mut Talk,
        mut hear: impl FnMut(&str) + Send,
    ) -> Result<Ended, Error> {
        let provider = &*target.profile.provider;
        let body = talk.body();
        if provider == "local-mlx-llm" {
            let name = &target.profile.model;
            let model = pool::find(name).ok_or_else(|| Error::Missing(name.clone()))?;
            let work = async |port| {
                let url = format!("http://127.0.0.1:{port}/v1{}", talk.path());
                let send = |c: &reqwest::Client| {
                    let request = c.post(&url).bearer_auth("local").json(&body);
                    request.header("X-Openstyle-Prefix-Cache", "on")
                };
                let mut answer = self.http.open(provider, target.limit, send).await?;
                while let Some(part) = answer.next().await? {
                    hear(&talk.push(&part));
                    if talk.is_over() {
                        break;
                    }
                }
                Ok(talk.end())
            };
            return self.pool.long(model, target.keep, work).await;
        }
        let Some(end) = &target.endpoint else {
            return Err(Error::Setup(format!("There is no API key for {provider}.")));
        };
        let none = (provider == "server").then_some("local");
        let key = end.key.as_deref().filter(|k| !k.is_empty()).or(none);
        let url = format!("{}{}", end.base, talk.path());
        let send =
            |c: &reqwest::Client| http::with_chat_key(provider, c.post(&url), key).json(&body);
        let mut tries = 0;
        loop {
            let again = match self.http.open(provider, target.limit, send).await {
                Err(e) if e.passes() => Err(e),
                Err(e) => return Err(e),
                Ok(mut answer) => {
                    while let Some(part) = answer.next().await? {
                        hear(&talk.push(&part));
                        if talk.is_over() {
                            break;
                        }
                    }
                    Ok(talk.end())
                }
            };
            let is_last = tries == 2;
            match again {
                // Some say only in the answer that they are busy.
                Ok(end) if is_last || end.fault.is_none() || end.is_some() => return Ok(end),
                Err(e) if is_last => return Err(e),
                _ => {}
            }
            tries += 1;
            talk.forget();
            self.http.wait(tries).await;
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn judge(
        &self,
        profile: &Profile,
        mode: Mode,
        name: &str,
        ask: &Ask,
        (status, headers, body): Sent,
        again: bool,
        raw: bool,
    ) -> (Result<Value, Box<Fault>>, Option<Heard>) {
        let provider = &*profile.provider;
        if status != StatusCode::OK {
            let header = |name: &str| Some(headers.get(name)?.to_str().ok()?.to_owned());
            let after = structured::retry_after(header);
            let lower = mode.lower(provider).is_some();
            let fault = structured::refusal(profile, status.as_u16(), &body, after, lower, again);
            return (Err(fault.into()), None);
        }
        let answer: Option<Value> = serde_json::from_str(&body).ok();
        let answer = answer.map(|a| {
            if raw {
                structured::completion_answer(a)
            } else {
                a
            }
        });
        let heard = answer
            .as_ref()
            .and_then(|a| structured::hear(provider, mode, name, a));
        let result = match &heard {
            Some(heard) => structured::judge(profile, mode, name, ask, heard, again, raw),
            None => Err(structured::unreadable(profile, answer.as_ref(), again, raw).into()),
        };
        (result, heard)
    }

    async fn send(
        &self,
        target: &Target,
        local: Option<&'static LlmModel>,
        name: &str,
        body: &Value,
        raw: bool,
    ) -> Result<Sent, Error> {
        let provider = &*target.profile.provider;
        let post = async |url: String, key: Option<&str>, body: &Value| {
            self.http
                .send(provider, target.limit, |client| {
                    let request = http::with_chat_key(provider, client.post(url), key).json(body);
                    match local {
                        // The questions of a meeting begin with the same words.
                        Some(_) => request.header("X-Openstyle-Prefix-Cache", "on"),
                        None => request,
                    }
                })
                .await
        };
        let path = http::chat_path(provider, name);
        if let Some(model) = local {
            let work =
                async |port| post(format!("http://127.0.0.1:{port}/v1{path}"), None, body).await;
            return self.pool.long(model, target.keep, work).await;
        }
        let Some(end) = &target.endpoint else {
            return Err(Error::Setup("no address".into()));
        };
        let none = (provider == "server").then_some("local");
        let key = end.key.as_deref().filter(|k| !k.is_empty()).or(none);
        if !raw {
            return post(format!("{}{path}", end.base), key, body).await;
        }
        // llama.cpp itself has the template at its root. A llama-swap has it behind the model.
        let root = end.base.trim_end_matches("/v1");
        let template = structured::template_body(body);
        let mut text = post(format!("{root}/apply-template"), key, &template).await?;
        if text.0 == StatusCode::NOT_FOUND {
            let name: String = form_urlencoded::byte_serialize(name.as_bytes()).collect();
            let name = name.replace('+', "%20");
            let url = format!("{root}/upstream/{name}/apply-template");
            text = post(url, key, &template).await?;
        }
        if text.0 != StatusCode::OK {
            return Ok(text);
        }
        let prompt: Option<Value> = serde_json::from_str(&text.2).ok();
        let prompt = prompt.as_ref().and_then(|p| p["prompt"].as_str());
        let prompt = prompt.ok_or_else(|| Error::Answer("no template".into()))?;
        let body = structured::completion_body(body, prompt);
        post(format!("{root}/v1/completions"), key, &body).await
    }
}

fn key(profile: &Profile) -> String {
    format!("{}|{}", profile.provider, profile.model)
}
