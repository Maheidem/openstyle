//! What a model writes about a person from the meetings (`person-dossier.ts`). It never gets a voice, only texts.

use super::{folder::About, *};
use openstyle_db::{
    Error as DbError,
    people::{GONE, Person as Who, Profile},
};
use openstyle_meetings::{
    dossier::{self, Input, Item, Meeting, Section},
    names::normalize,
};
use std::collections::HashSet;

const AUTO: &str = "people_dossier_auto_enabled";

fn place(section: ProfileSection) -> usize {
    match section {
        ProfileSection::Expertise => 0,
        ProfileSection::Style => 1,
        ProfileSection::Theirs => 2,
        ProfileSection::Yours => 3,
    }
}

fn gone(profile: &Profile) -> Vec<String> {
    let all: Vec<Value> = serde_json::from_str(&profile.gone).unwrap_or_default();
    all.iter()
        .filter_map(Value::as_str)
        .map(Into::into)
        .collect()
}

/// What the meetings say about a person.
fn input(db: &openstyle_db::Db, person: &Who) -> Result<Input, DbError> {
    let names = crate::people::all_names(person);
    let mut all: Vec<(Meeting, Vec<String>)> = vec![];
    for v in db
        .named_voices()?
        .into_iter()
        .filter(|v| names.contains(&normalize(&v.name)))
    {
        match all.iter_mut().find(|(m, _)| m.id == v.meeting) {
            Some((_, labels)) => labels.push(v.label),
            None => {
                let meeting = Meeting {
                    id: v.meeting,
                    title: v.title,
                    started_at: v.started_at,
                    folder: v.folder,
                    summary: v.summary,
                    quotes: vec![],
                };
                all.push((meeting, vec![v.label]));
            }
        }
    }
    let count = all.len();
    let mut newest = all.split_off(count.saturating_sub(dossier::MEETINGS));
    for (meeting, labels) in &mut newest {
        meeting.quotes = db.quotes(&meeting.id, labels, dossier::QUOTES)?;
    }
    let newest: Vec<Meeting> = newest.into_iter().map(|(m, _)| m).collect();
    let aliases = openstyle_meetings::voices::aliases(&person.aliases);
    Ok(dossier::input(&person.name, &aliases, count, &newest))
}

impl Flow {
    async fn write_profile(&self, person: &Who, target: &Target) -> Result<((), Value), Stop> {
        let broken = |_| stop("internal", "The database does not answer.");
        let (input, owner) = {
            let db = self.core.db();
            let persons = db.persons().map_err(broken)?;
            let owner = crate::people::owner_names(&db, &persons).map_err(broken)?;
            (input(&db, person).map_err(broken)?, owner)
        };
        let mut answer = Value::Null;
        if !input.lines.is_empty() {
            let (own, aliases) = (owner.0.as_deref(), &owner.1);
            let system = dossier::prompt(&person.name, input.count, own, aliases);
            let most = room(&target.profile, dossier::ROOM as usize);
            let words = (&*system, input.lines.join("\n"));
            let format = dossier::format();
            answer = self
                .about(target, ("personDossier", "write"), words, &format, most)
                .await?;
        }
        let db = self.core.db();
        // The notes and the items that went away can have changed while the model wrote.
        let old = db.profile(&person.id).map_err(broken)?.unwrap_or_default();
        let away: HashSet<String> = gone(&old).into_iter().collect();
        let new = match answer.is_null() {
            // Nothing says it any more. The own notes and what the person took away stay.
            true => Profile {
                notes: old.notes,
                gone: old.gone,
                ..Profile::default()
            },
            false => Profile {
                role: dossier::role(&answer),
                sections: Section::ALL
                    .map(|s| json!(dossier::section(&answer, s, &input, &away)).to_string()),
                meetings: input.count as i64,
                ..old
            },
        };
        let counts = json!({"meetings": input.count});
        let new = Profile {
            input_hash: input.hash,
            written_at: (!answer.is_null()).then(now),
            ..new
        };
        let not_saved = |e| match e {
            DbError::Invalid(why) => stop("save_failed", why),
            _ => stop("internal", "The database does not answer."),
        };
        db.save_profile(&person.id, &new, now())
            .map_err(not_saved)?;
        Ok(((), counts))
    }
}

impl Core {
    /// `auto`: not when nothing changed.
    async fn write_profile(self: Arc<Self>, id: String, auto: bool) -> Result<(), CoreError> {
        let turn = self.folders.turn(&id);
        let _turn = turn.lock().await;
        let person = {
            let db = self.db();
            let person = db
                .person(&id)
                .map_err(database)?
                .ok_or_else(|| database(GONE))?;
            let old = db.profile(&id).map_err(database)?;
            let hash = input(&db, &person).map_err(database)?.hash;
            if auto && old.is_some_and(|p| p.input_hash == hash) {
                return Ok(());
            }
            person
        };
        let about = About {
            scope: "person",
            id,
            kind: "personDossier",
            version: 1,
            failed: "person_dossier_failed",
            by: if auto { "auto" } else { "button" },
        };
        let write =
            async move |flow: &Flow, target: &Target| flow.write_profile(&person, target).await;
        self.write_about(about, write).await
    }

    /// The summary of this meeting is new. After a short time a model writes about the persons who were there.
    pub(crate) fn persons_changed(self: &Arc<Self>, meeting: &str) {
        let (core, meeting) = (Arc::downgrade(self), meeting.to_owned());
        let wait = self.folders.wait * 5 / 4;
        let number = self.folders.next(&meeting);
        RT.spawn(async move {
            tokio::time::sleep(wait).await;
            let Some(core) = core
                .upgrade()
                .filter(|c| c.folders.is_last(&meeting, number))
            else {
                return;
            };
            for id in core.persons_of(&meeting).unwrap_or_default() {
                match core.clone().write_profile(id, true).await {
                    Ok(()) | Err(CoreError::Cancelled | CoreError::Setup { .. }) => {}
                    Err(e) => eprintln!("The text about a person was not written: {e}"),
                }
            }
        });
    }

    fn persons_of(&self, meeting: &str) -> Result<Vec<String>, DbError> {
        let db = self.db();
        if db.setting(AUTO)?.as_deref() == Some("false") {
            return Ok(vec![]);
        }
        let names = db.speaker_rows(meeting)?.into_iter().filter_map(|r| r.name);
        let names: HashSet<String> = names
            .map(|n| normalize(&n))
            .filter(|n| !n.is_empty())
            .collect();
        let persons = db.persons_by_row()?.into_iter();
        let there = persons.filter(|p| !crate::people::all_names(p).is_disjoint(&names));
        Ok(there.map(|p| p.id).collect())
    }

    /// Changes the items of one section. `None`: there is no such item any more.
    fn change_items(
        &self,
        id: &str,
        section: ProfileSection,
        change: impl FnOnce(&mut Vec<Item>, &mut Vec<String>) -> Option<()>,
    ) -> Result<(), CoreError> {
        let done = self.db().together(|db| {
            let mut profile = db.profile(id)?.ok_or(GONE)?;
            let (mut all, mut away) = (
                dossier::items(&profile.sections[place(section)]),
                gone(&profile),
            );
            change(&mut all, &mut away).ok_or(DbError::Invalid("This is not there any more."))?;
            profile.sections[place(section)] = json!(all).to_string();
            profile.gone = json!(away).to_string();
            db.save_profile(id, &profile, now())
        });
        done.map_err(database)
    }

    fn profile(&self, id: &str) -> Result<PersonProfile, CoreError> {
        let read = || {
            let db = self.db();
            let person = db.person(id)?.ok_or(GONE)?;
            let (row, input) = (db.profile(id)?.unwrap_or_default(), input(&db, &person)?);
            let [expertise, style, theirs, yours] = &row.sections;
            let items = |json: &str| -> Result<Vec<ProfileItem>, DbError> {
                let one = |i: Item| {
                    let mut meetings = vec![];
                    for m in &i.meeting_ids {
                        let row = db.meeting(m)?;
                        meetings.extend(row.map(|r| ItemMeeting {
                            id: m.clone(),
                            title: r.title,
                            started_at: r.started_at,
                        }));
                    }
                    Ok(ProfileItem {
                        id: i.id,
                        text: i.text,
                        meetings,
                    })
                };
                dossier::items(json).into_iter().map(one).collect()
            };
            Ok(PersonProfile {
                expertise: items(expertise)?,
                style: items(style)?,
                theirs: items(theirs)?,
                yours: items(yours)?,
                is_old: row.written_at.is_some() && row.input_hash != input.hash,
                role: row.role,
                notes: row.notes,
                written_at: row.written_at,
                // Without a meeting, to write again takes the old text away.
                can_write: !input.lines.is_empty() || row.written_at.is_some(),
                is_writing: self.folders.writes(id),
            })
        };
        read().map_err(database)
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// What the app knows about a person.
    pub async fn person_profile(&self, id: String) -> Result<PersonProfile, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || core.profile(&id));
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// A model writes it again. The notes stay, and an item that went away does not come back.
    pub async fn write_person_profile(&self, id: String) -> Result<(), CoreError> {
        self.0.clone().write_profile(id, false).await
    }

    /// Also when it started by itself. What was written before stays.
    pub fn cancel_person_profile(&self, id: String) {
        self.0.folders.cancel(&id, None);
    }

    /// The own notes. No model changes them or reads them.
    pub fn set_person_notes(&self, id: String, text: String) -> Result<(), CoreError> {
        let save = |db: &openstyle_db::Db| {
            db.person(&id)?.ok_or(GONE)?;
            let old = db.profile(&id)?.unwrap_or_default();
            // The notes of two persons can be longer together, and a small change must not cut them.
            let most = js::len(&old.notes).max(4_000);
            let notes = js::first(&text, most).to_owned();
            db.save_profile(&id, &Profile { notes, ..old }, now())
        };
        self.0.db().together(save).map_err(database)
    }

    pub fn change_profile_item(
        &self,
        id: String,
        section: ProfileSection,
        item: String,
        text: String,
    ) -> Result<(), CoreError> {
        let text = js::words(&text).join(" ");
        let text = js::trim(js::first(&text, dossier::TEXT)).to_owned();
        if text.is_empty() {
            return Err(invalid("Write a text."));
        }
        self.0.change_items(&id, section, |all, _| {
            all.iter_mut().find(|i| i.id == item)?.text = text;
            Some(())
        })
    }

    /// It does not come back, also when a model writes again. The answer is the way back for `show_profile_item`.
    pub fn hide_profile_item(
        &self,
        id: String,
        section: ProfileSection,
        item: String,
    ) -> Result<HiddenItem, CoreError> {
        let mut hidden = None;
        self.0.change_items(&id, section, |all, away| {
            let at = all.iter().position(|i| i.id == item)?;
            let item = all.remove(at);
            let key = dossier::key(&item.text);
            let is_new = !away.contains(&key);
            if is_new {
                away.push(key);
            }
            hidden = Some(HiddenItem {
                item: json!(item).to_string(),
                at: at as u32,
                is_new,
            });
            Some(())
        })?;
        hidden.ok_or_else(|| invalid("This is not there any more."))
    }

    /// The person wants it back, at the place where it was.
    pub fn show_profile_item(
        &self,
        id: String,
        section: ProfileSection,
        hidden: HiddenItem,
    ) -> Result<(), CoreError> {
        let item: Item = serde_json::from_str(&hidden.item)
            .map_err(|_| invalid("This is not there any more."))?;
        self.0.change_items(&id, section, |all, away| {
            let key = dossier::key(&item.text);
            if hidden.is_new {
                away.retain(|k| *k != key);
            }
            // A model can have written it again in the meantime.
            if !all.iter().any(|i| dossier::key(&i.text) == key) {
                all.insert((hidden.at as usize).min(all.len()), item);
            }
            Some(())
        })
    }
}
