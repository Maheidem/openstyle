//! Five changes that Ask can propose (`actions.ts`): a task is done, tags, a folder, a title, the name of a voice. The
//! model names a target by a short name such as `M1`, and the person says yes. Nothing here changes anything.

use crate::{cites::simple, dates};
use openstyle_providers::{js, re};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// In one answer.
const MOST: usize = 5;

/// An earlier message of the conversation.
#[derive(Clone, Debug, Default)]
pub struct Past {
    pub is_user: bool,
    pub text: String,
    /// It has a proposal.
    pub proposes: bool,
}

/// True: the question asks for one of the changes, or says yes to one.
pub fn asks(question: &str, before: &[Past]) -> bool {
    let q = js::trim(question);
    if q.is_empty() {
        return false;
    }
    let change = re!(
        r"\b(mark(?:ar)?|marca(?:r|da|do)?|conclu[ií](?:r|da|do)?|reabr(?:a|e|i|ir)?|finaliz(?:a|ar|e)|desmarc(?:a|ar|e)|check\s*off|uncheck|reopen|complete(?:d)?|set\s+.+\s+(?:as\s+)?(?:done|open)|tag(?:s|ged)?|untag|etiquet(?:a|ar|e)|rotul(?:a|ar|e)|mov(?:a|e|er)|arquiv(?:a|ar|e)|nova\s+pasta|new\s+folder|criar\s+pasta|create\s+folder|renome(?:a|ar|e|ia|ie)|rename|retitle|mud(?:a|e|ar)\s+(?:o\s+)?t[ií]tulo|alter(?:a|ar|e)\s+(?:o\s+)?t[ií]tulo|troc(?:a|ar|que)\s+(?:o\s+)?t[ií]tulo|change\s+(?:the\s+)?title|mescl(?:a|ar|e)|unir\s+.*(?:falantes?|speakers?)|merge\s+.*(?:speakers?|them\s*\d+|sp\d+)|speakers?(?:_\d+|\s*\d+)?|falantes?\s*\d+|them\s*\d+)\b",
        "iu"
    );
    let help = re!(
        r"\b(defin(?:a|e|ir)|nome(?:ar|ia|ie)|identific(?:a|ar|que)|atribu(?:a|ir)|organiz(?:a|ar|e)|classific(?:a|ar|que)|categoriz(?:a|ar|e)|suger(?:e|ir)|sugir(?:a)|define|identify|name|assign|organize|classify|suggest)\b.*\b(speakers?|falantes?|participantes?|tags?|etiquetas?|pastas?|folders?|t[ií]tulos?|titles?|tarefas?|action\s+items?)\b",
        "iu"
    );
    let small = re!(
        r"\b(adicion|remov|coloc|tira|tirar|tir[ae]|add|apply|update)\b.*\b(tags?|etiquet|pasta|folder|t[ií]tulo|title|nome|name|falantes?|speakers?|item|tarefa)\b",
        "iu"
    );
    if change.test(q) || help.test(q) || small.test(q) {
        return true;
    }
    let yes = re!(
        r"\b(sim|pode|aplica(?:r|e)?|atualiz(?:a|e|ar)|faz|fa[cç]a|confirma(?:r|e)?|executa(?:r|e)?|yes|apply|update|do\s+it|go\s+ahead|confirm)\b",
        "iu"
    );
    let topic = re!(
        r"\b(speakers?|falantes?|participantes?|tags?|etiquetas?|pastas?|folders?|t[ií]tulos?|titles?|renome|rename|merge|mescl|marcar|them\s+\d+|speaker_\d+|openstyle-action)\b",
        "iu"
    );
    let last = &before[before.len().saturating_sub(2)..];
    yes.test(q) && last.iter().any(|m| m.proposes || topic.test(&m.text))
}

/// The words of a question that can name a target.
pub fn words(question: &str) -> Vec<String> {
    let small = re!(
        r"^(a|an|the|of|for|in|on|at|to|and|or|o|a|os|as|de|da|do|em|no|na|e|para|com|que|um|uma)$",
        "i"
    );
    let text = simple(question);
    let all = text.split(' ').filter(|w| js::len(w) > 2 && !small.test(w));
    all.map(Into::into).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meeting {
    pub name: String,
    pub id: String,
    pub title: Option<String>,
    pub at: Option<i64>,
    pub folder: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub name: String,
    pub folder_id: String,
    pub key: String,
    pub text: String,
    pub owner: Option<String>,
    pub is_done: bool,
    pub meeting: String,
    pub title: Option<String>,
    /// The short name of its meeting.
    pub of: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub id: String,
    pub title: String,
    /// With the name of the folder around it.
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    pub name: String,
    pub meeting: String,
    pub title: Option<String>,
    pub of: String,
    pub label: String,
    pub person: Option<String>,
    pub merged_into: Option<String>,
    pub quote: Option<String>,
}

/// What the model may change in this answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    pub meetings: Vec<Meeting>,
    pub tasks: Vec<Task>,
    pub folders: Vec<Folder>,
    pub voices: Vec<Voice>,
    /// Some tasks are in meetings without a folder: nobody can mark those.
    pub has_loose_tasks: bool,
}

/// "2" is "Them 2".
pub fn voice_name(label: &str) -> String {
    match !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()) {
        true => format!("Them {label}"),
        false => label.into(),
    }
}

const RULES: [&str; 6] = [
    "- Mark/reopen action item (set \"done\":true to complete, or \"done\":false to reopen): ```openstyle-action\n{\"type\":\"set_action_item_done\",\"item\":\"A1\",\"done\":true}\n``` OR ```openstyle-action\n{\"type\":\"set_action_item_done\",\"item\":\"A2\",\"done\":false}\n```",
    "- Add/remove tags on a meeting: ```openstyle-action\n{\"type\":\"set_meeting_tags\",\"meeting\":\"M1\",\"add\":[\"tag_to_add\"],\"remove\":[]}\n```",
    "- Move meeting(s) to folder F1 (or create new folder, or folder: null to unfile): ```openstyle-action\n{\"type\":\"move_meeting\",\"meetings\":[\"M1\"],\"folder\":\"F1\"}\n``` OR ```openstyle-action\n{\"type\":\"move_meeting\",\"meetings\":[\"M1\"],\"create_folder\":\"Folder Name\"}\n```",
    "- Rename meeting: ```openstyle-action\n{\"type\":\"rename_meeting\",\"meeting\":\"M1\",\"title\":\"New Title\"}\n```",
    "- Rename or merge speaker: ```openstyle-action\n{\"type\":\"rename_speaker\",\"speaker\":\"SP1\",\"name\":\"Full Name\"}\n``` OR ```openstyle-action\n{\"type\":\"rename_speaker\",\"speaker\":\"SP2\",\"merge_into\":\"SP1\"}\n```",
    "Rules: Never delete meetings or folders (say clearly that deletion is not supported in Ask). Never invent IDs not listed above; if you are genuinely unsure which speaker or target a change applies to, explain what is ambiguous without guessing an ID.",
];

impl Targets {
    /// As the model reads it.
    pub fn text(&self, with_tools: bool) -> String {
        let mut lines = vec!["AVAILABLE WRITE TARGETS (use exact short IDs):".to_owned()];
        if !self.meetings.is_empty() {
            lines.push("Meetings:".into());
        }
        for m in &self.meetings {
            let date =
                m.at.map(|at| format!(" ({})", dates::iso(at.div_euclid(86_400_000))));
            let folder = match m.folder.as_deref().filter(|f| !f.is_empty()) {
                Some(folder) => format!("folder: \"{folder}\""),
                None => "unfiled".into(),
            };
            let tags = match m.tags.is_empty() {
                true => String::new(),
                false => format!(", tags: [{}]", m.tags.join(", ")),
            };
            lines.push(format!(
                "- {}: \"{}\"{} [{folder}{tags}]",
                m.name,
                m.title.as_deref().unwrap_or("Untitled"),
                date.unwrap_or_default()
            ));
        }
        if !self.tasks.is_empty() {
            lines.push("Action items:".into());
        } else if self.has_loose_tasks {
            lines.push("Action items: none toggleable because unfiled meetings cannot store done marks (propose moving the meeting to a folder first).".into());
        }
        for t in &self.tasks {
            let state = if t.is_done { "done" } else { "open" };
            let owner = t.owner.as_deref().filter(|o| !o.is_empty());
            let owner = owner.map_or(String::new(), |o| format!(" (owner: {o})"));
            lines.push(format!(
                "- {}: [{state}] \"{}\"{owner} [from {}]",
                t.name, t.text, t.of
            ));
        }
        if !self.folders.is_empty() {
            lines.push("Folders:".into());
        }
        let folders = self.folders.iter();
        lines.extend(folders.map(|f| format!("- {}: \"{}\"", f.name, f.path)));
        if !self.voices.is_empty() {
            lines.push("Speakers:".into());
        }
        for v in &self.voices {
            let filled = |t: &Option<String>| t.clone().filter(|t| !t.is_empty());
            let shown = voice_name(&v.label);
            let label = match shown == v.label {
                true => shown,
                false => format!("{shown} (label: {})", v.label),
            };
            let person = filled(&v.person);
            let named = person
                .as_ref()
                .map_or(" (unnamed)".into(), |p| format!(" -> \"{p}\""));
            let merged = filled(&v.merged_into)
                .map_or(String::new(), |into| format!(" [merged into {into}]"));
            let quote = filled(&v.quote).filter(|_| person.is_none());
            let quote = quote.map_or(String::new(), |q| format!(" — quote: \"{q}\""));
            lines.push(format!(
                "- {}: {label}{named}{merged}{quote} [in {}]",
                v.name, v.of
            ));
        }
        lines.extend([
            String::new(),
            "ACTION PROPOSALS (safe — user must confirm Apply unless project auto-allow is on):".into(),
            "When the user asks to perform OR help define/identify/organize any of these 5 changes (for example identifying/naming speakers, tagging, moving to folders, renaming, or completing action items), explain concisely in the user's language AND emit one confirmation proposal per confident change so the UI shows 1-click Apply cards.".into(),
            match with_tools {
                true => "You may call `propose_action` OR append fenced `openstyle-action` blocks using ONLY these exact JSON schemas and short IDs (M#, A#, F#, SP#). Copy exact tag names, titles, folder names, and person names verbatim:",
                false => "Append one fenced block per change using ONLY these exact JSON schemas and short IDs (M#, A#, F#, SP#). Copy exact tag names, titles, folder names, and person names verbatim:",
            }
            .into(),
        ]);
        lines.extend(RULES.map(Into::into));
        lines.join("\n")
    }
}

/// One change, as the database has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    SetActionItemDone {
        folder_id: String,
        item_key: String,
        task: String,
        done: bool,
        meeting_id: String,
        meeting_title: Option<String>,
    },
    SetMeetingTags {
        meeting_id: String,
        meeting_title: Option<String>,
        add: Vec<String>,
        remove: Vec<String>,
    },
    MoveMeeting {
        meeting_ids: Vec<String>,
        meeting_titles: Vec<String>,
        folder_id: Option<String>,
        folder_name: Option<String>,
        /// A new folder.
        #[serde(default)]
        create_folder_name: Option<String>,
    },
    RenameMeeting {
        meeting_id: String,
        current_title: Option<String>,
        new_title: String,
    },
    RenameSpeaker {
        meeting_id: String,
        meeting_title: Option<String>,
        speaker_label: String,
        current_name: Option<String>,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        merged_into: Option<String>,
        #[serde(default)]
        merged_into_name: Option<String>,
    },
}

impl Action {
    pub fn meetings(&self) -> &[String] {
        match self {
            Self::MoveMeeting { meeting_ids, .. } => meeting_ids,
            Self::SetActionItemDone { meeting_id, .. }
            | Self::SetMeetingTags { meeting_id, .. }
            | Self::RenameMeeting { meeting_id, .. }
            | Self::RenameSpeaker { meeting_id, .. } => std::slice::from_ref(meeting_id),
        }
    }

    /// In one line, for the record and for an answer without a text.
    pub fn summary(&self) -> String {
        match self {
            Self::SetActionItemDone { done, task, .. } => {
                format!("{}: \"{task}\"", if *done { "Mark done" } else { "Reopen" })
            }
            Self::SetMeetingTags {
                meeting_title,
                add,
                remove,
                ..
            } => {
                let all = [(add, '+'), (remove, '-')].into_iter();
                let parts = all
                    .filter(|(tags, _)| !tags.is_empty())
                    .map(|(tags, sign)| format!("{sign}{}", tags.join(&format!(", {sign}"))));
                let title = meeting_title.as_deref().unwrap_or("Untitled");
                format!("Tags ({title}): {}", parts.collect::<Vec<_>>().join(" "))
            }
            Self::MoveMeeting {
                meeting_ids,
                folder_name,
                create_folder_name,
                ..
            } => {
                let to = create_folder_name.as_ref().or(folder_name.as_ref());
                format!(
                    "Move {} meeting(s) -> {}",
                    meeting_ids.len(),
                    to.map_or("Unfiled", |t| t)
                )
            }
            Self::RenameMeeting {
                current_title,
                new_title,
                ..
            } => format!(
                "Rename \"{}\" -> \"{new_title}\"",
                current_title.as_deref().unwrap_or("Untitled")
            ),
            Self::RenameSpeaker {
                speaker_label,
                current_name,
                display_name,
                merged_into,
                merged_into_name,
                ..
            } => {
                let from = current_name.as_ref().unwrap_or(speaker_label);
                match merged_into.as_ref().filter(|i| !i.is_empty()) {
                    Some(into) => format!(
                        "Merge speaker \"{from}\" -> \"{}\"",
                        merged_into_name.as_ref().unwrap_or(into)
                    ),
                    None => format!(
                        "Rename speaker \"{from}\" -> \"{}\"",
                        display_name.as_deref().unwrap_or_default()
                    ),
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    Applied,
    Dismissed,
    Failed,
}

/// A change that waits for the person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub action: Action,
    pub summary: String,
    pub status: State,
    /// Nobody had to say yes: the person always allows changes in this folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_applied: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The folder that "always allow" means.
    #[serde(default)]
    pub project_folder_id: Option<String>,
    #[serde(default)]
    pub project_folder_name: Option<String>,
}

/// The same change only once, and not too many.
pub fn once(all: Vec<Proposal>) -> Vec<Proposal> {
    let mut out: Vec<Proposal> = vec![];
    for p in all {
        if out.len() < MOST && !out.iter().any(|o| o.action == p.action) {
            out.push(p);
        }
    }
    out
}

/// An answer without the blocks for the app, and what is in these blocks. A block that is no JSON is gone.
pub fn split(answer: &str) -> (String, Vec<Value>) {
    let blocks = re!(
        r"^[ \t]{0,3}```openstyle-action\b[^\r\n]*\r?\n([\s\S]*?)^[ \t]{0,3}```\s*(?:\r?\n)?",
        "im"
    );
    let mut all = vec![];
    for m in blocks.all(answer) {
        let body = m.group(1).map_or("", |r| js::trim(&answer[r]));
        match serde_json::from_str(body) {
            Ok(Value::Array(some)) => all.extend(some),
            Ok(one) => all.push(one),
            Err(_) => {}
        }
    }
    let text = blocks.remove_all(answer);
    let text = re!(r"\n{3,}", "").replace_all(&text, |_| "\n\n".into());
    (js::trim(&text).into(), all)
}

/// The same for an answer that can have a block without its end: nobody reads that part. `is_short`: the answer stopped
/// in the middle, perhaps in the first line of a block.
pub fn without_rest(text: &str, is_short: bool) -> String {
    let open = re!(r"(?:^|(?<=\n))[ \t]{0,3}```openstyle-action\b[\s\S]*$", "i");
    let text = open.remove_all(text);
    let start = text.rfind('\n').map_or(0, |at| at + 1);
    let line = text[start..].trim_start_matches([' ', '\t']).to_lowercase();
    // The same three signs also end a block of code of the model.
    let signs = re!(r"^[ \t]{0,3}```", "m");
    let in_code = signs.matches(&text[..start]).len() % 2 == 1;
    let can_be = !line.is_empty() && "```openstyle-action".starts_with(&line);
    let text = match is_short && can_be && !in_code {
        true => &text[..start],
        false => &text,
    };
    js::trim(text).into()
}

/// Keeps the blocks for the app out of the text that the person sees grow. All other text goes through at once.
#[derive(Default)]
pub struct Curtain {
    /// The start of a line that can still become a block.
    line: String,
    is_down: bool,
}

impl Curtain {
    pub fn push(&mut self, text: &str) -> String {
        let all = std::mem::take(&mut self.line) + text;
        let (mut rest, mut out) = (&*all, String::new());
        while let Some(at) = rest.find('\n') {
            let (line, next) = rest.split_at(at + 1);
            rest = next;
            let bare = line.strip_suffix('\n').unwrap_or(line);
            let bare = bare.strip_suffix('\r').unwrap_or(bare);
            if self.is_down {
                self.is_down = !re!(r"^[ \t]{0,3}```\s*$", "").test(bare);
            } else if re!(r"^[ \t]{0,3}```openstyle-action\b", "i").test(bare) {
                self.is_down = true;
            } else {
                out += line;
            }
        }
        let can_be = rest.len() <= 24 && re!(r"^[ \t]{0,3}`{1,3}[a-z-]*$", "i").test(rest);
        match self.is_down || can_be {
            true => self.line = rest.into(),
            false => out += rest,
        }
        out
    }

    /// The text is complete.
    pub fn end(&mut self) -> String {
        let rest = std::mem::take(&mut self.line);
        match std::mem::take(&mut self.is_down) {
            true => String::new(),
            false => rest,
        }
    }
}
