//! The parts of a stored answer (`validations/src/chat.ts`). A new answer is one text with its proposals. The older
//! kinds are from earlier versions of the Electron app: here they become a text.

use crate::{actions::Proposal, cites::Cite};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Markdown {
        text: String,
        cites: Vec<String>,
    },
    ActionProposal(Box<Proposal>),
    Text {
        text: String,
        cites: Vec<String>,
        #[serde(default)]
        bullet: Option<bool>,
    },
    List {
        list: String,
        total: i64,
        items: Vec<Entry>,
    },
    Count {
        n: i64,
        what: String,
    },
    Status {
        bullets: Vec<String>,
        open_actions: i64,
        open_questions: i64,
    },
    ReadOnly,
    Clarify {
        why: String,
        subject: Option<String>,
        options: Vec<Choice>,
    },
    NotFound {
        reason: String,
        nearest: Vec<Cite>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub text: String,
    pub meeting_id: Option<String>,
    pub meeting_title: Option<String>,
    pub item_id: Option<String>,
    pub done: Option<bool>,
    pub owner: Option<String>,
    pub due: Option<String>,
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub key: Option<String>,
    pub ask: String,
}

fn what(kind: &str, n: i64) -> String {
    let (one, many) = match kind {
        "action_items" => ("task", "tasks"),
        "decisions" => ("decision", "decisions"),
        "open_questions" => ("open question", "open questions"),
        _ => ("meeting", "meetings"),
    };
    format!("{n} {}", if n == 1 { one } else { many })
}

fn marks(labels: &[String]) -> String {
    let marks: String = labels.iter().map(|l| format!("[{l}]")).collect();
    if marks.is_empty() {
        marks
    } else {
        format!(" {marks}")
    }
}

impl Block {
    /// `None`: a proposal, which is no text.
    pub fn text(&self) -> Option<String> {
        Some(match self {
            Self::ActionProposal(_) => return None,
            Self::Markdown { text, .. } => text.clone(),
            Self::Text {
                text,
                cites,
                bullet,
            } => {
                let sign = if *bullet == Some(true) { "- " } else { "" };
                format!("{sign}{text}{}", marks(cites))
            }
            Self::List { list, total, items } => {
                let lines = items.iter().map(|i| {
                    let more = [
                        i.owner.clone(),
                        i.due.clone(),
                        i.meeting_title.clone(),
                        (i.done == Some(true)).then(|| "done".into()),
                    ];
                    let more: Vec<String> = more.into_iter().flatten().collect();
                    let more = match more.is_empty() {
                        true => String::new(),
                        false => format!(" ({})", more.join(", ")),
                    };
                    let label: Vec<String> = i.label.iter().cloned().collect();
                    format!("\n- {}{more}{}", i.text, marks(&label))
                });
                format!("{}:\n{}", what(list, *total), lines.collect::<String>())
            }
            Self::Count { n, what: kind } => format!("{}.", what(kind, *n)),
            Self::Status {
                bullets,
                open_actions,
                open_questions,
            } => {
                let lines: String = bullets.iter().map(|b| format!("- {b}\n")).collect();
                format!(
                    "{lines}\n{}, {}.",
                    what("action_items", *open_actions),
                    what("open_questions", *open_questions)
                )
            }
            Self::ReadOnly => "Openstyle did not change anything.".into(),
            Self::Clarify { options, .. } => {
                let lines = options.iter().map(|o| format!("\n- {}", o.label));
                format!("What do you mean?\n{}", lines.collect::<String>())
            }
            Self::NotFound { nearest, .. } => {
                let labels: Vec<String> = nearest.iter().map(|c| c.label.clone()).collect();
                let near = match labels.is_empty() {
                    true => String::new(),
                    false => format!(" The nearest places:{}", marks(&labels)),
                };
                format!("Openstyle found no answer in these meetings.{near}")
            }
        })
    }
}

/// The whole answer as one text. Two lines of one list stay together.
pub fn text(blocks: &[Block]) -> String {
    let mut out = String::new();
    let mut was_line = false;
    for block in blocks {
        let Some(text) = block.text() else { continue };
        let is_line = matches!(
            block,
            Block::Text {
                bullet: Some(true),
                ..
            }
        );
        if !out.is_empty() {
            out += if is_line && was_line { "\n" } else { "\n\n" };
        }
        out += &text;
        was_line = is_line;
    }
    out
}
