//! What to do when a question or its answer does not fit (`workflow/unit.ts`): first without thoughts, then
//! in two halves, then with more room. And when to give up on the whole run.

use openstyle_model::secrets::hide;
use openstyle_providers::{
    gateway::{Answer, Halt},
    js,
    profile::Profile,
    structured::{Fault, Usage},
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// The room that stays free in the window of a model.
pub const SAFETY: u32 = 256;
/// So many faults of one kind in a row stop the run.
const TOO_MANY: usize = 3;

/// Why a part of a run has no result. The screen and the record show it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub node: String,
    pub unit_key: Option<String>,
    pub kind: String,
    pub finish_reason: Option<String>,
    pub raw_finish_reason: Option<String>,
    pub attempt: Option<i64>,
    /// The rows of its calls. `None`: that one was not sent, or its record is lost.
    pub llm_call_ids: Vec<Option<i64>>,
    pub message: String,
}

/// One line for the record.
pub fn one_line(text: &str) -> String {
    js::first(&js::words(text).join(" "), 200).into()
}

impl Failure {
    /// A fault of the app itself.
    pub fn internal(node: &str, key: Option<&str>, message: &str) -> Self {
        Self {
            node: node.into(),
            unit_key: key.map(Into::into),
            kind: "internal".into(),
            finish_reason: None,
            raw_finish_reason: None,
            attempt: None,
            llm_call_ids: vec![],
            message: one_line(&hide(message)),
        }
    }

    fn of(node: &str, key: &str, fault: &Fault, calls: &[Option<i64>]) -> Self {
        Self {
            kind: fault.kind.into(),
            finish_reason: fault.finish.map(Into::into),
            raw_finish_reason: fault.finish_raw.as_deref().map(hide),
            attempt: fault.row.map(|r| r.1),
            llm_call_ids: calls.to_vec(),
            ..Self::internal(node, Some(key), &fault.message)
        }
    }
}

/// An answer that the limit cut.
#[derive(Clone, Debug)]
pub struct Cut {
    pub text: String,
    pub usage: Usage,
    pub model: Option<String>,
    /// The row of its call.
    pub call: Option<i64>,
}

/// How one question ended.
#[derive(Clone, Debug)]
pub enum End {
    Good(Answer),
    /// `None` with the kind `length`: the question was too long, and there was no answer.
    Failed(Failure, Option<Cut>),
    Cancelled(Failure),
    /// The run stopped before.
    Skipped,
}

/// A question, or a half of one.
#[derive(Clone, Debug)]
pub struct Leaf {
    /// `chunk:3/0` is the first half of `chunk:3`.
    pub key: String,
    /// The places of its texts.
    pub members: Range<usize>,
    pub end: End,
}

/// What the route must know about a step.
pub trait Step {
    fn node(&self) -> &str;
    fn profile(&self) -> &Profile;
    fn tokens(&self, members: &Range<usize>) -> usize;
    /// The smallest half. `input`: the question was too long, and not the answer.
    fn least(&self, input: bool) -> usize;
    /// The room for the answer.
    fn most(&self, members: &Range<usize>, profile: &Profile) -> u32;
    /// The question fits with this much room for its answer.
    fn fits(&self, members: &Range<usize>, most: u32, profile: &Profile) -> bool;
    fn ask(
        &self,
        key: &str,
        members: &Range<usize>,
        profile: &Profile,
        most: u32,
    ) -> impl Future<Output = Result<Answer, Box<Fault>>>;
    fn halt(&self) -> Halt;
    fn stopped(&self) -> bool;
    fn stop(&self, kind: &'static str);
    /// A request without its row in the record.
    fn lost(&self) {}
    /// There is one question more than planned.
    fn split(&self) {}
    fn ended(&self, _leaf: &Leaf) {}
}

/// Two halves of about the same size. `None`: they would be too small.
fn halves(step: &impl Step, members: &Range<usize>, least: usize) -> Option<[Range<usize>; 2]> {
    let all = step.tokens(members) as f64 / 2.0;
    let gap = |cut: &usize| (step.tokens(&(members.start..*cut)) as f64 - all).abs();
    let cuts = members.start + 1..members.end;
    let cut = cuts.min_by(|a, b| gap(a).total_cmp(&gap(b)))?;
    let halves = [members.start..cut, cut..members.end];
    halves
        .iter()
        .all(|h| step.tokens(h) >= least)
        .then_some(halves)
}

/// Asks about all members. The ends are in their order.
pub async fn ask(step: &impl Step, key: &str, members: Range<usize>) -> Vec<Leaf> {
    let mut leaves = vec![];
    let mut open = vec![(key.to_owned(), members)];
    while let Some((key, members)) = open.pop() {
        let end = match one(step, &key, &members).await {
            Ok(end) => end,
            Err([first, second]) => {
                step.split();
                open.push((format!("{key}/1"), second));
                open.push((format!("{key}/0"), first));
                continue;
            }
        };
        let leaf = Leaf { key, members, end };
        step.ended(&leaf);
        leaves.push(leaf);
    }
    leaves
}

/// `Err`: ask about the halves.
async fn one(
    step: &impl Step,
    key: &str,
    members: &Range<usize>,
) -> Result<End, [Range<usize>; 2]> {
    let node = step.node();
    let mut profile = step.profile().clone();
    let mut most = step.most(members, &profile);
    let (mut quiet, mut raised, mut calls) = (false, false, vec![]);
    loop {
        if step.halt() == Halt::Cancelled {
            let fault = Fault::new("cancelled", "Cancelled by user.");
            return Ok(End::Cancelled(Failure::of(node, key, &fault, &calls)));
        }
        if step.stopped() {
            return Ok(End::Skipped);
        }
        let fault = match step.ask(key, members, &profile, most).await {
            Ok(answer) => {
                if answer.row.is_none() {
                    step.lost();
                }
                return Ok(End::Good(answer));
            }
            Err(fault) => fault,
        };
        calls.push(fault.row.map(|r| r.0));
        if fault.sent && fault.row.is_none() {
            step.lost();
        }
        let failure = Failure::of(node, key, &fault, &calls);
        if fault.kind == "cancelled" {
            return Ok(match step.stopped() && step.halt() == Halt::No {
                true => End::Skipped,
                false => End::Cancelled(failure),
            });
        }
        let length = fault.kind == "length";
        let leak = fault.kind == "reasoning_leak" && profile.thinking.on;
        if !length && !leak {
            if fault.for_all {
                step.stop(fault.kind);
            }
            return Ok(End::Failed(failure, None));
        }
        let input = length && fault.input;
        // First: the thoughts took the room.
        if !input && profile.thinking.on && !quiet {
            quiet = true;
            profile = profile.without_thinking();
            most = step.most(members, &profile);
            continue;
        }
        if length {
            if let Some(halves) = halves(step, members, step.least(input)) {
                return Err(halves);
            }
            let more = most.saturating_mul(2).min(profile.most.unwrap_or(u32::MAX));
            if !input && !raised && more > most && step.fits(members, more, &profile) {
                raised = true;
                most = more;
                continue;
            }
        }
        let (usage, model, call) = (fault.usage, fault.model, fault.row.map(|r| r.0));
        let cut = fault.cut.map(|text| Cut {
            text,
            usage,
            model,
            call,
        });
        return Ok(End::Failed(failure, cut));
    }
}

/// A window of an unknown size always fits.
pub fn fits(profile: &Profile, input: usize, most: u32) -> bool {
    let needed = input as u64 + u64::from(most) + u64::from(SAFETY);
    profile.window.is_none_or(|w| needed <= u64::from(w))
}

/// Counts the same faults in a row, so that one cause does not cost a request for each part of a long
/// meeting.
#[derive(Default)]
pub struct Breaker(Option<(String, usize)>);

impl Breaker {
    /// `Some`: stop the run because of this kind.
    pub fn count(&mut self, leaves: &[Leaf]) -> Option<String> {
        if leaves.iter().all(|l| matches!(l.end, End::Good(_))) {
            self.0 = None;
            return None;
        }
        let kind = |leaf: &Leaf| match &leaf.end {
            End::Failed(failure, _) => Some(failure.kind.clone()),
            _ => None,
        };
        // A question with a good half says nothing.
        let kinds: Option<Vec<String>> = leaves.iter().map(kind).collect();
        let kind = kinds?.into_iter().next()?;
        let before = self.0.take().filter(|(k, _)| *k == kind);
        let count = before.map_or(1, |(_, n)| n + 1);
        self.0 = Some((kind.clone(), count));
        (count >= TOO_MANY).then_some(kind)
    }
}
