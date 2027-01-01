//! The events of the calendar (`calendar.ts`). `macos-calendar` reads them, and only when the person
//! turned it on. Never write a title, a name or an address into a log.

use crate::works::Works;
use openstyle_providers::js;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, time::Duration};
use tokio::process::Command;

const LIMIT: Duration = Duration::from_secs(3);
/// The person answers the question of macOS.
const ANSWER: Duration = Duration::from_secs(120);
/// An event that starts so soon counts as the one of now.
const SOON: i64 = 5 * 60_000;

/// What macOS allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    NotDetermined,
    Restricted,
    Denied,
    FullAccess,
    WriteOnly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guest {
    pub name: String,
    pub email: String,
    pub is_organizer: bool,
}

/// Times are milliseconds since 1970.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    /// Of the video call.
    pub url: Option<String>,
    pub attendees: Vec<Guest>,
    pub is_all_day: bool,
}

/// Days since 1970 of a date, and back. From "chrono-Compatible Low-Level Date Algorithms".
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + i64::from(month <= 2), month, day)
}

/// "2026-12-31T22:00:00.000Z"
pub fn iso(ms: i64) -> String {
    let (year, month, day) = date(ms.div_euclid(86_400_000));
    let ms = ms.rem_euclid(86_400_000);
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    format!(
        "{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{:03}Z",
        ms % 1000
    )
}

/// Only the form that the helper writes: UTC, with or without milliseconds.
fn time(text: &str) -> Option<i64> {
    let (day, time) = text.strip_suffix('Z')?.split_once('T')?;
    let numbers = |text: &str, by: char| -> Option<[i64; 3]> {
        let good = |p: &str| {
            p.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| p.parse().ok())?
        };
        let all: Option<Vec<i64>> = text.split(by).map(good).collect();
        all?.try_into().ok()
    };
    let [year, month, day] = numbers(day, '-')?;
    let (time, part) = time.split_once('.').unwrap_or((time, "0"));
    let [h, m, s] = numbers(time, ':')?;
    let part: i64 = format!("{part:0<3}").get(..3)?.parse().ok()?;
    let good = (1..=12).contains(&month) && (1..=31).contains(&day) && h < 24 && m < 60 && s < 60;
    good.then(|| days(year, month, day) * 86_400_000 + ((h * 60 + m) * 60 + s) * 1000 + part)
}

fn event(value: &Value) -> Option<Event> {
    let text = |value: &Value| value.as_str().unwrap_or("").to_owned();
    let guests = value["attendees"].as_array().into_iter().flatten();
    let guests = guests.filter(|g| g.is_object() || g.is_array());
    Some(Event {
        id: Some(text(&value["id"])).filter(|id| !id.is_empty())?,
        title: text(&value["title"]),
        start: time(value["start"].as_str()?)?,
        end: time(value["end"].as_str()?)?,
        url: value["meetingUrl"].as_str().map(Into::into),
        attendees: guests
            .map(|g| Guest {
                name: text(&g["name"]),
                email: text(&g["email"]),
                is_organizer: g["isOrganizer"] == true,
            })
            .collect(),
        is_all_day: value["isAllDay"] == true,
    })
}

/// The answer of the helper. The events are `None` without the permission.
pub fn parse(output: &str) -> Option<(Access, Option<Vec<Event>>)> {
    let all: Value = serde_json::from_str(output).ok()?;
    let access = Access::deserialize(&all["status"]).ok()?;
    let events = all["events"].as_array();
    let events = events.filter(|_| access == Access::FullAccess);
    Some((access, events.map(|e| e.iter().filter_map(event).collect())))
}

/// The event that runs now: one that has started before one that starts soon, then one with a call or
/// with several persons, then the latest start.
pub fn current(events: &[Event], now: i64) -> Option<&Event> {
    // Of two equal ones the first, and `max_by_key` gives the last.
    let open = events
        .iter()
        .filter(|e| !e.is_all_day && e.end > now && e.start <= now + SOON);
    open.rev().max_by_key(|e| {
        let meets = e.url.as_ref().is_some_and(|u| !u.is_empty()) || e.attendees.len() > 1;
        (e.start <= now, meets, e.start, std::cmp::Reverse(&e.id))
    })
}

impl Event {
    /// Fits the event into the limits of the database, so that a huge invitation never stops a start.
    pub fn clamp(mut self) -> Self {
        let cut = |text: &mut String, most| *text = js::first(text, most).into();
        cut(&mut self.title, 512);
        self.url = self.url.filter(|u| !u.is_empty() && js::len(u) <= 2048);
        self.attendees.truncate(200);
        for guest in &mut self.attendees {
            cut(&mut guest.name, 200);
            cut(&mut guest.email, 320);
        }
        self
    }
}

/// Why there are no events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// macOS does not allow it.
    Refused,
    /// The helper does not work, or does not answer in time.
    Silent,
}

async fn ask(
    works: &Works,
    helper: &Path,
    args: &[&str],
    limit: Duration,
) -> Option<(Access, Option<Vec<Event>>)> {
    let mut command = Command::new(helper);
    let output = works.output(command.args(args));
    let (_, output) = tokio::time::timeout(limit, output).await.ok()?.ok()?;
    parse(&String::from_utf8(output).ok()?)
}

/// `question`: macOS asks the person, when it has not asked before. Else it shows nothing. `None`: the
/// helper does not work.
pub async fn access(works: &Works, helper: &Path, question: bool) -> Option<Access> {
    let answer = match question {
        true => ask(works, helper, &["request"], ANSWER).await,
        false => ask(works, helper, &["status"], LIMIT).await,
    };
    Some(answer?.0)
}

/// The events between two times, by their start.
pub async fn events(works: &Works, helper: &Path, from: i64, to: i64) -> Result<Vec<Event>, Fault> {
    let args = ["events", "--from", &iso(from), "--to", &iso(to)];
    let answer = ask(works, helper, &args, LIMIT).await;
    let (access, events) = answer.ok_or(Fault::Silent)?;
    let mut events = events.ok_or(match access {
        Access::FullAccess => Fault::Silent,
        _ => Fault::Refused,
    })?;
    events.retain(|e| !e.is_all_day);
    events.sort_by_key(|e| e.start);
    Ok(events)
}

/// The event for a recording that starts now.
pub async fn now(works: &Works, helper: &Path, now: i64) -> Option<Event> {
    // The helper gives each event that touches this time.
    let events = events(works, helper, now, now + SOON).await.ok()?;
    current(&events, now).cloned().map(Event::clamp)
}
