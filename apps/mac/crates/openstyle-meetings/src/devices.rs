//! Which microphone a recording opens, and when the person must confirm the devices
//! (`meeting-devices.ts`).
//!
//! When the sound goes to a Bluetooth headset, macOS can also make the microphone of the headset the
//! default, and it does not say so. The sound of the headset then gets bad. So a default microphone
//! that belongs to the headset is not used, unless the person chose it in the settings.

use openstyle_providers::js;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub uid: String,
    pub name: String,
    /// The four characters of Core Audio, for example "blue" or "bltn".
    pub transport: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ref {
    pub uid: String,
    pub name: String,
}

/// The answer of `macos-meeting-capture --list-devices`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub default_input: Option<String>,
    pub default_output: Option<String>,
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pair {
    pub input: Option<Ref>,
    pub output: Option<Ref>,
}

/// The setting `meeting_audio_devices`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    /// The last default microphone that was not that of a headset by accident.
    pub user_default_input_uid: Option<String>,
    pub last_meeting: Option<Pair>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// `None`: the chosen microphone is not there.
    pub input: Option<Device>,
    pub input_name: Option<String>,
    pub output: Option<Device>,
    /// The microphone of the headset that the plan does not use.
    pub skipped_input: Option<Device>,
    /// Not the devices of the last meeting.
    pub changed: bool,
    pub previous: Option<Pair>,
}

/// What the person confirmed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Confirmed {
    pub input: Option<String>,
    pub output: Option<String>,
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(Into::into)
}

impl Snapshot {
    pub fn parse(line: &str) -> Option<Self> {
        let all: Value = serde_json::from_str(line).ok()?;
        let devices = |key: &str| {
            let list = all[key].as_array()?.iter();
            let good = list.filter_map(|d| Device::deserialize(d).ok());
            Some(good.filter(|d| !d.uid.is_empty()).collect())
        };
        Some(Self {
            default_input: text(&all["defaultInput"]),
            default_output: text(&all["defaultOutput"]),
            inputs: devices("inputs")?,
            outputs: devices("outputs")?,
        })
    }

    fn input(&self) -> Option<&Device> {
        find(&self.inputs, self.default_input.as_deref())
    }

    fn output(&self) -> Option<&Device> {
        find(&self.outputs, self.default_output.as_deref())
    }

    /// The default microphone belongs to the headset that also plays the sound.
    fn is_headset_by_accident(&self) -> bool {
        let both = self.input().zip(self.output());
        both.is_some_and(|(input, output)| {
            // "58-18-62-16-6C-1F:input" and "58-18-62-16-6C-1F:output"
            let address = |d: &Device| d.uid.rsplit_once(':').map_or(d.uid.clone(), |a| a.0.into());
            input.is_bluetooth()
                && output.is_bluetooth()
                && (address(input) == address(output) || input.name == output.name)
        })
    }
}

impl Device {
    fn is_bluetooth(&self) -> bool {
        matches!(&*self.transport, "blue" | "blea")
    }
}

impl From<&Device> for Ref {
    fn from(d: &Device) -> Self {
        Self {
            uid: d.uid.clone(),
            name: d.name.clone(),
        }
    }
}

fn find<'d>(devices: &'d [Device], uid: Option<&str>) -> Option<&'d Device> {
    let uid = uid.filter(|u| !u.is_empty())?;
    devices.iter().find(|d| d.uid == uid)
}

/// Without the "Default - " and the "(Built-in)" that a browser adds. The helper has the same rule.
fn plain(name: &str) -> &str {
    let name = js::trim(name);
    let mut name = name.strip_prefix("Default - ").unwrap_or(name);
    while name.ends_with(')') {
        match name.rfind('(').map(|open| js::trim(&name[..open])) {
            Some(head) if !head.is_empty() => name = head,
            _ => break,
        }
    }
    name
}

/// The one microphone with this name. Two are as bad as none.
fn by_name<'d>(inputs: &'d [Device], name: &str) -> Option<&'d Device> {
    let mut same: Vec<&Device> = inputs.iter().filter(|d| d.name == name).collect();
    if same.is_empty() {
        let like = |d: &&Device| plain(&d.name) == plain(name);
        same = inputs.iter().filter(like).collect();
    }
    match same[..] {
        [one] => Some(one),
        _ => None,
    }
}

impl Memory {
    /// A bad setting is an empty memory.
    pub fn parse(setting: Option<&str>) -> Self {
        let all = setting.and_then(|s| serde_json::from_str(s).ok());
        let all: Value = all.unwrap_or_default();
        let last = &all["lastMeeting"];
        let device = |key: &str| Ref::deserialize(&last[key]).ok();
        Self {
            user_default_input_uid: text(&all["userDefaultInputUid"]),
            last_meeting: (last.is_object() || last.is_array()).then(|| Pair {
                input: device("input"),
                output: device("output"),
            }),
        }
    }

    pub fn see(&mut self, now: &Snapshot) {
        if let Some(input) = now.input().filter(|_| !now.is_headset_by_accident()) {
            self.user_default_input_uid = Some(input.uid.clone());
        }
    }

    /// The recording started with these devices.
    pub fn used(&mut self, plan: &Plan) {
        let named = plan.input_name.as_ref().filter(|n| !n.is_empty());
        let named = named.map(|name| Ref {
            uid: String::new(),
            name: name.clone(),
        });
        self.last_meeting = Some(Pair {
            input: plan.input.as_ref().map(Ref::from).or(named),
            output: plan.output.as_ref().map(Ref::from),
        });
    }

    /// The microphone in the place of that of the headset.
    fn instead<'d>(&self, now: &'d Snapshot, headset: &Device) -> Option<&'d Device> {
        let last = self.last_meeting.as_ref().and_then(|l| l.input.as_ref());
        let known = [
            self.user_default_input_uid.as_deref(),
            last.map(|l| &*l.uid),
        ];
        let known = known.into_iter().filter_map(|uid| find(&now.inputs, uid));
        let real = |d: &&Device| !d.is_bluetooth() && d.transport != "virt";
        let real = || now.inputs.iter().filter(real);
        let built_in = real().filter(|d| d.transport == "bltn");
        let mut all = known.chain(built_in).chain(real());
        all.find(|d| d.uid != headset.uid)
    }
}

/// `chosen`: the name of the microphone in the settings. `None`: that of macOS.
pub fn plan(now: &Snapshot, chosen: Option<&str>, memory: &Memory) -> Plan {
    let output = now.output();
    let mut skipped = None;
    let input = match chosen {
        Some(name) => by_name(&now.inputs, name),
        None => now.input().map(|input| {
            let other = now
                .is_headset_by_accident()
                .then(|| memory.instead(now, input));
            other
                .flatten()
                .inspect(|_| skipped = Some(input))
                .unwrap_or(input)
        }),
    };
    let name = input.map(|d| &*d.name).or(chosen);
    let same = |old: &Option<Ref>, new: Option<&Device>, name: Option<&str>| match (old, new) {
        (None, new) => new.is_none() && name.is_none(),
        (Some(old), Some(new)) => old.uid == new.uid,
        (Some(old), None) => Some(&*old.name) == name,
    };
    let previous = memory.last_meeting.clone();
    Plan {
        changed: previous.as_ref().is_some_and(|p| {
            !same(&p.input, input, name) || !same(&p.output, output, output.map(|d| &*d.name))
        }),
        input: input.cloned(),
        input_name: name.map(Into::into),
        output: output.cloned(),
        skipped_input: skipped.cloned(),
        previous,
    }
}

impl Plan {
    /// What the person confirms with this plan.
    pub fn keys(&self) -> Confirmed {
        let input = self.input.as_ref().map(|d| d.uid.clone());
        Confirmed {
            input: input.or(self.input_name.clone()),
            output: self.output.as_ref().map(|d| d.uid.clone()),
        }
    }

    pub fn needs_confirmation(&self, confirmed: Option<&Confirmed>) -> bool {
        self.changed && confirmed != Some(&self.keys())
    }
}
