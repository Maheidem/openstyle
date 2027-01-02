//! The conversations of Ask, for Swift (`routes/chat.ts`).

use super::{
    actions,
    engine::read,
    reader::{self, In},
};
use crate::{Core, OpenstyleCore, database, meetings::run, transcripts::invalid};
use openstyle_ask::{
    actions::{Action, Proposal, State},
    blocks::{self, Block},
    cites::Cite,
};
use openstyle_db::threads::{Message, Thread};
use openstyle_model::*;
use openstyle_providers::js;
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as i64)
}

fn place(scope: &AskScope) -> In {
    match scope {
        AskScope::Meeting { id } => In::Meeting(id.clone()),
        AskScope::Folder { id } => In::Folder(id.clone()),
        AskScope::All => In::All,
    }
}

fn ids(scope: &AskScope) -> (Option<&str>, Option<&str>) {
    match scope {
        AskScope::Meeting { id } => (Some(id), None),
        AskScope::Folder { id } => (None, Some(id)),
        AskScope::All => (None, None),
    }
}

fn thread(t: Thread) -> AskThread {
    AskThread {
        id: t.id,
        scope: match (t.meeting, t.folder) {
            (Some(id), _) => AskScope::Meeting { id },
            (_, Some(id)) => AskScope::Folder { id },
            _ => AskScope::All,
        },
        title: t.title.filter(|t| !js::trim(t).is_empty()),
        created_at: t.created_at,
        updated_at: t.updated_at,
    }
}

fn change(action: Action) -> AskChange {
    match action {
        Action::SetActionItemDone { task, done, .. } => AskChange::FinishTask { task, done },
        Action::SetMeetingTags {
            meeting_title,
            add,
            remove,
            ..
        } => AskChange::Tags {
            meeting: meeting_title,
            add,
            remove,
        },
        Action::MoveMeeting {
            meeting_titles,
            folder_name,
            create_folder_name,
            ..
        } => AskChange::Move {
            meetings: meeting_titles,
            is_new: create_folder_name.is_some(),
            folder: create_folder_name.or(folder_name),
        },
        Action::RenameMeeting {
            current_title,
            new_title,
            ..
        } => AskChange::RenameMeeting {
            from: current_title,
            to: new_title,
        },
        Action::RenameSpeaker {
            speaker_label,
            current_name,
            display_name,
            merged_into,
            merged_into_name,
            ..
        } => {
            let name = openstyle_ask::actions::voice_name;
            let from = current_name.unwrap_or_else(|| name(&speaker_label));
            match merged_into {
                Some(into) => AskChange::JoinSpeakers {
                    from,
                    into: merged_into_name
                        .filter(|n| *n != into)
                        .unwrap_or_else(|| name(&into)),
                },
                None => AskChange::NameSpeaker {
                    from,
                    to: display_name.unwrap_or_default(),
                },
            }
        }
    }
}

fn proposal(p: Proposal) -> AskProposal {
    AskProposal {
        state: match p.status {
            State::Pending => AskChangeState::Waits,
            State::Applied => AskChangeState::Done {
                by_itself: p.auto_applied == Some(true),
            },
            State::Dismissed => AskChangeState::Refused,
            State::Failed => AskChangeState::Failed {
                text: p.error.unwrap_or_default(),
            },
        },
        id: p.id,
        change: change(p.action),
        folder: p.project_folder_id.and(p.project_folder_name),
    }
}

/// "[decision] We ship — Plan", or "decision: We ship": the model reads the kind and the title, but the person sees them
/// in another place.
fn item(c: &Cite) -> (AskSourceKind, &str) {
    let text = c.text.trim_start_matches('[');
    let (kind, rest) = text
        .split_once("] ")
        .filter(|_| c.text.starts_with('['))
        .or_else(|| text.split_once(": "))
        .unwrap_or(("", text));
    let (kind, text) = match kind {
        "decision" => (AskSourceKind::Decision, rest),
        "question" => (AskSourceKind::Question, rest),
        "action" => (AskSourceKind::Task, rest),
        _ => (AskSourceKind::Task, &*c.text),
    };
    let end = c.title.as_ref().map(|t| format!(" — {t}"));
    (
        kind,
        end.and_then(|e| text.strip_suffix(&*e)).unwrap_or(text),
    )
}

impl Core {
    /// The conversations about this meeting or this folder. They go away with it.
    pub(crate) fn threads_about(&self, scope: &In) -> Result<Vec<String>, CoreError> {
        let (meeting, folder) = match scope {
            In::Meeting(id) => (Some(&**id), None),
            In::Folder(id) => (None, Some(&**id)),
            In::All => return Ok(vec![]),
        };
        let all = self.db().threads(meeting, folder).map_err(database)?;
        Ok(all.into_iter().map(|t| t.id).collect())
    }

    pub(crate) fn ask_sources(&self, cites: &[Cite]) -> Vec<AskSource> {
        let db = self.db();
        let one = |c: &Cite| {
            let (kind, text) = match &*c.kind {
                "summary" => (AskSourceKind::Summary, &*c.text),
                "item" => item(c),
                _ => (AskSourceKind::Transcript, &*c.text),
            };
            AskSource {
                label: c.label.clone(),
                kind,
                is_there: db.ask_about(&c.meeting_id).is_ok_and(|m| m.is_some()),
                meeting: c.meeting_id.clone(),
                title: c.title.clone(),
                started_at: c.started_at,
                start_ms: c.start_ms,
                text: text.into(),
            }
        };
        cites.iter().map(one).collect()
    }

    fn ask_message(&self, (m, all, cites): (Message, Vec<Block>, Vec<Cite>)) -> AskMessage {
        let text = blocks::text(&all);
        let trace: Value = m
            .trace
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let last = trace["steps"].as_array().and_then(|s| s.last());
        let end = match last.and_then(|s| s["note"].as_str()) {
            Some("stopped") => AskEnd::Stopped,
            Some("cut") => AskEnd::Cut,
            _ => AskEnd::Complete,
        };
        let proposals = all.into_iter().filter_map(|b| match b {
            Block::ActionProposal(p) => Some(proposal(*p)),
            _ => None,
        });
        let proposals: Vec<_> = proposals.collect();
        AskMessage {
            id: m.id,
            is_user: m.is_user,
            // The content of an answer with only proposals repeats them.
            text: match text.is_empty() && proposals.is_empty() {
                true => m.content,
                false => text,
            },
            sources: self.ask_sources(&cites),
            proposals,
            end,
            model: m.model,
            ms: m.ms,
            created_at: m.created_at,
        }
    }

    /// The message with this proposal.
    fn proposed(&self, thread: &str, id: &str) -> Result<(Message, Proposal), CoreError> {
        let rows = self.db().messages(thread).map_err(database)?;
        let all = read(rows).into_iter().rev().filter(|(m, ..)| !m.is_user);
        for (message, blocks, _) in all {
            for block in blocks {
                if let Block::ActionProposal(p) = block
                    && p.id == id
                {
                    return Ok((message, *p));
                }
            }
        }
        Err(invalid("This proposal is not there any more."))
    }

    /// Writes only the fields of this proposal. All else in the row stays as it is.
    pub(crate) fn set_proposal(
        &self,
        message: &Message,
        id: &str,
        status: State,
        error: Option<&str>,
        by_itself: bool,
    ) -> Result<(), CoreError> {
        // As it is now: another proposal of the same answer can have changed it.
        let rows = self.db().messages(&message.thread).map_err(database)?;
        let now = rows.into_iter().find(|m| m.id == message.id);
        let text = now.and_then(|m| m.blocks).unwrap_or("[]".into());
        let mut all: Value = serde_json::from_str(&text).unwrap_or_default();
        for block in all.as_array_mut().into_iter().flatten() {
            if block["id"] == id {
                block["status"] = json!(status);
                block["error"] = json!(error);
                if by_itself && status == State::Applied {
                    block["auto_applied"] = json!(true);
                }
            }
        }
        let db = self.db();
        db.set_blocks(message.id, &all.to_string())
            .map_err(database)
    }

    fn message_of(&self, thread: &str, id: i64) -> Result<AskMessage, CoreError> {
        let rows = self.db().messages(thread).map_err(database)?;
        let found = read(rows).into_iter().find(|(m, ..)| m.id == id);
        let found = found.ok_or_else(|| invalid("This answer is not there any more."))?;
        Ok(self.ask_message(found))
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// The last used ones first.
    pub fn ask_threads(&self, scope: AskScope) -> Result<Vec<AskThread>, CoreError> {
        let (meeting, folder) = ids(&scope);
        let all = self.0.db().threads(meeting, folder).map_err(database)?;
        Ok(all.into_iter().map(thread).collect())
    }

    pub fn new_ask_thread(&self, scope: AskScope) -> Result<AskThread, CoreError> {
        let (meeting, folder) = ids(&scope);
        let db = self.0.db();
        let id = db.add_thread(meeting, folder, now()).map_err(database)?;
        db.thread(&id).map(thread).map_err(database)
    }

    pub fn ask_conversation(&self, thread: String) -> Result<AskConversation, CoreError> {
        let core = &self.0;
        let is_answering = core.turns.runs(&thread); // first: an answer that ends now is in the rows then
        let row = core.db().thread(&thread).map_err(database)?;
        let rows = core.db().messages(&thread).map_err(database)?;
        let messages = read(rows).into_iter().map(|m| core.ask_message(m));
        Ok(AskConversation {
            thread: self::thread(row),
            messages: messages.collect(),
            is_answering,
            failure: core.turns.failure(&thread),
        })
    }

    pub fn rename_ask_thread(&self, thread: String, title: String) -> Result<(), CoreError> {
        let title = js::trim(&title);
        if title.is_empty() || js::len(title) > 200 {
            return Err(invalid("A name needs between 1 and 200 characters."));
        }
        self.0.db().rename_thread(&thread, title).map_err(database)
    }

    /// With all its messages, and with an answer that still comes.
    pub fn delete_ask_thread(&self, thread: String) -> Result<(), CoreError> {
        self.0.db().delete_thread(&thread).map_err(database)?;
        self.0.turns.drop_all(&[thread]);
        Ok(())
    }

    /// How many meetings Ask looks at.
    pub fn ask_scope_size(&self, scope: AskScope) -> Result<u32, CoreError> {
        let all = reader::meetings(&self.0.db(), &place(&scope)).map_err(database)?;
        Ok(all.len() as u32)
    }

    /// Saves the question and starts its answer, which comes also when nobody asks for it. Gives the id of the
    /// question. An error: nothing is saved.
    pub fn ask(&self, thread: String, question: String) -> Result<i64, CoreError> {
        self.0.ask(&thread, &question)
    }

    /// The text that is there stays as the answer.
    pub fn stop_ask(&self, thread: String) {
        self.0.turns.stop(&thread);
    }

    /// Waits until the answer has changed after `number`. `None`: it is complete, and `ask_conversation` has it.
    pub async fn ask_live(&self, thread: String, number: u64) -> Option<AskLive> {
        let core: Arc<Core> = self.0.clone();
        run(async move { core.turns.next(&thread, number).await }).await
    }

    /// The person says yes. `always`: from now on, Ask does not wait for it in this folder. A change that does not
    /// work is no error here: the answer shows why.
    pub fn apply_ask_change(
        &self,
        thread: String,
        id: String,
        always: bool,
    ) -> Result<AskMessage, CoreError> {
        let core = &self.0;
        let (message, p) = core.proposed(&thread, &id)?;
        if p.status == State::Dismissed {
            return Err(invalid("You refused this change."));
        }
        if let Some(folder) = p.project_folder_id.as_deref().filter(|_| always) {
            actions::allow(&core.db(), folder)?;
        }
        if p.status != State::Applied {
            let row = core.db().thread(&thread).map_err(database)?;
            let good = core.still_in(&In::of_thread(&row), &p.action);
            let (status, error) = match good.and_then(|()| core.apply(&p.action)) {
                Ok(()) => (State::Applied, None),
                Err(e) => (State::Failed, Some(e.to_string())),
            };
            core.set_proposal(&message, &id, status, error.as_deref(), false)?;
        }
        core.message_of(&thread, message.id)
    }

    /// The person says no.
    pub fn refuse_ask_change(&self, thread: String, id: String) -> Result<AskMessage, CoreError> {
        let core = &self.0;
        let (message, p) = core.proposed(&thread, &id)?;
        if p.status == State::Applied {
            return Err(invalid("This change is done already."));
        }
        core.set_proposal(&message, &id, State::Dismissed, None, false)?;
        core.message_of(&thread, message.id)
    }

    /// The folders where Ask changes things without a question.
    pub fn ask_allowed_folders(&self) -> Result<Vec<AskFolder>, CoreError> {
        actions::allowed(&self.0.db()).map_err(database)
    }

    pub fn disallow_ask_folder(&self, id: String) -> Result<(), CoreError> {
        actions::disallow(&self.0.db(), &id).map_err(database)
    }
}
