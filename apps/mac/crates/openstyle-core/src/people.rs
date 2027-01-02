//! Persons and their voices (`speaker-auto-id.ts`, `people-insights.ts`). Each action is one transaction. A name that
//! the person at this Mac confirmed never changes by itself.

use crate::{Core, OpenstyleCore, RT, database, meetings::Meetings, transcripts::invalid};
use openstyle_db::{
    Db, Error,
    people::{Appearance, GONE, Person as Row, VoiceRow},
};
use openstyle_meetings::{
    diarize::Voices,
    names::{is_role, normalize},
    tracks::{self, now_ms},
    voices::{self, Hints, Person as Known, Strength, Vector, Voice},
};
use openstyle_model::*;
use openstyle_providers::js;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) mod voice;

const OWNER: &str = "owner_name";
const SOUND: &str = tracks::SYSTEM;
const MICROPHONE: &str = tracks::MIC;
/// Almost the same numbers: this sample is in them already.
const IN_IT: f64 = 0.995;
/// It takes all changes of one transaction back.
const STOPPED: Error = Error::Invalid("The person stopped it.");

/// Which sounds are there. Only the folder of a meeting of this app counts: a copied database can name another one,
/// and then nobody hears from here what is in it.
#[derive(Clone, Copy)]
pub(crate) struct Sounds<'a>(&'a Meetings);

impl Sounds<'_> {
    fn has(self, meeting: &str, folder: Option<&str>, file: &str) -> bool {
        let own = folder.and_then(|f| self.0.own(meeting, f));
        own.is_some_and(|f| f.join(file).is_file())
    }
}

/// The id of the person at this Mac, and all names.
fn owner(db: &Db, persons: &[Row]) -> Result<(Option<String>, Vec<String>), Error> {
    let setting = db.setting(OWNER)?;
    let setting = setting.as_deref().map(js::trim).filter(|s| !s.is_empty());
    let named = || {
        persons
            .iter()
            .find(|p| setting.is_some_and(|s| p.norm == normalize(s)))
    };
    let person = persons.iter().find(|p| p.is_owner).or_else(named);
    let aliases = person.map_or(vec![], |p| voices::aliases(&p.aliases));
    let names = person.map(|p| &*p.name).into_iter();
    let names = names
        .chain(aliases.iter().map(String::as_str))
        .chain(setting);
    Ok((
        person.map(|p| p.id.clone()),
        voices::clean_aliases(names, None),
    ))
}

/// The name of the person at this Mac, and the other names of this person.
pub(crate) fn owner_names(
    db: &Db,
    persons: &[Row],
) -> Result<(Option<String>, Vec<String>), Error> {
    let (id, mut names) = owner(db, persons)?;
    let Some(person) = persons.iter().find(|p| Some(&p.id) == id.as_ref()) else {
        return Ok((names.pop(), vec![]));
    };
    Ok((Some(person.name.clone()), voices::aliases(&person.aliases)))
}

/// The simple forms of all names of a person.
pub(crate) fn all_names(p: &Row) -> HashSet<String> {
    let aliases = voices::aliases(&p.aliases);
    let all = std::iter::once(normalize(&p.name)).chain(aliases.iter().map(|a| normalize(a)));
    all.filter(|n| !n.is_empty()).collect()
}

fn with_name(persons: &[Row], name: Option<&str>) -> Option<String> {
    let name = normalize(name?);
    let has = |p: &&Row| {
        voices::aliases(&p.aliases)
            .iter()
            .any(|a| normalize(a) == name)
    };
    let found = persons.iter().find(|p| p.norm == name);
    found
        .or_else(|| persons.iter().filter(|_| !name.is_empty()).find(has))
        .map(|p| p.id.clone())
}

/// Who has one of these names, as the own name or as another one: two persons never have the same. `not`: the person
/// who gets them.
fn taken<'a>(
    persons: &[Row],
    names: impl IntoIterator<Item = &'a str>,
    not: &str,
) -> Option<(String, String)> {
    let others: Vec<(&Row, HashSet<String>)> = persons
        .iter()
        .filter(|p| p.id != not)
        .map(|p| (p, all_names(p)))
        .collect();
    names.into_iter().find_map(|name| {
        let norm = normalize(name);
        let (other, _) = others.iter().find(|(_, all)| all.contains(&norm))?;
        Some((js::trim(name).to_owned(), other.name.clone()))
    })
}

/// The voices with these labels as one.
fn joined(all: &[VoiceRow], labels: &[String]) -> Option<(Vector, i64)> {
    let own = all.iter().filter(|v| labels.contains(&v.label));
    voices::join(own.filter_map(|v| Some((voices::from_bytes(&v.vector)?, v.speech_ms))))
}

/// The voice of this meeting goes into the numbers of the person with this name. Also the person.
fn learn(
    db: &Db,
    meeting: &str,
    label: &str,
    name: &str,
    now: i64,
) -> Result<(VoiceLearned, Option<String>), Error> {
    let (name, norm) = (js::trim(name), normalize(name));
    if is_role(name) {
        return Ok((VoiceLearned::Role, None));
    }
    let mut labels = vec![label.to_owned()];
    labels.extend(db.merged_into(meeting, label)?);
    let all = db.voices(meeting)?;
    if !all.iter().any(|v| labels.contains(&v.label)) {
        return Ok((VoiceLearned::NoVoice, None));
    }
    let Some((new, ms)) = joined(&all, &labels).filter(|(_, ms)| *ms >= voices::LEARN_MS) else {
        return Ok((VoiceLearned::TooShort, None));
    };
    let persons = db.persons_by_row()?;
    let known =
        with_name(&persons, Some(name)).and_then(|id| persons.into_iter().find(|p| p.id == id));
    let person = match known {
        Some(known) => {
            let old = voices::from_bytes(&known.vector).filter(|_| known.samples >= 1);
            let likeness = old.as_ref().map(|o| voices::likeness(o, &new));
            // One wrong click must not spoil the voice of a person that the app knows well.
            if known.speech_ms >= voices::KNOWN_MS && likeness.is_some_and(|l| l < voices::COHERENT)
            {
                return Ok((VoiceLearned::OtherVoice, Some(known.id)));
            }
            if likeness.is_some_and(|l| l >= IN_IT) {
                db.accept(meeting, label, &known.id)?;
                return Ok((VoiceLearned::Learned, Some(known.id)));
            }
            let vector = match &old {
                Some(old) => {
                    voices::blend((old, known.speech_ms.min(voices::MOST_MS * 4)), (&new, ms))
                }
                None => Some(new),
            };
            let Some(vector) = vector else {
                return Ok((VoiceLearned::NoVoice, None));
            };
            Row {
                // Another name of this person does not become the name.
                name: if known.norm == norm {
                    name.into()
                } else {
                    known.name.clone()
                },
                vector: voices::to_bytes(&vector),
                samples: known.samples + 1,
                speech_ms: known.speech_ms + ms,
                updated_at: now,
                ..known
            }
        }
        None => {
            let persons = db.persons()?;
            let setting = db.setting(OWNER)?.map(|s| normalize(&s));
            Row {
                id: db.new_meeting_id()?,
                name: name.into(),
                is_owner: !persons.iter().any(|p| p.is_owner) && setting.as_ref() == Some(&norm),
                norm,
                aliases: "[]".into(),
                vector: voices::to_bytes(&new),
                samples: 1,
                speech_ms: ms,
                updated_at: now,
                created_at: now,
            }
        }
    };
    db.save_person(&person)?;
    db.accept(meeting, label, &person.id)?;
    db.set_learned(meeting, &labels, now)?;
    Ok((VoiceLearned::Learned, Some(person.id)))
}

/// The numbers of a person again, from all voices that the person at this Mac confirmed. Without one, the app does not
/// look for this person any more.
fn learn_again(db: &Db, id: &str, now: i64) -> Result<bool, Error> {
    let Some(person) = db.person(id)? else {
        return Ok(false);
    };
    let names = all_names(&person);
    let mut meetings: Vec<(String, Vec<String>)> = vec![];
    for (meeting, label, name) in db.confirmed_names()? {
        if !names.contains(&normalize(&name)) {
            continue;
        }
        let at = meetings
            .iter()
            .position(|(m, _)| *m == meeting)
            .unwrap_or_else(|| {
                meetings.push((meeting.clone(), vec![]));
                meetings.len() - 1
            });
        meetings[at].1.extend(db.merged_into(&meeting, &label)?);
        meetings[at].1.push(label);
    }
    let (mut center, mut weight) = (None::<Vector>, 0);
    let (mut speech_ms, mut samples) = (0, 0);
    for (meeting, labels) in meetings {
        let Some((vector, ms)) =
            joined(&db.voices(&meeting)?, &labels).filter(|(_, ms)| *ms >= voices::LEARN_MS)
        else {
            continue;
        };
        let own = ms.min(voices::MOST_MS);
        match &center {
            None => (center, weight) = (Some(vector), own),
            Some(old) => {
                if let Some(new) = voices::blend((old, weight), (&vector, own)) {
                    (center, weight) = (Some(new), weight + own);
                }
            }
        }
        speech_ms += ms;
        samples += 1;
    }
    let learned = center.is_some();
    db.save_person(&Row {
        vector: center.map_or(person.vector.clone(), |c| voices::to_bytes(&c)),
        samples,
        speech_ms,
        updated_at: now,
        ..person
    })?;
    Ok(learned)
}

/// Looks for the persons in a meeting: how many voices got a name, and how many a question.
fn find_persons(db: &Db, sounds: Sounds, meeting: &str, now: i64) -> Result<(usize, usize), Error> {
    let Some(facts) = db.enhance_facts(meeting)? else {
        return Ok((0, 0));
    };
    let labels = db.voice_labels(meeting)?;
    if labels.is_empty() {
        return Ok((0, 0));
    }
    let persons = db.persons_by_row()?;
    let guests: Value = facts
        .attendees
        .as_deref()
        .and_then(|a| serde_json::from_str(a).ok())
        .unwrap_or_default();
    let guests = guests
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| g["name"].as_str());
    let guests = guests.filter(|n| !js::trim(n).is_empty()).map(Into::into);
    let folder = facts.audio_dir.as_deref();
    let hints = Hints {
        guests: guests.collect(),
        regulars: match &facts.folder_id {
            Some(folder) => db.regulars(folder, meeting)?,
            None => vec![],
        },
        owner: owner(db, &persons)?.1,
        // A file has all voices in one sound. A recording here has the own voice apart.
        with_owner: sounds.has(meeting, folder, SOUND) && !sounds.has(meeting, folder, MICROPHONE),
        not: db.rejected(meeting)?.into_iter().collect(),
    };
    let confirmed = db
        .confirmed_names()?
        .into_iter()
        .filter(|(m, ..)| m == meeting);
    let mut confirmed: HashSet<String> = confirmed.map(|(_, l, _)| l).collect();
    confirmed.extend(db.confirmed_labels(meeting)?);
    let known = persons.iter().filter_map(|p| {
        Some(Known {
            id: p.id.clone(),
            name: p.name.clone(),
            aliases: voices::aliases(&p.aliases),
            is_owner: p.is_owner,
            vector: voices::from_bytes(&p.vector)?,
            samples: p.samples,
        })
    });
    let known: Vec<Known> = known.collect();
    let heard = db
        .voices(meeting)?
        .into_iter()
        .map(|v| (v.label, (voices::from_bytes(&v.vector), v.speech_ms)));
    let heard: HashMap<String, (Option<Vector>, i64)> = heard.collect();
    let mut open: Vec<Voice> = vec![];
    for (label, (vector, speech_ms)) in &heard {
        if let Some(vector) = vector.clone().filter(|_| !confirmed.contains(label)) {
            open.push(Voice {
                label: label.clone(),
                vector,
                speech_ms: *speech_ms,
            });
        }
    }
    open.sort_by(|a, b| a.label.cmp(&b.label)); // as the database gives them
    let found = voices::find(&open, &known, &hints);
    let title = db.title_for_voices(meeting)?;
    let guest = voices::only_guest(&labels, title.as_deref(), &heard, &known, &hints);
    let (mut named, mut asked) = (HashSet::new(), 0);
    for m in found {
        if m.is_sure {
            let likeness = js::round(m.likeness * 1000.0) / 1000.0;
            db.name_by_voice(meeting, &m.label, &m.name, ("voiceprint", likeness), now)?;
            named.insert(m.label);
        } else {
            let why = format!("Voice match ({}%)", js::round(m.likeness * 100.0));
            db.suggest_by_voice(meeting, &m.label, &m.name, &why, now)?;
            asked += 1;
        }
    }
    if let Some((label, name)) = guest.filter(|(l, _)| !confirmed.contains(l) && !named.contains(l))
    {
        db.name_by_voice(meeting, &label, &name, ("calendar_1on1", 1.0), now)?;
        named.insert(label);
    }
    Ok((named.len(), asked))
}

fn strength(speech_ms: i64) -> VoiceStrength {
    match voices::strength(speech_ms) {
        Strength::Weak => VoiceStrength::Weak,
        Strength::Good => VoiceStrength::Good,
        Strength::Strong => VoiceStrength::Strong,
    }
}

fn place(sounds: Sounds, a: &Appearance, speech_ms: i64) -> VoicePlace {
    VoicePlace {
        meeting: a.meeting.clone(),
        title: a.title.clone().filter(|t| !t.is_empty()),
        started_at: a.started_at,
        folder: a.folder.as_ref().map(|(_, name)| name.clone()),
        label: a.label.clone(),
        speech_ms,
        has_sound: sounds.has(&a.meeting, a.audio_dir.as_deref(), SOUND),
    }
}

fn thousandth(x: f64) -> f64 {
    js::round(x * 1000.0) / 1000.0
}

/// A person with what the meetings say. `own`: the voices with one of the names.
fn person(sounds: Sounds, p: &Row, is_owner: bool, own: &[&Appearance]) -> Person {
    let meetings: HashSet<&str> = own.iter().map(|a| &*a.meeting).collect();
    let folders: BTreeSet<&str> = own
        .iter()
        .filter_map(|a| a.folder.as_ref())
        .map(|(_, n)| &**n)
        .collect();
    let mut folders: Vec<String> = folders.into_iter().map(Into::into).collect();
    folders.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16())); // as `sort()` does
    Person {
        id: p.id.clone(),
        name: p.name.clone(),
        aliases: voices::aliases(&p.aliases),
        is_owner,
        strength: strength(p.speech_ms),
        speech_ms: p.speech_ms,
        samples: p.samples as u32,
        meetings: meetings.len() as u32,
        folders,
        has_sound: own
            .iter()
            .any(|a| sounds.has(&a.meeting, a.audio_dir.as_deref(), SOUND)),
        last_seen_at: own.iter().filter_map(|a| a.started_at).max(),
    }
}

/// The voices whose name is one of these. `asked`: also the names that wait for the person.
fn of<'a>(
    all: &'a [(Appearance, String, String)],
    names: &HashSet<String>,
    asked: bool,
) -> Vec<&'a Appearance> {
    let own = all
        .iter()
        .filter(|(_, name, suggested)| match name.is_empty() {
            true => asked && !suggested.is_empty() && names.contains(suggested),
            false => names.contains(name),
        });
    own.map(|(a, ..)| a).collect()
}

/// With the simple forms of both names.
fn appearances(db: &Db) -> Result<Vec<(Appearance, String, String)>, Error> {
    let simple = |n: &Option<String>| n.as_deref().map(normalize).unwrap_or_default();
    let all = db
        .appearances()?
        .into_iter()
        .map(|a| (simple(&a.name), simple(&a.suggested), a));
    Ok(all
        .map(|(name, suggested, a)| (a, name, suggested))
        .collect())
}

fn questions(db: &Db, sounds: Sounds, persons: &[Row]) -> Result<Vec<VoiceQuestion>, Error> {
    let names: HashSet<String> = owner(db, persons)?.1.iter().map(|n| normalize(n)).collect();
    let first = names
        .iter()
        .filter_map(|n| n.split(' ').next())
        .filter(|w| js::len(w) >= 3);
    let first: HashSet<&str> = first.collect();
    let all = db.open_suggestions()?.into_iter().filter(|a| {
        // With a microphone of its own, the person at this Mac is none of the others.
        let name = normalize(a.suggested.as_deref().unwrap_or_default());
        let own = names.contains(&name) || !name.contains(' ') && first.contains(&*name);
        !(own && sounds.has(&a.meeting, a.audio_dir.as_deref(), MICROPHONE))
    });
    let speech = all.map(|a| VoiceQuestion {
        place: place(sounds, &a, 0),
        name: a.suggested.unwrap_or_default(),
        likeness: a.confidence,
    });
    Ok(speech.collect())
}

fn unknown(db: &Db, sounds: Sounds) -> Result<Vec<UnknownVoice>, Error> {
    let all = db.unknown_voices(voices::LOOK_MS)?.into_iter();
    let all: Vec<_> = all
        .filter_map(|u| Some((voices::from_bytes(&u.voice.vector)?, u)))
        .collect();
    let rows: Vec<(&str, Vector, i64)> = all
        .iter()
        .map(|(v, u)| (&*u.meeting, v.clone(), u.voice.speech_ms))
        .collect();
    let groups = voices::gather(&rows).into_iter().map(|group| {
        let places = group.iter().map(|i| &all[*i].1).map(|u| VoicePlace {
            meeting: u.meeting.clone(),
            title: u.title.clone().filter(|t| !t.is_empty()),
            started_at: u.started_at,
            folder: u.folder.clone(),
            label: u.voice.label.clone(),
            speech_ms: u.voice.speech_ms,
            has_sound: sounds.has(&u.meeting, u.audio_dir.as_deref(), SOUND),
        });
        let places: Vec<VoicePlace> = places.collect();
        let mut folders: Vec<String> = places.iter().filter_map(|p| p.folder.clone()).collect();
        folders.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        folders.dedup();
        UnknownVoice {
            speech_ms: places.iter().map(|p| p.speech_ms).sum(),
            folders,
            places,
        }
    });
    Ok(groups.collect())
}

fn pair(a: &Row, b: &Row, likeness: f64, is_same: bool) -> PersonPair {
    PersonPair {
        first: a.id.clone(),
        first_name: a.name.clone(),
        second: b.id.clone(),
        second_name: b.name.clone(),
        likeness: thousandth(likeness),
        is_same,
    }
}

fn by_likeness(pairs: &mut [PersonPair]) {
    pairs.sort_by(|a, b| b.likeness.total_cmp(&a.likeness));
}

fn are_different(all: &HashSet<(String, String)>, a: &str, b: &str) -> bool {
    all.contains(&(a.min(b).into(), a.max(b).into()))
}

fn people(db: &Db, sounds: Sounds) -> Result<People, Error> {
    let mut persons = db.persons()?;
    let owner = owner(db, &persons)?.0;
    let is_owner = |p: &Row| p.is_owner || owner.as_ref() == Some(&p.id);
    let different: HashSet<_> = db.different_persons()?.into_iter().collect();
    let all = appearances(db)?;
    let vectors: Vec<Option<Vector>> = persons
        .iter()
        .map(|p| voices::from_bytes(&p.vector))
        .collect();
    let mut pairs = vec![];
    for (i, a) in persons.iter().enumerate() {
        for (j, b) in persons.iter().enumerate().skip(i + 1) {
            let (Some(x), Some(y)) = (&vectors[i], &vectors[j]) else {
                continue;
            };
            if let Some((likeness, same)) = voices::pair((&a.name, x), (&b.name, y))
                .filter(|_| !are_different(&different, &a.id, &b.id))
            {
                pairs.push(pair(a, b, likeness, same));
            }
        }
    }
    by_likeness(&mut pairs);
    let questions = questions(db, sounds, &persons)?;
    persons.sort_by_key(|p| !is_owner(p));
    Ok(People {
        persons: persons
            .iter()
            .map(|p| person(sounds, p, is_owner(p), &of(&all, &all_names(p), false)))
            .collect(),
        pairs,
        questions,
        unknown: unknown(db, sounds)?,
        not_looked_at: 0,
    })
}

fn detail(db: &Db, sounds: Sounds, id: &str) -> Result<Option<PersonDetail>, Error> {
    let Some(row) = db.person(id)? else {
        return Ok(None);
    };
    let persons = db.persons()?;
    let is_owner = row.is_owner || owner(db, &persons)?.0.as_deref() == Some(id);
    let all = appearances(db)?;
    let own = of(&all, &all_names(&row), true);
    let ids: BTreeSet<&str> = own.iter().map(|a| &*a.meeting).collect();
    let ids: Vec<String> = ids.into_iter().map(Into::into).collect();
    let mut speech: HashMap<String, (i64, HashMap<String, i64>)> = HashMap::new();
    for (meeting, label, ms) in db.speech_of(&ids)? {
        let entry = speech.entry(meeting).or_default();
        entry.0 += ms;
        if let Some(label) = label.filter(|l| !l.is_empty()) {
            *entry.1.entry(label).or_default() += ms;
        }
    }
    let is_asked = |a: &Appearance| a.name.as_deref().is_none_or(|n| js::trim(n).is_empty());
    let meetings = own.iter().map(|a| {
        let (sum, labels) = speech
            .get(&a.meeting)
            .map_or((0, None), |(sum, l)| (*sum, Some(l)));
        let ms = labels.and_then(|l| l.get(&a.label)).copied().unwrap_or(0);
        PersonMeeting {
            place: place(sounds, a, ms),
            duration_ms: a.duration_ms,
            state: match a.confirmed_at {
                _ if is_asked(a) => NameState::Asked,
                Some(_) => NameState::Confirmed,
                None => NameState::Found,
            },
            likeness: a.confidence,
            share: (sum > 0).then(|| js::round(ms as f64 / sum as f64 * 100.0) as u32),
        }
    });
    let meetings: Vec<PersonMeeting> = meetings.collect();
    let shares = meetings
        .iter()
        .filter(|m| m.state != NameState::Asked)
        .filter_map(|m| m.share);
    let shares: Vec<f64> = shares.map(f64::from).collect();
    let mut folders: Vec<(&str, FolderCount, HashSet<&str>)> = vec![];
    for a in &own {
        let Some((id, name)) = a
            .folder
            .as_ref()
            .filter(|(i, n)| !i.is_empty() && !n.is_empty())
        else {
            continue;
        };
        let at = folders
            .iter()
            .position(|(i, ..)| i == id)
            .unwrap_or_else(|| {
                folders.push((
                    id,
                    FolderCount {
                        name: name.clone(),
                        meetings: 0,
                    },
                    HashSet::new(),
                ));
                folders.len() - 1
            });
        folders[at].2.insert(&a.meeting);
        folders[at].1.meetings = folders[at].2.len() as u32;
    }
    folders.sort_by_key(|(_, f, _)| std::cmp::Reverse(f.meetings));
    let different: HashSet<_> = db.different_persons()?.into_iter().collect();
    let mut similar = vec![];
    if let Some(own) = voices::from_bytes(&row.vector) {
        let others = db
            .persons_by_row()?
            .into_iter()
            .filter(|o| o.id != id && !are_different(&different, id, &o.id));
        for other in others {
            let Some(vector) = voices::from_bytes(&other.vector) else {
                continue;
            };
            if let Some((likeness, _)) = voices::pair(("", &own), ("", &vector)) {
                similar.push(pair(&row, &other, likeness, voices::is_same(likeness)));
            }
        }
    }
    by_likeness(&mut similar);
    let sounding: Vec<&Appearance> = own.iter().copied().filter(|a| !is_asked(a)).collect();
    Ok(Some(PersonDetail {
        person: Person {
            has_sound: sounding
                .iter()
                .any(|a| sounds.has(&a.meeting, a.audio_dir.as_deref(), SOUND)),
            ..person(sounds, &row, is_owner, &own)
        },
        first_seen_at: own.iter().filter_map(|a| a.started_at).min(),
        average_share: (!shares.is_empty())
            .then(|| js::round(shares.iter().sum::<f64>() / shares.len() as f64) as u32),
        folders: folders.into_iter().map(|(_, f, _)| f).collect(),
        meetings,
        similar,
    }))
}

/// What a person types as a name.
fn good_name(name: &str) -> Result<&str, CoreError> {
    let name = js::trim(name);
    match js::len(name) {
        0 => Err(invalid("Write a name.")),
        1..=120 => Ok(name),
        _ => Err(invalid("This name is too long.")),
    }
}

impl Core {
    fn together<T>(&self, work: impl FnOnce(&Db) -> Result<T, Error>) -> Result<T, CoreError> {
        self.db().together(work).map_err(database)
    }

    pub(crate) fn sounds(&self) -> Sounds<'_> {
        Sounds(&self.meetings)
    }

    /// `stopped`: the person does not want it any more. Then it changes nothing.
    fn find_known(&self, stopped: impl Fn() -> bool) -> Result<VoicesFound, CoreError> {
        self.together(|db| {
            let mut all = VoicesFound::default();
            for meeting in db.with_open_voices()? {
                if stopped() {
                    return Err(STOPPED);
                }
                let (named, asked) = find_persons(db, self.sounds(), &meeting, now_ms())?;
                all.meetings += 1;
                all.named += named as u32;
                all.asked += asked as u32;
            }
            Ok(all)
        })
    }

    /// Keeps the voices that the diarizer heard. `new_labels`: the texts have other labels than before.
    pub(crate) fn keep_voices(
        &self,
        meeting: &str,
        heard: &Voices,
        new_labels: bool,
    ) -> Result<bool, CoreError> {
        self.together(|db| {
            if new_labels {
                db.forget_marks(meeting)?;
            }
            let all = voices::of_labels(heard, &db.labelled_texts(meeting)?).into_iter();
            let all: Vec<VoiceRow> = all
                .map(|v| VoiceRow {
                    label: v.label,
                    vector: voices::to_bytes(&v.vector),
                    speech_ms: v.speech_ms,
                })
                .collect();
            // With new labels, the old voices are about nobody. Also when the diarizer heard none.
            if new_labels || !all.is_empty() {
                db.save_voices(meeting, &all, now_ms())?;
            }
            Ok(!all.is_empty())
        })
    }

    /// Looks for the known persons in a new transcript. A transcript without names is still good.
    pub(crate) fn look_for_persons(&self, meeting: &str) {
        if self
            .together(|db| find_persons(db, self.sounds(), meeting, now_ms()))
            .is_err()
        {
            eprintln!("The persons of a meeting were not looked for.");
        }
    }

    /// The person gave a voice its name on the page of the meeting. A fault here does not take the name away.
    pub(crate) fn learn_voice(&self, meeting: &str, label: &str) {
        let learned = self.together(|db| {
            let rows = db.speaker_rows(meeting)?;
            let row = rows
                .into_iter()
                .find(|r| r.label == label && r.merged_into.is_none());
            match row.and_then(|r| r.name).filter(|n| !n.is_empty()) {
                Some(name) => learn(db, meeting, label, &name, now_ms()).map(|_| ()),
                None => Ok(()),
            }
        });
        if learned.is_err() {
            eprintln!("A voice was not learned.");
        }
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// All persons, and what waits for an answer.
    pub async fn people(&self) -> Result<People, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || {
            let all = people(&core.db(), core.sounds()).map_err(database)?;
            Ok(People {
                not_looked_at: core.not_looked_at()?.len() as u32,
                ..all
            })
        });
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    pub async fn person(&self, id: String) -> Result<PersonDetail, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || {
            let found = detail(&core.db(), core.sounds(), &id).map_err(database)?;
            found.ok_or_else(|| database(GONE))
        });
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// Looks for the known persons in all meetings with a voice that has no name.
    pub async fn find_known_voices(&self) -> Result<VoicesFound, CoreError> {
        let core = self.0.clone();
        let work = RT.spawn_blocking(move || core.find_known(|| false));
        work.await.unwrap_or(Err(CoreError::Cancelled))
    }

    /// Who this voice is. The app learns it, and finds the person in other meetings.
    pub fn confirm_voice(
        &self,
        meeting: String,
        label: String,
        name: String,
    ) -> Result<VoiceLearned, CoreError> {
        let name = good_name(&name)?;
        self.0
            .together(|db| confirm(db, &meeting, &label, name, now_ms()))
    }

    /// The same person in some meetings.
    pub fn confirm_voices(&self, places: Vec<VoicePlace>, name: String) -> Result<u32, CoreError> {
        let name = good_name(&name)?;
        self.0.together(|db| {
            let mut learned = 0;
            for p in &places {
                learned += u32::from(
                    confirm(db, &p.meeting, &p.label, name, now_ms())? == VoiceLearned::Learned,
                );
            }
            Ok(learned)
        })
    }

    /// The voice is not this person. The app does not ask it again.
    pub fn refuse_voice(&self, meeting: String, label: String) -> Result<(), CoreError> {
        self.0.together(|db| {
            let now = now_ms();
            let Some((name, suggested, confirmed)) = db.voice_names(&meeting, &label)? else {
                return Ok(());
            };
            let person = with_name(
                &db.persons_by_row()?,
                name.as_deref().or(suggested.as_deref()),
            );
            db.forget_voice(&meeting, &label, now)?;
            if let Some(person) = person {
                db.reject(&meeting, &label, &person, now)?;
                if confirmed.is_some() {
                    learn_again(db, &person, now)?;
                }
            }
            Ok(())
        })
    }

    /// The name that the app found is wrong.
    pub fn refuse_question(&self, meeting: String, label: String) -> Result<(), CoreError> {
        self.0.together(|db| {
            let names = db
                .voice_names(&meeting, &label)?
                .filter(|(.., confirmed)| confirmed.is_none());
            let suggested = names.and_then(|(_, suggested, _)| suggested);
            if let Some(person) = with_name(&db.persons_by_row()?, suggested.as_deref()) {
                db.reject(&meeting, &label, &person, now_ms())?;
            }
            db.forget_suggestion(&meeting, &label, now_ms()).map(|_| ())
        })
    }

    /// These are no voices, but a noise. The app never looks at them again.
    pub fn voices_are_noise(&self, places: Vec<VoicePlace>) -> Result<(), CoreError> {
        self.0.together(|db| {
            let (now, persons, mut changed) = (now_ms(), db.persons_by_row()?, vec![]);
            for p in &places {
                let names = db.voice_names(&p.meeting, &p.label)?;
                let name =
                    names.and_then(|(name, _, confirmed)| name.filter(|_| confirmed.is_some()));
                let person =
                    with_name(&persons, name.as_deref()).filter(|id| !changed.contains(id));
                changed.extend(person);
                db.set_noise(&p.meeting, &p.label, now)?;
            }
            changed
                .iter()
                .try_for_each(|id| learn_again(db, id, now).map(|_| ()))
        })
    }

    pub fn rename_person(&self, id: String, name: String) -> Result<(), CoreError> {
        let name = good_name(&name)?;
        self.0.together(|db| {
            let (person, norm) = (db.person(&id)?.ok_or(GONE)?, normalize(name));
            if taken(&db.persons_by_row()?, [name], &id).is_some() {
                return Err(Error::Exists("There is a person with this name already."));
            }
            let mut aliases = voices::aliases(&person.aliases);
            // The meetings keep the old name, and they still belong to this person.
            aliases.push(person.name.clone());
            let aliases = voices::clean_aliases(aliases.iter().map(String::as_str), Some(name));
            db.save_person(&Row {
                name: name.into(),
                norm,
                aliases: json!(aliases).to_string(),
                updated_at: now_ms(),
                ..person
            })
        })
    }

    /// Other names of the same person, for example from the calendar.
    pub fn set_person_aliases(&self, id: String, aliases: Vec<String>) -> Result<(), CoreError> {
        if aliases.len() > 20 || aliases.iter().any(|a| js::len(js::trim(a)) > 120) {
            return Err(invalid("These are too many names, or one is too long."));
        }
        self.0.together(|db| {
            let person = db.person(&id)?.ok_or(GONE)?;
            let aliases =
                voices::clean_aliases(aliases.iter().map(String::as_str), Some(&person.name));
            // A name that was there before stays, so that an old double one can be taken away.
            let had = all_names(&person);
            let new = aliases
                .iter()
                .map(String::as_str)
                .filter(|a| !had.contains(&normalize(a)));
            if taken(&db.persons_by_row()?, new, &id).is_some() {
                return Err(Error::Exists("Another person has this name already."));
            }
            db.save_person(&Row {
                aliases: json!(aliases).to_string(),
                updated_at: now_ms(),
                ..person
            })
        })
    }

    /// Two persons are one. `from` goes away, and its names and voices go to `into`. There is no way back.
    pub fn merge_persons(&self, from: String, into: String) -> Result<(), CoreError> {
        self.0.together(|db| {
            if from == into {
                return Err(Error::Invalid("This is the same person already."));
            }
            let (now, from, into) = (
                now_ms(),
                db.person(&from)?.ok_or(GONE)?,
                db.person(&into)?.ok_or(GONE)?,
            );
            let damaged = Error::Invalid("The voice of one of them is damaged.");
            let (a, b) = (
                voices::from_bytes(&into.vector),
                voices::from_bytes(&from.vector),
            );
            let (Some(a), Some(b)) = (a, b) else {
                return Err(damaged);
            };
            let Some(both) = voices::blend((&a, into.speech_ms), (&b, from.speech_ms)) else {
                return Err(damaged);
            };
            let (own, other) = (
                voices::aliases(&into.aliases),
                voices::aliases(&from.aliases),
            );
            let aliases = own
                .iter()
                .chain(&other)
                .chain([&from.name])
                .map(String::as_str);
            let merged = Row {
                aliases: json!(voices::clean_aliases(aliases, Some(&into.name))).to_string(),
                vector: voices::to_bytes(&both),
                samples: into.samples + from.samples,
                speech_ms: into.speech_ms + from.speech_ms,
                is_owner: into.is_owner || from.is_owner,
                updated_at: now,
                ..into.clone()
            };
            db.give_over(&from, &into, now)?;
            db.delete_person(&from.id)?;
            db.save_person(&merged)?;
            // From the confirmed voices when there are some. Else the numbers of both stay.
            if !learn_again(db, &into.id, now)? {
                db.save_person(&merged)?;
            }
            Ok(())
        })
    }

    /// They only sound alike.
    pub fn persons_are_different(&self, a: String, b: String) -> Result<(), CoreError> {
        self.0.together(|db| match a == b {
            true => Ok(()),
            false => db.set_different(&a, &b, now_ms()),
        })
    }

    /// Who is the person at this Mac. `None`: nobody of them.
    pub fn set_owner(&self, id: Option<String>) -> Result<(), CoreError> {
        self.0.together(|db| {
            let person = id
                .as_deref()
                .map(|id| db.person(id)?.ok_or(GONE))
                .transpose()?;
            db.set_owner(id.as_deref())?;
            let setting = db.setting(OWNER)?;
            match person.filter(|_| setting.is_none_or(|s| js::trim(&s).is_empty())) {
                Some(p) => db.set_setting(OWNER, Some(&p.name)),
                None => Ok(()),
            }
        })
    }

    /// The app forgets the voice. The names in the meetings stay. There is no way back.
    pub fn forget_person(&self, id: String) -> Result<(), CoreError> {
        self.0.db().delete_person(&id).map(|_| ()).map_err(database)
    }

    /// The app forgets all voices of persons.
    pub fn forget_all_persons(&self) -> Result<(), CoreError> {
        self.0.together(|db| {
            db.persons()?
                .iter()
                .try_for_each(|p| db.delete_person(&p.id).map(|_| ()))
        })
    }
}

fn confirm(
    db: &Db,
    meeting: &str,
    label: &str,
    name: &str,
    now: i64,
) -> Result<VoiceLearned, Error> {
    if !db.has_meeting(meeting)? {
        return Err(Error::Invalid("This meeting is not there any more."));
    }
    let before = db
        .voice_names(meeting, label)?
        .filter(|(.., confirmed)| confirmed.is_some());
    let before = with_name(
        &db.persons()?,
        before.and_then(|(name, ..)| name).as_deref(),
    );
    db.confirm_voice(meeting, label, name, now)?;
    let (learned, person) = learn(db, meeting, label, name, now)?;
    // It was another person before: that one loses this voice.
    if let Some(before) = before.filter(|b| Some(b) != person.as_ref()) {
        learn_again(db, &before, now)?;
    }
    Ok(learned)
}
