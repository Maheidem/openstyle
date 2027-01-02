//! When a hotkey goes down and up, from the lines of `macos-key-listener`. The rules are those of
//! the Electron app (`key-listener.ts`, `hotkey-utils.ts`). A test runs both on the same lines.

use std::{collections::BTreeSet, time::Duration};

/// Fn alone counts only when no other key follows in this time.
pub const FN_ALONE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Down,
    Up,
}

/// The accelerator in one form, for example `ctrl+option+space` as `Control+Alt+Space`.
pub fn normalize(accelerator: &str) -> String {
    let part = |part: &str| {
        let part = part.trim();
        let lower = part.to_lowercase();
        let name = match lower.as_str() {
            "" => "",
            "fn" | "globe" => "Fn",
            "control" | "ctrl" => "Control",
            "command" | "cmd" | "meta" => "Command",
            "alt" | "option" => "Alt",
            "commandorcontrol" | "cmdorctrl" => "CommandOrControl",
            "return" | "enter" => "Return",
            "escape" | "esc" => "Escape",
            "delete" | "del" => "Delete",
            "rightalt" | "rightoption" => "RightAlt",
            "rightcontrol" | "rightctrl" => "RightControl",
            "rightshift" => "RightShift",
            "rightcommand" | "rightcmd" => "RightCommand",
            "rightsuper" | "rightwin" | "rightmeta" => "RightSuper",
            "mousebutton4" | "mouse4" => "MouseButton4",
            "mousebutton5" | "mouse5" => "MouseButton5",
            "shift" => "Shift",
            "space" => "Space",
            "backspace" => "Backspace",
            "tab" => "Tab",
            _ => {
                let mut letters = part.chars();
                let first = letters.next().map(|c| c.to_uppercase().to_string());
                return first.unwrap_or_default() + letters.as_str();
            }
        };
        name.to_owned()
    };
    let parts: Vec<_> = accelerator.split('+').map(part).collect();
    parts.join("+")
}

/// A hotkey without a modifier or a side mouse button would block normal typing.
pub fn valid(accelerator: &str) -> bool {
    const HOLDS: &str = "alt option control ctrl command cmd commandorcontrol cmdorctrl shift super meta win fn globe rightalt rightoption rightcontrol rightctrl rightshift rightcommand rightcmd rightsuper rightwin rightmeta mousebutton4 mousebutton5";
    let parts: Vec<_> = accelerator.split('+').map(str::trim).collect();
    accelerator.bytes().all(|b| (0x20..=0x7e).contains(&b))
        && parts.iter().all(|p| !p.is_empty())
        && parts.iter().any(|p| {
            let p = p.to_lowercase();
            HOLDS.split(' ').any(|h| h == p)
        })
}

/// The modifiers of an accelerator, where a side does not count, and its key.
fn parts(accelerator: &str) -> (BTreeSet<&'static str>, Option<String>) {
    let (mut modifiers, mut key) = (BTreeSet::new(), None);
    let parts = accelerator.split('+').map(|p| p.trim().to_lowercase());
    for part in parts.filter(|p| !p.is_empty()) {
        let kind = match part.as_str() {
            "alt" | "option" | "rightalt" | "rightoption" => "option",
            "control" | "ctrl" | "rightcontrol" | "rightctrl" => "control",
            "shift" | "rightshift" => "shift",
            "command" | "cmd" | "meta" | "super" | "win" | "rightcommand" | "rightcmd"
            | "rightsuper" | "rightwin" | "rightmeta" => "command",
            "commandorcontrol" | "cmdorctrl" => "commandorcontrol",
            "fn" | "globe" => "fn",
            _ => {
                key = Some(part);
                continue;
            }
        };
        modifiers.insert(kind);
    }
    (modifiers, key)
}

/// It has a key, and not only modifiers.
pub fn has_key(accelerator: &str) -> bool {
    parts(accelerator).1.is_some()
}

/// The same keys, in any order.
pub fn same(a: &str, b: &str) -> bool {
    let sorted = |h: &str| {
        let all = normalize(h);
        let mut all: Vec<String> = all.split('+').map(Into::into).collect();
        all.sort();
        all
    };
    sorted(a) == sorted(b)
}

/// Who presses `longer` also presses `first`: Control and Option come before Control, Option and K.
pub fn comes_before(first: &str, longer: &str) -> bool {
    let (own, key) = parts(first);
    let (all, longer_key) = parts(longer);
    key.is_none() && !own.is_empty() && longer_key.is_some() && own.is_subset(&all)
}

fn category(token: &str) -> Option<&'static str> {
    Some(match token {
        "alt" | "option" => "option",
        "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => "control",
        "shift" => "shift",
        "fn" | "globe" => "fn",
        "meta" | "super" | "command" | "cmd" => "command",
        _ => return None,
    })
}

fn of_right(key: &str) -> Option<&'static str> {
    Some(match key {
        "rightoption" | "rightalt" => "option",
        "rightcommand" => "command",
        "rightcontrol" => "control",
        "rightshift" => "shift",
        _ => return None,
    })
}

fn key_name(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    match lower.as_str() {
        "backspace" | "del" => "delete".into(),
        "enter" => "return".into(),
        "esc" => "escape".into(),
        _ => lower,
    }
}

pub struct Matcher {
    hotkey: String,
    modifiers: BTreeSet<&'static str>,
    key: Option<String>,
    /// Right modifiers that are down, by name.
    right: BTreeSet<String>,
    /// Modifiers that are down, by kind.
    flags: BTreeSet<String>,
    fn_down: bool,
    active: bool,
    /// Fn alone went down: the number of this press. After `FN_ALONE`, call `alone`.
    waits: Option<u64>,
    presses: u64,
}

impl Matcher {
    pub fn new(accelerator: &str) -> Self {
        let hotkey = accelerator.to_lowercase();
        let (mut modifiers, mut key) = (BTreeSet::new(), None);
        for part in hotkey.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match category(part) {
                Some(kind) => _ = modifiers.insert(kind),
                None => key = Some(part.to_owned()),
            }
        }
        Self {
            hotkey,
            modifiers,
            key,
            right: BTreeSet::new(),
            flags: BTreeSet::new(),
            fn_down: false,
            active: false,
            waits: None,
            presses: 0,
        }
    }

    pub fn waits(&self) -> Option<u64> {
        self.waits
    }

    /// `FN_ALONE` is over.
    pub fn alone(&mut self) -> Option<Edge> {
        self.waits.take()?;
        (self.fn_down && !self.others()).then(|| self.down())
    }

    /// The helper starts again with no key down. The key-up of a held hotkey never comes.
    pub fn reset(&mut self) -> Option<Edge> {
        let held = self.active;
        self.right.clear();
        self.flags.clear();
        (self.fn_down, self.active, self.waits) = (false, false, None);
        held.then_some(Edge::Up)
    }

    pub fn line(&mut self, line: &str) -> Option<Edge> {
        let only_fn = self.hotkey == "fn" || self.hotkey == "globe";
        let (kind, name) = line.split_once(':').unwrap_or((line, ""));
        let lower = name.to_lowercase();
        match kind {
            "FN_DOWN" => {
                self.fn_down = true;
                if !only_fn {
                    return self.matches();
                }
                if line == "FN_DOWN" {
                    self.presses += 1;
                    self.waits = Some(self.presses);
                }
                None
            }
            "FN_UP" => {
                self.fn_down = false;
                self.waits = None;
                if only_fn {
                    self.up_if(true)
                } else {
                    self.released()
                }
            }
            "RIGHT_MOD_DOWN" => {
                self.right.insert(lower);
                self.not_alone();
                self.matches()
            }
            "RIGHT_MOD_UP" => {
                self.right.remove(&lower);
                if self.right_key() == lower {
                    self.up_if(true)
                } else {
                    self.released()
                }
            }
            "MODIFIER_UP" => {
                self.flags.remove(&lower);
                self.right.retain(|key| !key.contains(&lower));
                self.released()
            }
            "FLAGS" if line.contains(':') => {
                let flags = name.split(',').map(|f| f.trim().to_lowercase());
                self.flags = flags.filter(|f| !f.is_empty()).collect();
                self.not_alone();
                // Only one of the two can happen: the second needs all the modifiers.
                self.released().or_else(|| self.matches())
            }
            "KEY_DOWN" | "MOUSE_BUTTON_DOWN" => self.key(name, true),
            "KEY_UP" | "MOUSE_BUTTON_UP" => self.key(name, false),
            _ => None,
        }
    }

    fn down(&mut self) -> Edge {
        self.active = true;
        Edge::Down
    }

    fn up_if(&mut self, ends: bool) -> Option<Edge> {
        let up = self.active && ends;
        self.active &= !up;
        up.then_some(Edge::Up)
    }

    fn released(&mut self) -> Option<Edge> {
        let held = self.holds_all();
        self.up_if(!held)
    }

    fn key(&mut self, name: &str, down: bool) -> Option<Edge> {
        let own = self.key.as_deref().map(key_name) == Some(key_name(name));
        if !own || !self.holds_all() {
            return None;
        }
        match down {
            true => (!self.active).then(|| self.down()),
            false => self.up_if(true),
        }
    }

    /// For a hotkey of modifiers only.
    fn matches(&mut self) -> Option<Edge> {
        if self.active || self.hotkey == "fn" || self.hotkey == "globe" {
            return None;
        }
        let hit = self.right.contains(self.right_key())
            || self.key.is_none() && !self.modifiers.is_empty() && self.holds_all();
        hit.then(|| self.down())
    }

    fn right_key(&self) -> &str {
        match self.hotkey.as_str() {
            "rightalt" => "rightoption",
            other => other,
        }
    }

    fn held(&self) -> BTreeSet<&str> {
        let right = self.right.iter().filter_map(|key| of_right(key));
        let flags = self.flags.iter().map(String::as_str);
        flags
            .chain(right)
            .chain(self.fn_down.then_some("fn"))
            .collect()
    }

    fn holds_all(&self) -> bool {
        let held = self.held();
        self.modifiers.iter().all(|m| held.contains(m))
    }

    fn others(&self) -> bool {
        self.held().iter().any(|kind| *kind != "fn")
    }

    fn not_alone(&mut self) {
        if self.others() {
            self.waits = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The class of the Electron app gets the same random lines.
    #[test]
    fn the_same_edges_as_the_electron_app() {
        let tool = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/electron-db/keys.mjs"
        );
        let out = std::process::Command::new("node")
            .arg(tool)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{error}");
        let all: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let text = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
        for name in all["names"].as_array().unwrap() {
            let from = text(&name[0]);
            assert_eq!(normalize(&from), text(&name[1]), "{from}");
            assert_eq!(valid(&from), name[2].as_bool().unwrap(), "{from}");
        }
        let (mut before, mut with_key) = (0, 0);
        for (i, from) in all["names"].as_array().unwrap().iter().enumerate() {
            let from = text(&from[1]);
            let (chat, others) = (&all["chords"][i][0], all["chords"][i][1].as_array());
            // An empty one is the usual one.
            if !from.is_empty() {
                let own = (valid(&from) && has_key(&from)).then_some(&*from);
                assert_eq!(own, chat.as_str(), "{from}");
                with_key += usize::from(own.is_some());
            }
            for (other, is) in all["names"].as_array().unwrap().iter().zip(others.unwrap()) {
                let other = text(&other[1]);
                let is = is.as_bool().unwrap();
                assert_eq!(comes_before(&from, &other), is, "{from} {other}");
                before += usize::from(is);
            }
        }
        assert!(before >= 20 && with_key > 8, "{before} {with_key}");
        let mut edges = std::collections::BTreeMap::new();
        for run in all["runs"].as_array().unwrap() {
            let hotkey = text(&run["hotkey"]);
            let mut own = Matcher::new(&hotkey);
            for (i, step) in run["steps"].as_array().unwrap().iter().enumerate() {
                let line = text(&step[0]);
                let edge = match line.as_str() {
                    "wait" => own.alone(),
                    line => own.line(line),
                };
                let edge = edge.map(|e| if e == Edge::Down { "down" } else { "up" });
                assert_eq!(
                    edge.unwrap_or(""),
                    text(&step[1]),
                    "{hotkey}, step {i}: {line}"
                );
                *edges.entry(hotkey.clone()).or_insert(0) += usize::from(edge.is_some());
            }
        }
        println!("{edges:?}");
        assert!(
            edges.len() == 14 && edges.values().all(|n| *n >= 10),
            "{edges:?}"
        );
    }
}
