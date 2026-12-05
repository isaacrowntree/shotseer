//! The tool contract's wire types (docs/tools/contract.md, version [`CONTRACT`]): what `describe`
//! prints and the JSON lines `run` and `prepare` emit. Unknown fields and unknown events are
//! ignored (additions keep the contract number, §6).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The contract version this Shotseer speaks.
pub const CONTRACT: u32 = 1;

/// `<tool> describe --json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Describe {
    pub contract: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub licence: Option<String>,
    pub inputs: Inputs,
    pub outputs: Outputs,
    /// JSON Schema (object of integer/number/boolean/string/enum properties).
    pub params: Value,
    #[serde(default)]
    pub presets: Vec<Preset>,
    #[serde(default)]
    pub preview: Preview,
    #[serde(default)]
    pub hardware: Hardware,
    #[serde(default)]
    pub models: Vec<Model>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inputs {
    /// "photo" | "clip" | "folder"
    pub kinds: Vec<String>,
    /// File extensions, lower case, without the dot.
    #[serde(default)]
    pub formats: Vec<String>,
    #[serde(default = "one")]
    pub min: u32,
    #[serde(default)]
    pub max: Option<u32>,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Outputs {
    pub kind: String,
    #[serde(default)]
    pub suffix: String,
    /// "same" or an extension.
    #[serde(default)]
    pub format: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub params: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename = "ToolPreview")]
pub struct Preview {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub max_edge: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename = "ToolHardware")]
pub struct Hardware {
    /// What the tool can use: "cuda" | "coreml" | "mps" | "cpu" | …
    #[serde(default)]
    pub uses: Vec<String>,
    /// What works on this machine now; empty = it can't run here (see `note`).
    #[serde(default)]
    pub available: Vec<String>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename = "ToolModel")]
pub struct Model {
    pub name: String,
    #[serde(default)]
    #[specta(type = f64)]
    pub bytes: u64,
    #[serde(default)]
    pub present: bool,
}

/// One JSON line from `run` / `prepare`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "event", rename_all = "lowercase", rename = "ToolEvent")]
pub enum Event {
    Start {
        #[serde(default)]
        total: u32,
    },
    Progress {
        #[serde(default)]
        input: Option<String>,
        #[serde(default)]
        done: Option<u32>,
        #[serde(default)]
        total: Option<u32>,
        #[serde(default)]
        stage: Option<String>,
        #[serde(default)]
        #[specta(type = Option<f64>)]
        bytes: Option<u64>,
        #[serde(default)]
        #[specta(type = Option<f64>)]
        total_bytes: Option<u64>,
    },
    Result {
        input: String,
        output: String,
        #[serde(default)]
        #[specta(type = f64)]
        ms: u64,
        #[serde(default)]
        preview: bool,
        /// One output made from several inputs (a timeline, a reel): all of them, `input` first.
        /// Each of them is covered by this result (§2, an addition: v1 front ends see `input`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inputs: Vec<String>,
        /// Every file made from this input when there are several (per-subject clips): `output` first.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        outputs: Vec<String>,
        /// What the output is ("photo" | "clip" | "file" | "folder") when a parameter changes it
        /// from `describe`'s `outputs.kind`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    Error {
        #[serde(default)]
        input: Option<String>,
        message: String,
        #[serde(default)]
        code: Option<String>,
    },
    End {
        #[serde(default)]
        ok: u32,
        #[serde(default)]
        failed: u32,
        #[serde(default)]
        cancelled: bool,
    },
    /// An event this Shotseer doesn't know (a later contract addition): ignored.
    #[serde(other)]
    Other,
}

impl Event {
    /// For a `result`: the inputs it covers and the files it made (each list at least one long).
    pub fn made(&self) -> Option<Made> {
        let Event::Result { input, output, inputs, outputs, kind, .. } = self else { return None };
        let mut ins = if inputs.is_empty() { vec![input.clone()] } else { inputs.clone() };
        if !ins.contains(input) {
            ins.insert(0, input.clone());
        }
        let mut outs = if outputs.is_empty() { vec![output.clone()] } else { outputs.clone() };
        if !outs.contains(output) {
            outs.insert(0, output.clone());
        }
        Some(Made { inputs: ins, outputs: outs, kind: kind.clone() })
    }
}

/// One `result`: what it was made from and what it made.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename = "ToolMade")]
pub struct Made {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub kind: Option<String>,
}

/// How a run ended, from its exit code (contract §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename = "ToolExit")]
pub enum Exit {
    /// 0: every input succeeded.
    Ok,
    /// 1: some failed (see the errors).
    SomeFailed,
    /// 2: bad arguments or params.
    BadArgs,
    /// 3: can't run on this machine.
    CantRun,
    /// 130: cancelled.
    Cancelled,
    /// Anything else (a crash).
    Other(i32),
}

impl Exit {
    pub fn from_code(code: i32) -> Exit {
        match code {
            0 => Exit::Ok,
            1 => Exit::SomeFailed,
            2 => Exit::BadArgs,
            3 => Exit::CantRun,
            130 => Exit::Cancelled,
            c => Exit::Other(c),
        }
    }
}

// ---------- the parameter panel ----------

/// One control of a tool's panel, read from its `params` schema (§1: slider, switch, choice, text).
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename = "ToolParam")]
pub struct Param {
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub control: Control,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "lowercase", rename = "ToolControl")]
pub enum Control {
    Slider { min: f64, max: f64, step: f64, default: f64, unit: Option<String>, integer: bool },
    Switch { default: bool },
    Choice { options: Vec<String>, default: String },
    Text { default: String },
}

impl Describe {
    /// The panel's controls in `x-order` (then any others, alphabetically). Properties a front end
    /// can't draw are left out (and reported by `shotseer tools check`).
    pub fn controls(&self) -> Vec<Param> {
        let Some(props) = self.params.get("properties").and_then(Value::as_object) else { return vec![] };
        let mut keys: Vec<String> = self
            .params
            .get("x-order")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|k| k.as_str().map(str::to_string)).filter(|k| props.contains_key(k)).collect())
            .unwrap_or_default();
        let mut rest: Vec<String> = props.keys().filter(|k| !keys.contains(k)).cloned().collect();
        rest.sort();
        keys.extend(rest);
        keys.into_iter().filter_map(|k| param(&k, &props[&k])).collect()
    }

    /// Every parameter's default.
    pub fn defaults(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        for p in self.controls() {
            let v = match p.control {
                Control::Slider { default, integer: true, .. } => Value::from(default.round() as i64),
                Control::Slider { default, .. } => Value::from(default),
                Control::Switch { default } => Value::from(default),
                Control::Choice { default, .. } | Control::Text { default } => Value::from(default),
            };
            m.insert(p.key, v);
        }
        m
    }

    /// Short "why not here" for a tool whose `hardware.available` is empty.
    pub fn cant_run_here(&self) -> Option<String> {
        if !self.hardware.available.is_empty() {
            return None;
        }
        let note = self.hardware.note.trim();
        Some(if note.is_empty() { format!("{} can't run on this computer.", self.name) } else { note.to_string() })
    }
}

/// One schema property as a control, if it's one a front end can draw.
pub fn param(key: &str, spec: &Value) -> Option<Param> {
    let title = spec.get("title").and_then(Value::as_str).unwrap_or(key).to_string();
    let description = spec.get("description").and_then(Value::as_str).map(str::to_string);
    let num = |k: &str| spec.get(k).and_then(Value::as_f64);
    let control = if let Some(opts) = spec.get("enum").and_then(Value::as_array) {
        let options: Vec<String> = opts.iter().filter_map(|o| o.as_str().map(str::to_string)).collect();
        if options.is_empty() || options.len() != opts.len() {
            return None;
        }
        let default =
            spec.get("default").and_then(Value::as_str).filter(|d| options.iter().any(|o| o == d)).unwrap_or(&options[0]).to_string();
        Control::Choice { options, default }
    } else {
        match spec.get("type").and_then(Value::as_str)? {
            t @ ("integer" | "number") => {
                let (min, max) = (num("minimum")?, num("maximum")?);
                if min.partial_cmp(&max) != Some(std::cmp::Ordering::Less) {
                    return None;
                }
                let integer = t == "integer";
                let step =
                    num("multipleOf").filter(|s| *s > 0.0).unwrap_or(if integer { 1.0 } else { ((max - min) / 100.0).max(f64::EPSILON) });
                let default = num("default").unwrap_or(min).clamp(min, max);
                Control::Slider { min, max, step, default, unit: spec.get("unit").and_then(Value::as_str).map(str::to_string), integer }
            }
            "boolean" => Control::Switch { default: spec.get("default").and_then(Value::as_bool).unwrap_or(false) },
            "string" => Control::Text { default: spec.get("default").and_then(Value::as_str).unwrap_or("").to_string() },
            _ => return None,
        }
    };
    Some(Param { key: key.to_string(), title, description, control })
}

/// `params` limited to what the schema allows: unknown keys dropped, numbers clamped to their
/// range (and rounded for integers), wrong types replaced by the default. The UI never sends a
/// tool something that would make it exit 2.
pub fn clean_params(d: &Describe, given: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    let mut out = d.defaults();
    for p in d.controls() {
        let Some(v) = given.get(&p.key) else { continue };
        let ok = match &p.control {
            Control::Slider { min, max, integer, .. } => v.as_f64().map(|x| {
                let x = x.clamp(*min, *max);
                if *integer { Value::from(x.round() as i64) } else { Value::from(x) }
            }),
            Control::Switch { .. } => v.as_bool().map(Value::from),
            Control::Choice { options, .. } => v.as_str().filter(|s| options.iter().any(|o| o == s)).map(Value::from),
            Control::Text { .. } => v.as_str().map(Value::from),
        };
        if let Some(v) = ok {
            out.insert(p.key, v);
        }
    }
    out
}
