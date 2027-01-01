//! The formats of the answers (`workflow/schemas.ts`).
//!
//! `limits`: the server cuts an answer that goes over the numbers in the schema. Small models need it:
//! without it one wrote the same point until its answer was full. The clouds do not take the numbers.

use super::{
    correct::plain_id,
    prompts::FULL_SEGMENT,
    speakers::{LONGEST_NAME, LONGEST_QUOTE},
    summary::{self, Stage},
    topics::LONGEST_TITLE,
};
use openstyle_providers::{
    format::{Format, Shape, list, text},
    js,
    profile::Profile,
    re,
};

const LONGEST_ITEM: usize = 300;
const LONGEST_OVERVIEW: usize = 1500;
const LONGEST_OWNER: usize = 80;

pub fn has_limits(profile: &Profile) -> bool {
    profile.is_own()
}

fn id(all: &[String]) -> Shape {
    Shape::Hint(all.to_vec(), |id| plain_id(id).into())
}

/// "Them 2" and "[2]" are "2".
pub fn plain_label(label: &str) -> String {
    let label = re!(r"^(?:them|speaker)\s*", "i").remove_first(plain_id(label));
    js::trim(&label).into()
}

/// `ids`: the texts that the model sees.
pub fn corrections(ids: &[String]) -> Format {
    let fix = vec![
        ("id", id(ids)),
        ("text", Shape::Text(None, Some(FULL_SEGMENT))),
    ];
    Format {
        name: "correct_chunk",
        version: 3,
        shape: Shape::Object(vec![("corrections", list(Shape::Object(fix), None))]),
    }
}

/// `ids`: the texts that the model sees. `labels`: the voices without a name.
pub fn speakers(ids: &[String], labels: &[String], limits: bool) -> Format {
    let most = |n| limits.then_some(n);
    let one = vec![
        ("segmentId", id(ids)),
        ("quote", text(most(LONGEST_QUOTE))),
        ("label", Shape::Hint(labels.to_vec(), plain_label)),
        ("kind", Shape::OneOf(&["name", "role"])),
        ("name", text(most(LONGEST_NAME))),
    ];
    let count = labels
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len();
    Format {
        name: "identify_speakers",
        version: 4,
        shape: Shape::Object(vec![("speakers", list(Shape::Object(one), most(count)))]),
    }
}

/// `tasks`: how many tasks the question about their time holds.
pub fn summary(stage: Stage, limits: bool, tasks: usize) -> Format {
    let most = |n| limits.then_some(n);
    let item = || text(most(LONGEST_ITEM));
    let proven = || {
        let quote = text(most(LONGEST_QUOTE));
        Shape::Object(vec![("quote", quote), ("text", item())])
    };
    let maybe = || Shape::Maybe(most(LONGEST_OWNER), summary::is_nothing);
    let (name, shape) = match stage {
        Stage::Decisions => ("summary_decisions", list(proven(), most(8))),
        Stage::ActionItems => {
            let task = vec![("task", item()), ("owner", maybe()), ("due", maybe())];
            ("summary_action_items", list(Shape::Object(task), most(10)))
        }
        Stage::ActionTiming => {
            let time = Shape::OneOf(&[summary::LATER, summary::NOW]);
            ("summary_action_timing", list(time, most(tasks)))
        }
        Stage::KeyPoints => ("summary_key_points", list(item(), most(16))),
        Stage::OpenQuestions => ("summary_open_questions", list(proven(), most(8))),
        Stage::Overview => ("summary_overview", text(most(LONGEST_OVERVIEW))),
    };
    Format {
        name,
        version: 2,
        shape: Shape::Object(vec![(stage.field(), shape)]),
    }
}

pub fn tags() -> Format {
    Format {
        name: "meeting_tags",
        version: 1,
        shape: Shape::Object(vec![("tags", list(text(None), None))]),
    }
}

pub fn title(limits: bool) -> Format {
    Format {
        name: "meeting_title",
        version: 1,
        shape: Shape::Object(vec![("title", text(limits.then_some(LONGEST_TITLE)))]),
    }
}
