//! Portable project records: a claim that something holds at an exact commit, and a check
//! that someone ran against it. One UTF-8 YAML file per immutable ID, under a project's
//! `claims/` and `checks/` directories. Checks reuse catalog capture and journey references
//! and cite existing receipts (catalog verifications, tracker facts, UI reviews, logs) by
//! reference; see docs/project-record.md.
use crate::schema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = include_str!("../schema/project-record.schema.json");

/// The value permitted where an attribution field is not known.
pub const UNKNOWN: &str = "unknown";

pub type Problems = Vec<String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthorKind {
    Human,
    Agent,
    Automation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Author {
    pub kind: AuthorKind,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub system: String,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribution {
    pub principal: String,
    pub author: Author,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegator: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub os: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_worktree: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvidenceKind {
    Url,
    File,
    CatalogVerification,
    TrackerFact,
    UiReview,
}

/// A reference to a detached receipt that already exists elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub kind: EvidenceKind,
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Evidence a passing unit must include, as `verify_requires` in catalogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Requirement {
    Capture,
    Journey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub id: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<Requirement>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub record: String,
    pub version: u32,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    pub repository: String,
    pub commit: String,
    pub at: String,
    pub statement: String,
    pub attribution: Attribution,
    pub units: Vec<Unit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// The checker did the work it records.
    #[default]
    Observed,
    /// The results are imported from another system's report; a reported result is not
    /// an observation, so such a check never verifies a claim.
    Reported,
}
impl Basis {
    fn is_observed(&self) -> bool {
        *self == Basis::Observed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Command,
    Journey,
    Capture,
    Inspection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepOutcome {
    Passed,
    Failed,
    NotRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Passed,
    Failed,
    Partial,
    NotRun,
}
impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Partial => "partial",
            Outcome::NotRun => "not-run",
        })
    }
}
impl Outcome {
    /// Failed if any part failed; passed only if every part passed; not-run if none ran;
    /// partial otherwise. No parts is not-run.
    pub fn combine(parts: impl IntoIterator<Item = Outcome>) -> Outcome {
        let (mut any, mut passed, mut all) = (false, false, true);
        for part in parts {
            any = true;
            match part {
                Outcome::Failed => return Outcome::Failed,
                Outcome::Passed => passed = true,
                Outcome::Partial => {
                    passed = true;
                    all = false
                }
                Outcome::NotRun => all = false,
            }
        }
        match (any, passed, all) {
            (true, _, true) => Outcome::Passed,
            (_, false, _) => Outcome::NotRun,
            _ => Outcome::Partial,
        }
    }
}
impl From<StepOutcome> for Outcome {
    fn from(step: StepOutcome) -> Self {
        match step {
            StepOutcome::Passed => Outcome::Passed,
            StepOutcome::Failed => Outcome::Failed,
            StepOutcome::NotRun => Outcome::NotRun,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub method: Method,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_exit_code: Option<i64>,
    pub outcome: StepOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Environment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitResult {
    pub unit: String,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Environment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}
impl UnitResult {
    /// The outcome its steps support: a unit with no steps did not run.
    pub fn derived_outcome(&self) -> Outcome {
        Outcome::combine(self.steps.iter().map(|s| Outcome::from(s.outcome)))
    }
}

/// The exact selection and input digests recorded by an interaction-chain check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainRun {
    pub scope: String,
    pub selectors: Vec<String>,
    pub via: String,
    pub catalog: BTreeMap<String, String>,
    pub executed: BTreeMap<String, Vec<String>>,
    pub omitted: Vec<String>,
    pub worktree_sha256: String,
    pub index_sha256: String,
    pub inputs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub record: String,
    pub version: u32,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    pub claim: String,
    #[serde(default, skip_serializing_if = "Basis::is_observed")]
    pub basis: Basis,
    pub repository: String,
    pub commit: String,
    pub at: String,
    pub attribution: Attribution,
    pub environment: Environment,
    pub units: Vec<UnitResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_run: Option<Box<ChainRun>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Claim(Claim),
    Check(Check),
}
impl Record {
    pub fn id(&self) -> &str {
        match self {
            Record::Claim(c) => &c.id,
            Record::Check(c) => &c.id,
        }
    }
    /// `claim` or `check`; also the singular of the record's directory.
    pub fn kind(&self) -> &'static str {
        match self {
            Record::Claim(_) => "claim",
            Record::Check(_) => "check",
        }
    }
}

/// Parse and validate one record: the bundled schema, then the rules it cannot express.
pub fn parse(text: &str) -> Result<Record, Problems> {
    let text = &record_scalars(text).map_err(|e| vec![e])?;
    let yaml: serde_yaml::Value =
        serde_yaml::from_str(text).map_err(|e| vec![format!("YAML: {e}")])?;
    if let Some(key) = schema::non_string_key(&yaml) {
        return Err(vec![format!("YAML: mapping key {key:?} is not a string")]);
    }
    let mut value = serde_json::to_value(yaml).map_err(|e| vec![format!("YAML: {e}")])?;
    integral_numbers(text, &mut value);
    let kind = match value.get("record").and_then(Value::as_str) {
        Some(kind @ ("claim" | "check")) => kind,
        _ => return Err(vec!["$.record: must be \"claim\" or \"check\"".into()]),
    };
    let problems =
        schema::violations_of(&value, SCHEMA, kind).map_err(|e| vec![format!("schema: {e}")])?;
    if !problems.is_empty() {
        return Err(problems);
    }
    let record = if kind == "claim" {
        Record::Claim(serde_json::from_value(value).map_err(|e| vec![e.to_string()])?)
    } else {
        Record::Check(serde_json::from_value(value).map_err(|e| vec![e.to_string()])?)
    };
    let mut problems = Vec::new();
    match &record {
        Record::Claim(claim) => check_claim(claim, &mut problems),
        Record::Check(check) => check_check(check, &mut problems),
    }
    if problems.is_empty() {
        Ok(record)
    } else {
        Err(problems)
    }
}

/// The integer fields as written, read only to find the exact value of a decimal one.
#[derive(Deserialize)]
struct NumberText {
    version: Option<String>,
}

#[derive(Deserialize)]
struct CheckNumberText {
    units: Vec<UnitNumberText>,
}

#[derive(Deserialize)]
struct UnitNumberText {
    #[serde(default)]
    steps: Vec<StepNumberText>,
}

#[derive(Deserialize)]
struct StepNumberText {
    exit_code: Option<String>,
    expected_exit_code: Option<String>,
}

/// Writes each integer field given in decimal notation as an integer when its written value
/// is exactly one, as JSON Schema's `integer` counts `1.0`. The value comes from the text,
/// never from a rounded float, so `1.00000000000000001` stays a non-integer.
fn integral_numbers(text: &str, value: &mut Value) {
    fn replace(field: Option<&mut Value>, written: Option<&String>) {
        if let (Some(field), Some(written)) = (field, written) {
            if field.as_f64().is_some() && !field.is_i64() && !field.is_u64() {
                if let Some(integer) = exact_integer(written) {
                    *field = integer;
                }
            }
        }
    }
    if let Ok(numbers) = serde_yaml::from_str::<NumberText>(text) {
        replace(value.get_mut("version"), numbers.version.as_ref());
    }
    if value.get("record").and_then(Value::as_str) != Some("check") {
        return;
    }
    let Ok(numbers) = serde_yaml::from_str::<CheckNumberText>(text) else {
        return;
    };
    let Some(units) = value.get_mut("units").and_then(Value::as_array_mut) else {
        return;
    };
    for (unit, written) in units.iter_mut().zip(&numbers.units) {
        let Some(steps) = unit.get_mut("steps").and_then(Value::as_array_mut) else {
            continue;
        };
        for (step, written) in steps.iter_mut().zip(&written.steps) {
            replace(step.get_mut("exit_code"), written.exit_code.as_ref());
            replace(
                step.get_mut("expected_exit_code"),
                written.expected_exit_code.as_ref(),
            );
        }
    }
}

/// The integer a decimal numeral such as `-3.0` or `1.2e1` writes exactly, if it is one that
/// fits in 64 bits.
fn exact_integer(written: &str) -> Option<Value> {
    let (negative, unsigned) = match written.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, written.strip_prefix('+').unwrap_or(written)),
    };
    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    if exponent_digits.is_empty() || !exponent_digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if (whole.is_empty() && fraction.is_empty())
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{whole}{fraction}");
    let leading = digits.len() - digits.trim_start_matches('0').len();
    let digits = digits.trim_start_matches('0').trim_end_matches('0');
    if digits.is_empty() {
        return Some(Value::from(0u64));
    }
    let exponent = exponent.parse::<i64>().ok()?;
    // digits × 10^scale, where scale counts the zeros after the digits.
    let point =
        (i64::try_from(whole.len()).ok()? - i64::try_from(leading).ok()?).checked_add(exponent)?;
    let scale = point.checked_sub(i64::try_from(digits.len()).ok()?)?;
    if !(0..=20).contains(&scale) {
        return None;
    }
    let magnitude = format!("{digits}{}", "0".repeat(usize::try_from(scale).ok()?))
        .parse::<u64>()
        .ok()?;
    if !negative {
        return Some(Value::from(magnitude));
    }
    match i64::try_from(magnitude) {
        Ok(n) => Some(Value::from(-n)),
        Err(_) if magnitude == 1 << 63 => Some(Value::from(i64::MIN)),
        Err(_) => None,
    }
}

/// `text` checked against the YAML subset records use, so that no value's type depends on
/// which YAML schema a reader applies: no anchors, aliases or tags, and every integer written
/// in plain decimal (`0`, `42`, `-1`; not `01`, `+1`, `0x1F`, `0o17` or `0b1`). A decimal
/// too large for serde_yaml is respelled as a number it still reads as one. Text libyaml
/// cannot parse is left for serde_yaml to report.
fn record_scalars(text: &str) -> Result<std::borrow::Cow<'_, str>, String> {
    let Some(events) = yaml_events(text) else {
        return Ok(text.into());
    };
    let line = |at: usize| text[..at.min(text.len())].matches('\n').count() + 1;
    if let Some((at, what)) = events.decorated {
        return Err(format!(
            "YAML: line {}: records do not use {what}; write the value itself",
            line(at)
        ));
    }
    let mut out = String::new();
    let mut copied = 0;
    for scalar in events.scalars {
        let Ok(value) = std::str::from_utf8(&scalar.value) else {
            continue;
        };
        if !scalar.plain {
            continue;
        }
        let respelled = if core_int(value).is_some() || serde_only_int(value) {
            if !plain_decimal(value) {
                return Err(format!(
                    "YAML: line {}: write the integer {value:?} in plain decimal, or quote it \
                     if it is text",
                    line(scalar.start)
                ));
            }
            core_int(value)
        } else {
            infinite_float(value)
        };
        let Some(respelled) = respelled.filter(|r| r != value) else {
            continue;
        };
        if text.get(scalar.start..scalar.end) != Some(value) {
            return Err(format!(
                "YAML: line {}: write the number {value:?} on one line",
                line(scalar.start)
            ));
        }
        out.push_str(&text[copied..scalar.start]);
        out.push_str(&respelled);
        copied = scalar.end;
    }
    if copied == 0 {
        return Ok(text.into());
    }
    out.push_str(&text[copied..]);
    Ok(out.into())
}

/// `-?(0|[1-9][0-9]*)`.
fn plain_decimal(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
}

struct ScalarEvent {
    start: usize,
    end: usize,
    value: Vec<u8>,
    plain: bool,
}

struct YamlEvents {
    scalars: Vec<ScalarEvent>,
    /// Where the first anchor, alias or tag starts, and which it is.
    decorated: Option<(usize, &'static str)>,
}

/// Every scalar in `text` with its byte span, and the first anchor, alias or tag, as libyaml
/// (serde_yaml's parser) reads them.
fn yaml_events(text: &str) -> Option<YamlEvents> {
    use std::mem::MaybeUninit;
    use unsafe_libyaml as unsafe_yaml;
    struct Parser(Box<MaybeUninit<unsafe_yaml::yaml_parser_t>>);
    impl Drop for Parser {
        fn drop(&mut self) {
            // SAFETY: only built after `yaml_parser_initialize` succeeded.
            unsafe { unsafe_yaml::yaml_parser_delete(self.0.as_mut_ptr()) }
        }
    }
    // SAFETY: the parser is initialized before use and freed once by `Parser`; it reads
    // `text`, which outlives it; each event is read before `yaml_event_delete` frees it.
    unsafe {
        let mut raw = Box::new(MaybeUninit::<unsafe_yaml::yaml_parser_t>::uninit());
        if unsafe_yaml::yaml_parser_initialize(raw.as_mut_ptr()).fail {
            return None;
        }
        let mut parser = Parser(raw);
        let p = parser.0.as_mut_ptr();
        unsafe_yaml::yaml_parser_set_encoding(p, unsafe_yaml::YAML_UTF8_ENCODING);
        unsafe_yaml::yaml_parser_set_input_string(p, text.as_ptr(), text.len() as u64);
        let mut events = YamlEvents {
            scalars: Vec::new(),
            decorated: None,
        };
        loop {
            let mut event = MaybeUninit::<unsafe_yaml::yaml_event_t>::uninit();
            let e = event.as_mut_ptr();
            if unsafe_yaml::yaml_parser_parse(p, e).fail {
                return None;
            }
            let kind = (*e).type_;
            let start = usize::try_from((*e).start_mark.index).unwrap_or(usize::MAX);
            let (anchor, tag) = match kind {
                unsafe_yaml::YAML_SCALAR_EVENT => {
                    let s = (*e).data.scalar;
                    events.scalars.push(ScalarEvent {
                        start,
                        end: usize::try_from((*e).end_mark.index).unwrap_or(usize::MAX),
                        value: std::slice::from_raw_parts(s.value, s.length as usize).to_vec(),
                        plain: s.style == unsafe_yaml::YAML_PLAIN_SCALAR_STYLE,
                    });
                    (s.anchor, s.tag)
                }
                unsafe_yaml::YAML_SEQUENCE_START_EVENT => {
                    let s = (*e).data.sequence_start;
                    (s.anchor, s.tag)
                }
                unsafe_yaml::YAML_MAPPING_START_EVENT => {
                    let m = (*e).data.mapping_start;
                    (m.anchor, m.tag)
                }
                _ => (std::ptr::null_mut(), std::ptr::null_mut()),
            };
            let what = if kind == unsafe_yaml::YAML_ALIAS_EVENT {
                Some("aliases")
            } else if !anchor.is_null() {
                Some("anchors")
            } else if !tag.is_null() {
                Some("tags")
            } else {
                None
            };
            if let (None, Some(what)) = (events.decorated, what) {
                events.decorated = Some((start, what));
            }
            unsafe_yaml::yaml_event_delete(e);
            if kind == unsafe_yaml::YAML_STREAM_END_EVENT {
                break;
            }
        }
        drop(parser);
        Some(events)
    }
}

/// The decimal spelling of a Core integer (`[-+]?[0-9]+`, `0o[0-7]+` or `0x[0-9a-fA-F]+`).
fn core_int(value: &str) -> Option<String> {
    let (radix, negative, digits) = if let Some(hex) = value.strip_prefix("0x") {
        (16, false, hex)
    } else if let Some(octal) = value.strip_prefix("0o") {
        (8, false, octal)
    } else {
        match value.strip_prefix('-') {
            Some(rest) => (10, true, rest),
            None => (10, false, value.strip_prefix('+').unwrap_or(value)),
        }
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    let magnitude = if digits.len() > 64 {
        // Far outside every integer field's range; the exact value cannot change a verdict.
        format!("1{}", "0".repeat(80))
    } else if radix == 10 {
        digits.to_string()
    } else {
        // Base 10^9 limbs, least significant first.
        let mut limbs: Vec<u64> = vec![0];
        for c in digits.chars() {
            let mut carry = u64::from(c.to_digit(radix).unwrap_or(0));
            for limb in &mut limbs {
                let x = *limb * u64::from(radix) + carry;
                *limb = x % 1_000_000_000;
                carry = x / 1_000_000_000;
            }
            if carry > 0 {
                limbs.push(carry);
            }
        }
        let mut text = limbs.last().copied().unwrap_or(0).to_string();
        for limb in limbs.iter().rev().skip(1) {
            text.push_str(&format!("{limb:09}"));
        }
        text.trim_start_matches('0').to_string()
    };
    Some(match (negative, magnitude.is_empty()) {
        (_, true) => "0".to_string(),
        (true, false) => format!("-{magnitude}"),
        (false, false) => magnitude,
    })
}

/// Plain text serde_yaml reads as an integer but Core reads as a string: binary, or hex and
/// octal with a sign.
fn serde_only_int(value: &str) -> bool {
    let unsigned = value.strip_prefix(['-', '+']);
    let rest = unsigned.unwrap_or(value);
    let (radix, digits) = match rest.get(..2) {
        Some("0b") => (2, &rest[2..]),
        Some("0x") if unsigned.is_some() => (16, &rest[2..]),
        Some("0o") if unsigned.is_some() => (8, &rest[2..]),
        _ => return false,
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix))
}

/// `.inf` or `-.inf` for a Core float spelling too large for an f64, which serde_yaml
/// would otherwise read as a string.
fn infinite_float(value: &str) -> Option<String> {
    let unsigned = value.strip_prefix(['-', '+']).unwrap_or(value);
    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let core = (!whole.is_empty() || !fraction.is_empty())
        && digits(whole)
        && digits(fraction)
        && !exponent.is_empty()
        && digits(exponent);
    if !core || unsigned.parse::<f64>().is_ok_and(f64::is_finite) {
        return None;
    }
    Some(
        if value.starts_with('-') {
            "-.inf"
        } else {
            ".inf"
        }
        .to_string(),
    )
}

fn schema_check<T: Serialize>(record: &T, kind: &str, problems: &mut Problems) {
    match serde_json::to_value(record)
        .map_err(|e| e.to_string())
        .and_then(|value| schema::violations_of(&value, SCHEMA, kind).map_err(|e| e.to_string()))
    {
        Ok(errors) => problems.extend(errors.into_iter().map(|e| format!("{kind}: {e}"))),
        Err(e) => problems.push(format!("{kind}: schema: {e}")),
    }
}

/// Read one record file. Inside a `claims/` or `checks/` directory the file must be
/// `<id>.yaml` and hold that kind of record.
pub fn load(path: impl AsRef<Path>) -> Result<Record, Problems> {
    load_entry(path.as_ref(), false)
}

/// `load`, where `listed` says a record set found the path: its file name is spelled as
/// its directory lists it, and its `claims` or `checks` names the kind.
fn load_entry(path: &Path, listed: bool) -> Result<Record, Problems> {
    let bytes = fs::read(path).map_err(|e| vec![e.to_string()])?;
    let text = String::from_utf8(bytes).map_err(|_| vec!["not UTF-8".to_string()])?;
    let record = parse(text.strip_prefix('\u{feff}').unwrap_or(&text))?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    // Names are checked as the directory lists them, not as the caller spelled them where
    // the filesystem ignores case. A name whose stored spelling cannot be read is kept as
    // given and noted, so the record is rejected if that spelling would matter: a
    // directory's when it could be `claims` or `checks`, a file's when it is in a layout.
    let mut unknown: Vec<PathBuf> = Vec::new();
    let mut unknown_files: Vec<PathBuf> = Vec::new();
    let directory = known_dir(
        &fs::canonicalize(parent).map_err(|e| vec![e.to_string()])?,
        &mut unknown,
    );
    let given = path.file_name().unwrap_or_default();
    let name = if listed {
        given.to_owned()
    } else {
        entry_name(&directory, given).unwrap_or_else(|| {
            unknown_files.push(directory.join(given));
            given.to_owned()
        })
    };
    let entry = directory.join(&name);
    let linked = fs::symlink_metadata(&entry).is_ok_and(|m| m.file_type().is_symlink());
    let full = if linked {
        let target = fs::canonicalize(path).map_err(|e| vec![e.to_string()])?;
        match (target.parent(), target.file_name()) {
            (Some(up), Some(file)) => {
                let up = known_dir(up, &mut unknown);
                let file = entry_name(&up, file).unwrap_or_else(|| {
                    unknown_files.push(up.join(file));
                    file.to_owned()
                });
                up.join(file)
            }
            _ => target,
        }
    } else {
        entry.clone()
    };
    // The path as given keeps a linked `claims` or `checks` directory's kind, and a record
    // set's own `claims` or `checks` keeps its kind however the directory is listed.
    let given_path = match path.parent() {
        _ if listed => path.to_owned(),
        Some(p) if !p.as_os_str().is_empty() => known_dir(p, &mut unknown).join(&name),
        _ => PathBuf::from(&name),
    };
    let locations: Vec<&Path> = [
        Some(given_path.as_path()),
        linked.then_some(entry.as_path()),
        Some(full.as_path()),
    ]
    .into_iter()
    .flatten()
    .collect();
    // Once either name sits in a records directory, every name must be `<id>.yaml`.
    let in_layout = locations.iter().any(|l| reserved_kind(l).is_some());
    let unknown: Vec<String> = unknown
        .iter()
        .filter(|dir| reserved_name(dir))
        .chain(unknown_files.iter().filter(|_| in_layout))
        .map(|at| {
            format!(
                "cannot list the directory holding {} to check its stored name",
                at.display()
            )
        })
        .collect();
    if !unknown.is_empty() {
        return Err(unknown);
    }
    let mut problems = Vec::new();
    for location in locations {
        for problem in layout_problems(&record, location, in_layout) {
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(record)
}

/// The name `directory` lists for the entry spelled `given`, or `None` when the directory
/// cannot be listed or lists no single name for it.
fn entry_name(directory: &Path, given: &OsStr) -> Option<OsString> {
    let Ok(target) = fs::symlink_metadata(directory.join(given)) else {
        return Some(given.to_owned());
    };
    let names: Vec<OsString> = fs::read_dir(directory)
        .ok()?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<Result<_, _>>()
        .ok()?;
    pick_entry(names, given, |name| {
        same_entry(&directory.join(name), name, given, &target)
    })
}

/// `listed_dir`, noting in `unknown` a directory whose stored spelling cannot be read.
fn known_dir(dir: &Path, unknown: &mut Vec<PathBuf>) -> PathBuf {
    listed_dir(dir).unwrap_or_else(|| {
        unknown.push(dir.to_owned());
        dir.to_owned()
    })
}

/// `dir` with its last component spelled as its parent directory lists it, or `None` when
/// that spelling cannot be read and could be `claims` or `checks`.
fn listed_dir(dir: &Path) -> Option<PathBuf> {
    let Some(name) = dir.file_name() else {
        return Some(dir.to_owned());
    };
    let up = match dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let stored = fs::canonicalize(up)
        .ok()
        .and_then(|up| entry_name(&up, name));
    match stored {
        Some(stored) => Some(dir.with_file_name(stored)),
        None if reserved_name(dir) => None,
        None => Some(dir.to_owned()),
    }
}

/// Whether the last component of `at` could be spelled `claims` or `checks`.
fn reserved_name(at: &Path) -> bool {
    let name = at
        .file_name()
        .and_then(OsStr::to_str)
        .map(str::to_lowercase);
    matches!(name.as_deref(), Some("claims" | "checks"))
}

fn folded(name: &OsStr) -> Option<String> {
    name.to_str().map(str::to_lowercase)
}

/// `given` when listed as is; otherwise the one listed name that is the same file, or among
/// hard links to it the one spelled like `given`.
fn pick_entry(
    names: Vec<OsString>,
    given: &OsStr,
    same: impl Fn(&OsStr) -> bool,
) -> Option<OsString> {
    if names.iter().any(|n| n == given) {
        return Some(given.to_owned());
    }
    let matches: Vec<OsString> = names.into_iter().filter(|n| same(n)).collect();
    if let [name] = matches.as_slice() {
        return Some(name.clone());
    }
    let mut alike = matches
        .into_iter()
        .filter(|n| folded(n).is_some() && folded(n) == folded(given));
    match (alike.next(), alike.next()) {
        (Some(name), None) => Some(name),
        _ => None,
    }
}

/// Whether the listed `name` at `at` is the entry the caller spelled `given`: the same inode
/// on Unix; elsewhere, where no inode is available, the same name ignoring case.
#[cfg(unix)]
fn same_entry(at: &Path, _name: &OsStr, _given: &OsStr, target: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(at).is_ok_and(|m| m.dev() == target.dev() && m.ino() == target.ino())
}

#[cfg(not(unix))]
fn same_entry(_at: &Path, name: &OsStr, given: &OsStr, _target: &fs::Metadata) -> bool {
    folded(name).is_some() && folded(name) == folded(given)
}

/// A letter or digit that renders: excludes the default-ignorable fillers Unicode still
/// classes as letters (Hangul and Khmer fillers).
fn visible_alphanumeric(c: char) -> bool {
    c.is_alphanumeric()
        && !matches!(
            c,
            '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{3164}' | '\u{FFA0}'
        )
}

/// The record kind a `claims/` or `checks/` parent directory holds.
fn reserved_kind(location: &Path) -> Option<&'static str> {
    match location
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
    {
        Some("claims") => Some("claim"),
        Some("checks") => Some("check"),
        _ => None,
    }
}

/// What is wrong with `record` living at `location` (a canonical directory plus file name).
fn layout_problems(record: &Record, location: &Path, in_layout: bool) -> Problems {
    let mut problems = Vec::new();
    let expected = reserved_kind(location);
    if !in_layout && expected.is_none() {
        return problems;
    }
    if let Some(expected) = expected.filter(|&kind| kind != record.kind()) {
        problems.push(format!(
            "a {} in {}s/; it belongs in {}s/",
            record.kind(),
            expected,
            record.kind()
        ));
    }
    if location.file_name().and_then(|n| n.to_str()) != Some(&format!("{}.yaml", record.id())) {
        problems.push(format!("file must be named {}.yaml", record.id()));
    }
    problems
}

fn check_attribution(at: &str, a: &Attribution, problems: &mut Problems) {
    for (field, value) in [
        ("principal", Some(&a.principal)),
        ("author.id", Some(&a.author.id)),
        ("harness", a.harness.as_ref()),
        ("model", a.model.as_ref()),
        ("delegator", a.delegator.as_ref()),
        ("source.system", Some(&a.source.system)),
        ("source.account", Some(&a.source.account)),
    ] {
        if value.is_some_and(|v| schema::blank_text(v)) {
            problems.push(format!(
                "{at}.{field}: blank; write \"{UNKNOWN}\" when it is not known"
            ));
        }
    }
    if a.author.kind != AuthorKind::Human {
        for (field, value) in [("harness", &a.harness), ("model", &a.model)] {
            if value.is_none() {
                problems.push(format!(
                    "{at}.{field}: required for an {} author; write \"{UNKNOWN}\" when it is not known",
                    match a.author.kind {
                        AuthorKind::Agent => "agent",
                        _ => "automation",
                    }
                ));
            }
        }
    }
    if a.delegator.as_deref().is_some_and(|d| {
        schema::same_record_identity(d, &a.author.id) && !schema::same_record_identity(d, UNKNOWN)
    }) {
        problems.push(format!(
            "{at}.delegator: names the author; omit it when nobody else handed the work over"
        ));
    }
}

fn check_evidence(at: &str, evidence: &[Evidence], problems: &mut Problems) {
    for (i, e) in evidence.iter().enumerate() {
        let at = format!("{at}[{i}]");
        let allowed: &[&str] = match e.kind {
            EvidenceKind::CatalogVerification => &["entry", "platform"],
            EvidenceKind::TrackerFact => &["event"],
            _ => &[],
        };
        for (field, present) in [
            ("entry", e.entry.is_some()),
            ("platform", e.platform.is_some()),
            ("event", e.event.is_some()),
        ] {
            let wanted = allowed.contains(&field);
            if wanted && !present {
                problems.push(format!("{at}.{field}: required for this kind of evidence"));
            } else if !wanted && present {
                problems.push(format!("{at}.{field}: not used by this kind of evidence"));
            }
        }
        if let Some(problem) = (e.kind == EvidenceKind::Url)
            .then(|| url_problem(&e.reference))
            .flatten()
        {
            problems.push(format!("{at}.ref: {problem}"));
        }
    }
}

const HOST: &str = "an http(s) url needs a valid host";

/// What is wrong with a url reference: it needs an RFC 3986 scheme and something after
/// it, and `http` and `https` also need a valid host.
fn url_problem(url: &str) -> Option<&'static str> {
    if url.contains(schema::record_space) {
        return Some("a url reference cannot contain whitespace");
    }
    let Some((scheme, rest)) = url.split_once(':').filter(|(scheme, rest)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            && !rest.is_empty()
    }) else {
        return Some("a url reference needs a scheme");
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    match rest
        .strip_prefix("//")
        .and_then(|r| r.split(['/', '?', '#']).next())
        .and_then(|authority| authority.rsplit('@').next())
    {
        Some(host_port) => host_port_problem(host_port),
        None => Some(HOST),
    }
}

/// An RFC 3986 `host [":" port]`: a bracketed IPv6 or IPvFuture literal, or a nonempty
/// registered name or IPv4 address.
fn host_port_problem(authority: &str) -> Option<&'static str> {
    let (host, port) = if let Some(literal) = authority.strip_prefix('[') {
        let Some((inner, rest)) = literal.split_once(']') else {
            return Some(HOST);
        };
        let future = inner
            .strip_prefix(['v', 'V'])
            .and_then(|f| f.split_once('.'))
            .is_some_and(|(version, address)| {
                !version.is_empty()
                    && version.chars().all(|c| c.is_ascii_hexdigit())
                    && !address.is_empty()
                    && address
                        .chars()
                        .all(|c| unreserved(c) || sub_delim(c) || c == ':')
            });
        if !future && inner.parse::<std::net::Ipv6Addr>().is_err() {
            return Some(HOST);
        }
        match rest {
            "" => return None,
            _ => match rest.strip_prefix(':') {
                Some(port) => ("[]", port),
                None => return Some(HOST),
            },
        }
    } else {
        let (host, port) = authority.rsplit_once(':').unwrap_or((authority, ""));
        let mut chars = host.chars();
        let mut name = true;
        while let Some(c) = chars.next() {
            name &= if c == '%' {
                chars.next().is_some_and(|h| h.is_ascii_hexdigit())
                    && chars.next().is_some_and(|h| h.is_ascii_hexdigit())
            } else {
                unreserved(c) || sub_delim(c)
            };
        }
        if host.is_empty() || !name {
            return Some(HOST);
        }
        (host, port)
    };
    if host.is_empty() {
        Some(HOST)
    } else if !port.chars().all(|c| c.is_ascii_digit()) {
        Some("an http(s) url port must be digits")
    } else {
        None
    }
}

fn unreserved(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~')
}

fn sub_delim(c: char) -> bool {
    matches!(
        c,
        '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '='
    )
}

fn check_units(claim: &Claim, problems: &mut Problems) {
    let mut seen = BTreeSet::new();
    for (i, unit) in claim.units.iter().enumerate() {
        if !seen.insert(unit.id.as_str()) {
            problems.push(format!("$.units[{i}].id: duplicate unit {}", unit.id));
        }
    }
}

fn check_date(at: &str, problems: &mut Problems) {
    if crate::tracker::calendar_day(at).is_none() {
        problems.push(format!("$.at: {at} is not a calendar date"));
    }
}

fn check_claim(claim: &Claim, problems: &mut Problems) {
    check_date(&claim.at, problems);
    check_attribution("$.attribution", &claim.attribution, problems);
    check_units(claim, problems);
    check_evidence("$.sources", &claim.sources, problems);
    if claim.supersedes.as_deref() == Some(claim.id.as_str()) {
        problems.push("$.supersedes: a record cannot supersede itself".into());
    }
}

fn check_step(at: &str, step: &Step, problems: &mut Problems) {
    let ran = step.outcome != StepOutcome::NotRun;
    match step.method {
        Method::Command if step.argv.is_empty() => {
            problems.push(format!("{at}.argv: a command step records the argv it ran"))
        }
        Method::Journey if step.journey.is_none() => problems.push(format!(
            "{at}.journey: a journey step names its test (path#Suite.method)"
        )),
        Method::Capture if step.capture.is_none() => problems.push(format!(
            "{at}.capture: a capture step names its capture key or file"
        )),
        Method::Inspection if ran && step.evidence.is_empty() => problems.push(format!(
            "{at}.evidence: an inspection that ran cites what it inspected"
        )),
        _ => {}
    }
    if step
        .argv
        .first()
        .is_some_and(|program| schema::blank_text(program))
    {
        problems.push(format!("{at}.argv[0]: empty program"));
    }
    for (i, arg) in step.argv.iter().enumerate() {
        if arg.contains('\0') {
            problems.push(format!(
                "{at}.argv[{i}]: contains NUL, so the command could not have run"
            ));
        }
    }
    for (field, present, allowed) in [
        ("journey", step.journey.is_some(), Method::Journey),
        ("capture", step.capture.is_some(), Method::Capture),
    ] {
        if present && step.method != allowed {
            problems.push(format!("{at}.{field}: only used by a {field} step"));
        }
    }
    if let Some(journey) = &step.journey {
        let (path, _) = crate::split_anchor(journey);
        let named = |part: &str| part.chars().any(visible_alphanumeric);
        if !schema::names_evidence(journey) || !named(path) {
            problems.push(format!("{at}.journey: needs a file path"));
        }
        if !journey
            .split_once('#')
            .is_some_and(|(_, test)| named(crate::Anchor::symbol_name(test)))
        {
            problems.push(format!(
                "{at}.journey: needs a test name after # (path#Suite.test)"
            ));
        }
    }
    if step
        .capture
        .as_deref()
        .is_some_and(|c| !schema::names_evidence(c))
    {
        problems.push(format!("{at}.capture: blank"));
    }
    if step.argv.is_empty() && (step.exit_code.is_some() || step.expected_exit_code.is_some()) {
        problems.push(format!(
            "{at}.exit_code: an exit code belongs to an argv that ran"
        ));
    }
    if !ran {
        if step.exit_code.is_some() {
            problems.push(format!(
                "{at}.exit_code: a step that did not run has no exit code"
            ));
        }
        if step.reason.is_none() {
            problems.push(format!("{at}.reason: say why the step did not run"));
        }
        return;
    }
    if step.reason.is_some() {
        problems.push(format!(
            "{at}.reason: only for steps that did not run; use notes"
        ));
    }
    if !step.argv.is_empty() {
        match step.exit_code {
            None => problems.push(format!(
                "{at}.exit_code: record the observed exit code of the argv that ran"
            )),
            Some(code) => {
                let expected = step.expected_exit_code.unwrap_or(0);
                let passed = code == expected;
                if passed != (step.outcome == StepOutcome::Passed) {
                    problems.push(format!(
                        "{at}.outcome: exit code {code} with expected {expected} is {}",
                        if passed { "passed" } else { "failed" }
                    ));
                }
            }
        }
    }
}

fn check_check(check: &Check, problems: &mut Problems) {
    check_date(&check.at, problems);
    check_attribution("$.attribution", &check.attribution, problems);
    let mut environments = vec![("$.environment".to_string(), &check.environment)];
    for (u, unit) in check.units.iter().enumerate() {
        environments.extend(
            unit.environment
                .iter()
                .map(|e| (format!("$.units[{u}].environment"), e)),
        );
        for (s, step) in unit.steps.iter().enumerate() {
            environments.extend(
                step.environment
                    .iter()
                    .map(|e| (format!("$.units[{u}].steps[{s}].environment"), e)),
            );
        }
    }
    for (at, environment) in environments {
        if environment
            .tools
            .keys()
            .any(|name| schema::blank_text(name))
        {
            problems.push(format!("{at}.tools: blank tool name"));
        }
    }
    if check.supersedes.as_deref() == Some(check.id.as_str()) {
        problems.push("$.supersedes: a record cannot supersede itself".into());
    }
    if check.claim == check.id {
        problems.push("$.claim: a check cannot reference itself".into());
    }
    let mut seen = BTreeSet::new();
    for (i, unit) in check.units.iter().enumerate() {
        let at = format!("$.units[{i}]");
        if !seen.insert(unit.unit.as_str()) {
            problems.push(format!(
                "{at}.unit: duplicate result for unit {}",
                unit.unit
            ));
        }
        for (j, step) in unit.steps.iter().enumerate() {
            let at = format!("{at}.steps[{j}]");
            check_step(&at, step, problems);
            check_evidence(&format!("{at}.evidence"), &step.evidence, problems);
        }
        check_evidence(&format!("{at}.evidence"), &unit.evidence, problems);
        let derived = unit.derived_outcome();
        if unit.outcome != derived {
            problems.push(format!(
                "{at}.outcome: {} but its steps say {derived}",
                unit.outcome
            ));
        }
        if derived == Outcome::NotRun && unit.steps.is_empty() && unit.reason.is_none() {
            problems.push(format!("{at}.reason: say why the unit did not run"));
        }
        if derived != Outcome::NotRun && unit.reason.is_some() {
            problems.push(format!(
                "{at}.reason: only for units that did not run; use notes"
            ));
        }
        if derived != Outcome::NotRun
            && unit.evidence.is_empty()
            && unit.steps.iter().all(|s| s.evidence.is_empty())
        {
            problems.push(format!(
                "{at}.evidence: a unit that ran cites at least one receipt"
            ));
        }
    }
}

/// What a check establishes about its claim. Derived, never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Assessment {
    /// Every claim unit's outcome; a unit the check does not mention did not run.
    pub units: BTreeMap<String, Outcome>,
    pub outcome: Outcome,
    /// The checker is not the claim's author (ignoring case and surrounding space), and
    /// neither is unknown.
    pub independent: bool,
    /// The checker observed the results itself rather than importing another system's
    /// report (`basis: reported`).
    pub observed: bool,
    /// An independent, observed check in which every unit passed.
    pub verifies: bool,
}

/// Check a check against the claim it names, and assess it.
pub fn assess(claim: &Claim, check: &Check) -> Result<Assessment, Problems> {
    let mut problems = Vec::new();
    schema_check(claim, "claim", &mut problems);
    schema_check(check, "check", &mut problems);
    check_claim(claim, &mut problems);
    check_check(check, &mut problems);
    if check.claim != claim.id {
        problems.push(format!(
            "$.claim: names {} but was assessed against {}",
            check.claim, claim.id
        ));
    }
    if check.repository != claim.repository {
        problems.push(format!(
            "$.repository: {} differs from the claim's {}",
            check.repository, claim.repository
        ));
    }
    if check.commit != claim.commit {
        problems.push(format!(
            "$.commit: {} differs from the claim's {}",
            check.commit, claim.commit
        ));
    }
    let units: BTreeMap<&str, &Unit> = claim.units.iter().map(|u| (u.id.as_str(), u)).collect();
    for (i, result) in check.units.iter().enumerate() {
        let Some(unit) = units.get(result.unit.as_str()) else {
            problems.push(format!(
                "$.units[{i}].unit: the claim has no unit {}",
                result.unit
            ));
            continue;
        };
        if result.outcome != Outcome::Passed {
            continue;
        }
        for requirement in &unit.requires {
            let method = match requirement {
                Requirement::Capture => Method::Capture,
                Requirement::Journey => Method::Journey,
            };
            if !result
                .steps
                .iter()
                .any(|s| s.method == method && s.outcome == StepOutcome::Passed)
            {
                problems.push(format!(
                    "$.units[{i}]: unit {} requires a passed {} step",
                    unit.id,
                    match requirement {
                        Requirement::Capture => "capture",
                        Requirement::Journey => "journey",
                    }
                ));
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let results: BTreeMap<&str, Outcome> = check
        .units
        .iter()
        .map(|r| (r.unit.as_str(), r.outcome))
        .collect();
    let units: BTreeMap<String, Outcome> = claim
        .units
        .iter()
        .map(|u| {
            let outcome = results.get(u.id.as_str()).copied();
            (u.id.clone(), outcome.unwrap_or(Outcome::NotRun))
        })
        .collect();
    let outcome = Outcome::combine(units.values().copied());
    let (checker, author) = (&check.attribution.author.id, &claim.attribution.author.id);
    let independent = !schema::blank_text(checker)
        && !schema::blank_text(author)
        && !schema::same_record_identity(checker, author)
        && !schema::same_record_identity(checker, UNKNOWN)
        && !schema::same_record_identity(author, UNKNOWN);
    let observed = check.basis.is_observed();
    Ok(Assessment {
        verifies: independent && observed && outcome == Outcome::Passed,
        units,
        outcome,
        independent,
        observed,
    })
}

/// A project's records: `<root>/claims/*.yaml` and `<root>/checks/*.yaml`.
#[derive(Debug, Default)]
pub struct RecordSet {
    pub claims: BTreeMap<String, Claim>,
    pub checks: BTreeMap<String, Check>,
}

impl RecordSet {
    /// Load every record and check references between them. Either directory may be absent.
    pub fn load(root: impl AsRef<Path>) -> Result<Self, Problems> {
        let root = root.as_ref();
        if !root.is_dir() {
            return Err(vec![format!("{}: not a records directory", root.display())]);
        }
        let mut set = RecordSet::default();
        let mut problems = Vec::new();
        for directory in ["claims", "checks"] {
            let path = root.join(directory);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    problems.push(format!("{}: {e}", path.display()));
                    continue;
                }
                Ok(_) if !path.is_dir() => {
                    problems.push(format!("{}: not a directory", path.display()));
                    continue;
                }
                Ok(_) => {}
            }
            let mut files = Vec::new();
            match fs::read_dir(&path) {
                Ok(entries) => {
                    for entry in entries {
                        match entry {
                            Ok(entry) => files.push(entry.path()),
                            Err(e) => problems.push(format!("{}: {e}", path.display())),
                        }
                    }
                }
                Err(e) => problems.push(format!("{}: {e}", path.display())),
            }
            files.sort();
            for file in files {
                if file
                    .file_name()
                    .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
                {
                    continue;
                }
                if file.extension().and_then(|e| e.to_str()) != Some("yaml") {
                    problems.push(format!("{}: not a <id>.yaml record", file.display()));
                    continue;
                }
                match load_entry(&file, true) {
                    Ok(record) => {
                        let id = record.id().to_owned();
                        if !directory.starts_with(record.kind()) {
                            problems.push(format!(
                                "{}: a {} listed in {directory}/",
                                file.display(),
                                record.kind()
                            ));
                        }
                        if file.file_name().and_then(|n| n.to_str()) != Some(&format!("{id}.yaml"))
                        {
                            problems
                                .push(format!("{}: file must be named {id}.yaml", file.display()));
                        }
                        if set.claims.contains_key(&id) || set.checks.contains_key(&id) {
                            problems.push(format!("{}: duplicate record ID {id}", file.display()));
                        }
                        match record {
                            Record::Claim(c) => {
                                set.claims.insert(id, c);
                            }
                            Record::Check(c) => {
                                set.checks.insert(id, c);
                            }
                        }
                    }
                    Err(errors) => problems.extend(
                        errors
                            .into_iter()
                            .map(|e| format!("{}: {e}", file.display())),
                    ),
                }
            }
        }
        for (id, claim) in &set.claims {
            if let Some(earlier) = &claim.supersedes {
                if !set.claims.contains_key(earlier) {
                    problems.push(format!("claim {id}: supersedes unknown claim {earlier}"));
                }
            }
        }
        for (kind, chains) in [
            (
                "claim",
                set.claims
                    .iter()
                    .map(|(id, c)| (id.as_str(), c.supersedes.as_deref()))
                    .collect::<BTreeMap<_, _>>(),
            ),
            (
                "check",
                set.checks
                    .iter()
                    .map(|(id, c)| (id.as_str(), c.supersedes.as_deref()))
                    .collect(),
            ),
        ] {
            for &id in chains.keys() {
                let mut seen = BTreeSet::from([id]);
                let mut next = chains.get(id).copied().flatten();
                while let Some(earlier) = next {
                    if !seen.insert(earlier) {
                        problems.push(format!("{kind} {id}: supersedes chain loops at {earlier}"));
                        break;
                    }
                    next = chains.get(earlier).copied().flatten();
                }
            }
        }
        for (id, check) in &set.checks {
            if let Some(earlier) = &check.supersedes {
                if !set.checks.contains_key(earlier) {
                    problems.push(format!("check {id}: supersedes unknown check {earlier}"));
                }
            }
            match set.claims.get(&check.claim) {
                None => problems.push(format!("check {id}: unknown claim {}", check.claim)),
                Some(claim) => {
                    if let Err(errors) = assess(claim, check) {
                        problems.extend(errors.into_iter().map(|e| format!("check {id}: {e}")));
                    }
                }
            }
        }
        if problems.is_empty() {
            Ok(set)
        } else {
            Err(problems)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAIM: &str = include_str!("../examples/records/claim.yaml");
    const CHECK: &str = include_str!("../examples/records/check.yaml");
    const SHA: &str = "34ef75b242c7a9c3d156b9cabed43b83eadc783e";

    fn claim(text: &str) -> Claim {
        match parse(text) {
            Ok(Record::Claim(claim)) => claim,
            other => panic!("expected a claim: {other:?}"),
        }
    }
    fn check(text: &str) -> Check {
        match parse(text) {
            Ok(Record::Check(check)) => check,
            other => panic!("expected a check: {other:?}"),
        }
    }
    fn problems(text: &str) -> String {
        match parse(text) {
            Ok(record) => panic!("accepted {}", record.id()),
            Err(problems) => problems.join("\n"),
        }
    }
    /// Replace the first occurrence of `from`, which must exist.
    fn edit(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from), "no {from:?}");
        text.replacen(from, to, 1)
    }
    const TESTS_PASSED: &str =
        "        argv: [cargo, test, --locked]\n        exit_code: 0\n        outcome: passed\n";

    #[test]
    fn fixtures_are_a_partial_independent_check() {
        let assessment = assess(&claim(CLAIM), &check(CHECK)).expect("assess");
        assert_eq!(assessment.outcome, Outcome::Partial);
        assert_eq!(assessment.units["linux-packaging"], Outcome::NotRun);
        assert_eq!(assessment.units["unit-tests"], Outcome::Passed);
        assert!(assessment.independent);
        assert!(!assessment.verifies);
    }

    #[test]
    fn every_unit_passing_independently_verifies() {
        let all = edit(
            CHECK,
            "  - unit: linux-packaging\n    outcome: not-run\n    reason: The checker had no Linux machine.\n",
            "  - unit: linux-packaging\n    outcome: passed\n    steps:\n      - method: command\n        argv: [scripts/package.sh]\n        exit_code: 0\n        outcome: passed\n    evidence:\n      - kind: tracker-fact\n        ref: tracker\n        event: ev-0001\n",
        );
        let assessment = assess(&claim(CLAIM), &check(&all)).expect("assess");
        assert_eq!(assessment.outcome, Outcome::Passed);
        assert!(assessment.verifies);
        let own = edit(&all, "    id: checker-agent", "    id: Implementer-Agent ");
        let assessment = assess(&claim(CLAIM), &check(&own)).expect("assess");
        assert!(!assessment.independent && !assessment.verifies);
        let unknown = edit(&all, "    id: checker-agent", "    id: unknown");
        assert!(
            !assess(&claim(CLAIM), &check(&unknown))
                .expect("assess")
                .independent
        );
        for padded in ["\u{FEFF}implementer-agent", "unknown\u{FEFF}"] {
            let mut padded_check = check(&all);
            padded_check.attribution.author.id = padded.into();
            let assessment = assess(&claim(CLAIM), &padded_check).expect("assess");
            assert!(!assessment.independent, "{padded:?}");
        }
    }

    #[test]
    fn names_are_checked_as_the_directory_lists_them() {
        let names = || vec![OsString::from("a.yaml"), OsString::from("sample.yaml")];
        let ignore_case = |n: &OsStr| n.eq_ignore_ascii_case("SAMPLE.yaml");
        let pick = |given: &str, same: &dyn Fn(&OsStr) -> bool| {
            pick_entry(names(), OsStr::new(given), same).map(|n| n.to_string_lossy().into_owned())
        };
        assert_eq!(
            pick("SAMPLE.yaml", &ignore_case).as_deref(),
            Some("sample.yaml")
        );
        assert_eq!(pick("a.yaml", &|_| true).as_deref(), Some("a.yaml"));
        assert_eq!(pick("b.yaml", &|_| true), None);
        let root = std::env::temp_dir().join(format!("concordance-entry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claims")).expect("mkdir");
        fs::write(root.join("claims/widget.release-checks-pass.yaml"), CLAIM).expect("write");
        assert!(load(root.join("claims/./widget.release-checks-pass.yaml")).is_ok());
        assert_eq!(
            entry_name(
                &root.join("claims"),
                OsStr::new("widget.release-checks-pass.yaml")
            ),
            Some("widget.release-checks-pass.yaml".into())
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_reported_check_never_verifies() {
        let reported = edit(
            CHECK,
            "  - unit: linux-packaging\n    outcome: not-run\n    reason: The checker had no Linux machine.\n",
            "  - unit: linux-packaging\n    outcome: passed\n    steps:\n      - method: inspection\n        outcome: passed\n        evidence:\n          - kind: url\n            ref: https://ci.example.org/example/widget/runs/1\n            note: The run reported success.\n",
        );
        let observed = assess(&claim(CLAIM), &check(&reported)).expect("assess");
        assert!(observed.observed && observed.verifies);
        let reported = edit(
            &reported,
            "claim: widget.release-checks-pass\n",
            "claim: widget.release-checks-pass\nbasis: reported\n",
        );
        let assessment = assess(&claim(CLAIM), &check(&reported)).expect("assess");
        assert_eq!(assessment.outcome, Outcome::Passed);
        assert!(assessment.independent && !assessment.observed && !assessment.verifies);
        assert!(problems(&edit(&reported, "basis: reported", "basis: claimed")).contains("basis"));
    }

    #[test]
    fn failed_step_fails_the_unit_and_check() {
        let failed = edit(
            CHECK,
            TESTS_PASSED,
            "        argv: [cargo, test, --locked]\n        exit_code: 101\n        outcome: failed\n",
        );
        assert!(problems(&failed).contains("outcome: passed but its steps say failed"));
        let failed = edit(&failed, "    outcome: passed\n", "    outcome: failed\n");
        let assessment = assess(&claim(CLAIM), &check(&failed)).expect("assess");
        assert_eq!(assessment.outcome, Outcome::Failed);
        assert_eq!(assessment.units["unit-tests"], Outcome::Failed);
    }

    #[test]
    fn exit_code_must_match_the_outcome() {
        let wrong = edit(
            CHECK,
            TESTS_PASSED,
            "        argv: [cargo, test, --locked]\n        exit_code: 1\n        outcome: passed\n",
        );
        assert!(problems(&wrong).contains("exit code 1 with expected 0 is failed"));
        let expected = edit(
            CHECK,
            TESTS_PASSED,
            "        argv: [cargo, test, --locked]\n        exit_code: 1\n        expected_exit_code: 1\n        outcome: passed\n",
        );
        check(&expected);
        let missing = edit(
            CHECK,
            TESTS_PASSED,
            "        argv: [cargo, test, --locked]\n        outcome: passed\n",
        );
        assert!(problems(&missing).contains("record the observed exit code"));
    }

    #[test]
    fn partial_and_not_run_units() {
        let partial = edit(
            CHECK,
            TESTS_PASSED,
            "        argv: [cargo, test, --locked]\n        exit_code: 0\n        outcome: passed\n      - method: journey\n        journey: tests/settings.rs#Settings.open\n        outcome: not-run\n",
        );
        let text = problems(&partial);
        assert!(text.contains("say why the step did not run"), "{text}");
        assert!(
            text.contains("outcome: passed but its steps say partial"),
            "{text}"
        );
        let partial = edit(
            &partial,
            "        outcome: not-run\n",
            "        outcome: not-run\n        reason: No simulator.\n",
        );
        let partial = edit(&partial, "    outcome: passed\n", "    outcome: partial\n");
        let assessment = assess(&claim(CLAIM), &check(&partial)).expect("assess");
        assert_eq!(assessment.units["unit-tests"], Outcome::Partial);

        let ran = edit(
            CHECK,
            TESTS_PASSED,
            "        argv: [cargo, test, --locked]\n        exit_code: 0\n        outcome: not-run\n        reason: Skipped.\n",
        );
        assert!(problems(&ran).contains("a step that did not run has no exit code"));
        let silent = edit(CHECK, "    reason: The checker had no Linux machine.\n", "");
        assert!(problems(&silent).contains("say why the unit did not run"));
        let omitted = edit(
            CHECK,
            "  - unit: linux-packaging\n    outcome: not-run\n    reason: The checker had no Linux machine.\n",
            "",
        );
        let assessment = assess(&claim(CLAIM), &check(&omitted)).expect("assess");
        assert_eq!(assessment.units["linux-packaging"], Outcome::NotRun);
        assert_eq!(assessment.outcome, Outcome::Partial);
    }

    #[test]
    fn commits_are_exact() {
        for commit in [&SHA[..7], &SHA[..39], &SHA.to_uppercase()] {
            let text = problems(&edit(CHECK, SHA, commit));
            assert!(text.contains("never an abbreviation"), "{text}");
            assert!(problems(&edit(CLAIM, SHA, commit)).contains("never an abbreviation"));
        }
        let sha256 = "ab".repeat(32);
        claim(&edit(CLAIM, SHA, &sha256));
        let zeros = format!("\"{}\"", "0".repeat(40));
        let other = assess(&claim(CLAIM), &check(&edit(CHECK, SHA, &zeros)));
        assert!(other.expect_err("other commit")[0].contains("differs from the claim"));
    }

    #[test]
    fn attribution_separates_harness_and_model() {
        let text = problems(&edit(CLAIM, "  harness: example-harness\n", ""));
        assert!(
            text.contains("harness: required for an agent author"),
            "{text}"
        );
        let human = edit(
            &edit(
                &edit(CLAIM, "    kind: agent", "    kind: human"),
                "  harness: example-harness\n",
                "",
            ),
            "  model: example-model-1\n",
            "",
        );
        claim(&human);
        let explicit = edit(CLAIM, "  harness: example-harness", "  harness: unknown");
        claim(&explicit);
        assert!(problems(&edit(
            CLAIM,
            "  delegator: example-coordinator",
            "  delegator: implementer-agent"
        ))
        .contains("delegator: names the author"));
        let unknown = edit(
            &edit(CHECK, "    id: checker-agent", "    id: unknown"),
            "  delegator: example-coordinator",
            "  delegator: Unknown",
        );
        let assessment = assess(&claim(CLAIM), &check(&unknown)).expect("assess");
        assert!(!assessment.independent && !assessment.verifies);
        assert!(problems(&edit(CLAIM, "    account: implementer-bot\n", ""))
            .contains("missing required field account"));
    }

    #[test]
    fn blank_identities_are_rejected() {
        let text = problems(&edit(CHECK, "    id: checker-agent\n", "    id: \"  \"\n"));
        assert!(
            text.contains("author.id: invalid text: all whitespace"),
            "{text}"
        );
        assert!(problems(&edit(
            CLAIM,
            "  model: example-model-1\n",
            "  model: \" \"\n"
        ))
        .contains("model: invalid text: all whitespace"));
        let mut blank = check(CHECK);
        blank.attribution.author.id = " ".into();
        assert!(assess(&claim(CLAIM), &blank)
            .expect_err("blank author")
            .join("\n")
            .contains("author.id: blank"));
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let twice = edit(
            CLAIM,
            "commit: ",
            &format!("commit: \"{}\"\ncommit: ", "0".repeat(40)),
        );
        assert!(problems(&twice).contains("duplicate entry"));
    }

    #[test]
    fn layout_does_not_depend_on_path_spelling() {
        let root =
            std::env::temp_dir().join(format!("concordance-spelling-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claims/sub")).expect("mkdir");
        fs::write(root.join("claims/misnamed.yaml"), CHECK).expect("write");
        let relative = root.join("claims/sub/../misnamed.yaml");
        let text = load(&relative).expect_err("misplaced check").join("\n");
        assert!(text.contains("belongs in checks/"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn invisible_captures_and_reasons_on_run_units_are_rejected() {
        let capture: Step = serde_yaml::from_str(
            "method: capture\ncapture: \"\u{200B}\"\noutcome: passed\nevidence: [{kind: file, ref: a.png}]\n",
        )
        .expect("step");
        let mut found = Vec::new();
        check_step("$", &capture, &mut found);
        assert!(found.join("\n").contains("capture: blank"));
        assert!(CHECK.contains("  - unit: lint\n"));
        let text = problems(&edit(
            CHECK,
            "  - unit: lint\n",
            "  - unit: lint\n    reason: No runner was available.\n",
        ));
        assert!(text.contains("only for units that did not run"), "{text}");
    }

    #[test]
    fn nul_arguments_and_bom_text_are_rejected() {
        let step: Step = serde_yaml::from_str(
            "method: command\nargv: [test, \"a\\0b\", \"\"]\nexit_code: 0\noutcome: passed\nevidence: [{kind: file, ref: log.txt}]\n",
        )
        .expect("step");
        let mut found = Vec::new();
        check_step("$", &step, &mut found);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("argv[1]: contains NUL"), "{found:?}");
        for blank in ["\u{FEFF}", "\u{0085}", " \u{FEFF}\t"] {
            assert!(schema::blank_text(blank), "{blank:?}");
        }
        assert!(!schema::blank_text("\u{200B}x"));
        let text = problems(&edit(
            CLAIM,
            "statement: >-\n  Every release check of the widget project passes at\n  34ef75b242c7a9c3d156b9cabed43b83eadc783e.\n",
            "statement: \"\\uFEFF\"\n",
        ));
        assert!(text.contains("statement"), "{text}");
    }

    #[test]
    fn journey_anchors_name_a_test() {
        let step = |journey: &str| -> Problems {
            let step: Step = serde_yaml::from_str(&format!(
                "method: journey\njourney: {journey}\noutcome: passed\nevidence: [{{kind: file, ref: log.txt}}]\n"
            ))
            .expect("step");
            let mut problems = Vec::new();
            check_step("$", &step, &mut problems);
            problems
        };
        assert!(step("tests/a.rs#Suite.method").is_empty());
        assert!(step("tests/reader.rs#開く").is_empty());
        assert!(step("tests/a.rs#").join("\n").contains("needs a test name"));
        assert!(step("\"tests/a.rs#   \"")
            .join("\n")
            .contains("needs a test name"));
        for journey in [
            "tests/a.rs",
            "\"tests/a.rs#\u{200B}\"",
            "\"tests/a.rs#\u{3164}\"",
            "suite.rs#Suite.",
        ] {
            assert!(
                step(journey).join("\n").contains("needs a test name"),
                "{journey}"
            );
        }
        assert!(step("\"\u{3164}#Suite.method\"")
            .join("\n")
            .contains("needs a file path"));
        assert!(step("\"\u{200B}#Suite.method\"")
            .join("\n")
            .contains("needs a file path"));
        assert!(step("\"   #Suite.method\"")
            .join("\n")
            .contains("needs a file path"));
        let capture: Step = serde_yaml::from_str(
            "method: capture\ncapture: \"   \"\noutcome: passed\nevidence: [{kind: file, ref: a.png}]\n",
        )
        .expect("step");
        let mut problems = Vec::new();
        check_step("$", &capture, &mut problems);
        assert!(problems.join("\n").contains("capture: blank"));
    }

    #[test]
    fn url_references_have_a_scheme() {
        for valid in [
            "https://example.org/a",
            "http://user@example.org:8080?q",
            "https://[2001:db8::1]:443/a",
            "https://[v1.fe80::a]/a",
            "https://192.0.2.1/a",
            "https://ex%41mple.org/a",
            "mailto:team@example.org",
            "urn:example:a",
            "https://example.org/a%EF%BB%BFb",
        ] {
            assert!(url_problem(valid).is_none(), "{valid}");
        }
        for spaced in [
            "https://example.org/a\u{FEFF}b",
            "https://example.org/a\u{0085}b",
        ] {
            assert_eq!(
                url_problem(spaced),
                Some("a url reference cannot contain whitespace"),
                "{spaced:?}"
            );
        }
        assert_eq!(url_problem("https://[]/log"), Some(HOST));
        assert_eq!(
            url_problem("https://example.org:80a/a"),
            Some("an http(s) url port must be digits")
        );
        assert_eq!(
            url_problem("example.org/a"),
            Some("a url reference needs a scheme")
        );
        assert_eq!(
            url_problem("https:// /log"),
            Some("a url reference cannot contain whitespace")
        );
        for invalid in [
            "://example.org",
            "example.org/a",
            "1http://x",
            "https:",
            "https:/example.org",
            "https:///a",
            "https://?download=1",
            "https://#a",
            "https://user@/a",
            "https://:443/a",
            "https:// /log",
            "https://[]/log",
            "https://[/log",
            "https://[2001:db8::1/a",
            "https://[2001:db8::1]x/a",
            "https://[not-an-address]/a",
            "https://ex%4/a",
            "https://exa<mple.org/a",
            "https://example.org:80a/a",
        ] {
            assert!(url_problem(invalid).is_some(), "{invalid}");
        }
    }

    #[test]
    fn mapping_keys_are_strings() {
        let tools = edit(CHECK, "  tools:\n", "  tools:\n    16: a\n    \"10\": b\n");
        assert!(problems(&tools).contains("is not a string"));
    }

    #[test]
    fn assess_rechecks_edited_records() {
        let mut edited = check(CHECK);
        let unit = edited
            .units
            .iter_mut()
            .find(|u| u.unit == "unit-tests")
            .expect("unit");
        unit.steps[0].exit_code = Some(1);
        unit.steps[0].outcome = StepOutcome::Failed;
        let text = assess(&claim(CLAIM), &edited)
            .expect_err("stale unit outcome")
            .join("\n");
        assert!(text.contains("outcome"), "{text}");
        let mut edited = check(CHECK);
        edited.version = 2;
        edited.commit = "34ef75b".into();
        let text = assess(&claim(CLAIM), &edited)
            .expect_err("schema")
            .join("\n");
        assert!(
            text.contains("version") && text.contains("commit"),
            "{text}"
        );
        assert!(assess(&claim(CLAIM), &check(CHECK)).is_ok());
    }

    #[test]
    fn record_set_rejects_cycles_and_misplaced_directories() {
        let root = std::env::temp_dir().join(format!("concordance-cycle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claims")).expect("mkdir");
        for (id, earlier) in [("a", "b"), ("b", "a")] {
            let text = edit(
                CLAIM,
                "id: widget.release-checks-pass\n",
                &format!("id: {id}\nsupersedes: {earlier}\n"),
            );
            fs::write(root.join(format!("claims/{id}.yaml")), text).expect("write");
        }
        let text = RecordSet::load(&root).expect_err("cycle").join("\n");
        assert!(text.contains("supersedes chain loops"), "{text}");
        fs::remove_dir_all(root.join("claims")).expect("rm");
        fs::write(root.join("claims"), CLAIM).expect("write");
        let text = RecordSet::load(&root).expect_err("file").join("\n");
        assert!(text.contains("not a directory"), "{text}");
        for bad in [root.join("claims"), root.join("absent")] {
            let text = RecordSet::load(&bad).expect_err("root").join("\n");
            assert!(text.contains("not a records directory"), "{text}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn record_set_reports_stray_entries() {
        let root = std::env::temp_dir().join(format!("concordance-stray-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claims")).expect("mkdir");
        fs::write(root.join("claims/.gitkeep"), "").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            // Filesystems that only store UTF-8 names (APFS) refuse this name.
            let hidden = std::ffi::OsStr::from_bytes(b".hidden-\xff");
            if let Err(e) = fs::write(root.join("claims").join(hidden), "") {
                let illegal = match std::env::consts::OS {
                    "linux" | "android" => Some(84),
                    "macos" | "ios" => Some(92),
                    "freebsd" | "dragonfly" => Some(86),
                    _ => None,
                };
                assert_eq!(e.raw_os_error(), illegal, "create hidden file: {e}");
            }
        }
        assert!(RecordSet::load(&root).is_ok());
        fs::write(root.join("claims/widget.release-checks-pass.yml"), CLAIM).expect("write");
        let text = RecordSet::load(&root).expect_err("yml").join("\n");
        assert!(text.contains("not a <id>.yaml record"), "{text}");
        let _ = fs::remove_dir_all(&root);
        #[cfg(unix)]
        for directory in ["claims", "checks"] {
            fs::create_dir_all(&root).expect("mkdir");
            std::os::unix::fs::symlink(root.join("missing"), root.join(directory)).expect("link");
            let text = RecordSet::load(&root).expect_err("dangling").join("\n");
            assert!(text.contains("not a directory"), "{text}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn record_dates_are_calendar_dates() {
        assert!(parse(&edit(CLAIM, "at: 2026-12-01", "at: 2024-02-29")).is_ok());
        for (text, record) in [(CLAIM, "claim"), (CHECK, "check")] {
            let found = problems(&edit(text, "at: 2026-12-01", "at: 2025-02-29"));
            assert!(found.contains("not a calendar date"), "{record}: {found}");
        }
    }

    #[test]
    fn blank_program_and_tool_names_are_rejected() {
        assert!(problems(&edit(
            CHECK,
            "argv: [cargo, test, --locked]",
            "argv: [\"   \", test]"
        ))
        .contains("argv[0]: empty program"));
        assert!(check(&edit(
            CHECK,
            "argv: [cargo, test, --locked]",
            "argv: [cargo, \" \"]"
        ))
        .units
        .iter()
        .any(|u| u.steps.iter().any(|s| s.argv == ["cargo", " "])));
        assert!(
            problems(&edit(CHECK, "    cargo: 1.99.1", "    \"  \": 1.99.1"))
                .contains("tools: blank tool name")
        );
    }

    #[cfg(unix)]
    #[test]
    fn record_set_checks_the_listed_entry() {
        let root = std::env::temp_dir().join(format!("concordance-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["claims", "checks", "store"] {
            fs::create_dir_all(root.join(directory)).expect("mkdir");
        }
        let id = "widget.release-checks-pass";
        fs::write(root.join(format!("store/{id}.yaml")), CLAIM).expect("write");
        std::os::unix::fs::symlink(
            root.join(format!("store/{id}.yaml")),
            root.join(format!("checks/{id}.yaml")),
        )
        .expect("link");
        let text = RecordSet::load(&root).expect_err("kind").join("\n");
        assert!(text.contains("a claim in checks/"), "{text}");
        fs::remove_file(root.join(format!("checks/{id}.yaml"))).expect("rm");
        std::os::unix::fs::symlink(
            root.join(format!("store/{id}.yaml")),
            root.join("claims/other.yaml"),
        )
        .expect("link");
        let text = RecordSet::load(&root).expect_err("name").join("\n");
        assert!(
            text.contains(&format!("file must be named {id}.yaml")),
            "{text}"
        );
        fs::remove_file(root.join("claims/other.yaml")).expect("rm");
        fs::create_dir_all(root.join("elsewhere/claims")).expect("mkdir");
        fs::write(root.join("elsewhere/claims/target.yaml"), CLAIM).expect("write");
        let text = load(root.join("elsewhere/claims/target.yaml"))
            .expect_err("canonical name")
            .join("\n");
        assert!(text.contains("file must be named"), "{text}");
        std::os::unix::fs::symlink(
            root.join("elsewhere/claims/target.yaml"),
            root.join(format!("store/{id}-link.yaml")),
        )
        .expect("link");
        let text = load(root.join(format!("store/{id}-link.yaml")))
            .expect_err("resolved name")
            .join("\n");
        assert!(text.contains("file must be named"), "{text}");
        fs::write(root.join(format!("claims/{id}.yaml")), CLAIM).expect("write");
        std::os::unix::fs::symlink(
            root.join(format!("claims/{id}.yaml")),
            root.join("claims/misnamed.yaml"),
        )
        .expect("link");
        let text = load(root.join("claims/misnamed.yaml"))
            .expect_err("link name")
            .join("\n");
        assert!(text.contains("file must be named"), "{text}");
        assert!(load(root.join(format!("claims/{id}.yaml"))).is_ok());
        fs::remove_file(root.join("claims/misnamed.yaml")).expect("rm");
        fs::remove_file(root.join(format!("claims/{id}.yaml"))).expect("rm");
        fs::write(root.join("store/other.txt"), CLAIM).expect("write");
        std::os::unix::fs::symlink(
            root.join("store/other.txt"),
            root.join(format!("claims/{id}.yaml")),
        )
        .expect("link");
        let text = RecordSet::load(&root)
            .expect_err("misnamed target")
            .join("\n");
        assert!(
            text.contains(&format!("file must be named {id}.yaml")),
            "{text}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_integral_version_may_be_written_as_a_decimal() {
        assert!(parse(&edit(CLAIM, "version: 1\n", "version: 1.0\n")).is_ok());
        assert!(parse(&edit(CLAIM, "version: 1\n", "version: 0.1e1\n")).is_ok());
        for version in [
            "1.5",
            "2.0",
            "1.00000000000000001",
            "1e-1",
            "1e99999999999999999",
        ] {
            let text = edit(CLAIM, "version: 1\n", &format!("version: {version}\n"));
            assert!(problems(&text).contains("$.version"), "{version}");
        }
    }

    #[test]
    fn records_use_plain_yaml() {
        let exit = |written: &str| {
            edit(
                CHECK,
                "argv: [cargo, test, --locked]\n        exit_code: 0\n",
                &format!("argv: [cargo, test, --locked]\n        exit_code: {written}\n"),
            )
        };
        for zero in ["0", "-0", "0.0"] {
            assert!(parse(&exit(zero)).is_ok(), "{zero}");
        }
        let statement = "statement: \"`cargo test --locked` exits 0.\"";
        let huge_hex = format!("0x{}", "F".repeat(70));
        for spelling in [
            "00", "01", "+0", "+1", "-00", "0x0", "0x1F", "0o17", "0b1", "-0x1", "+0o7", &huge_hex,
        ] {
            for text in [
                exit(spelling),
                edit(CLAIM, "version: 1", &format!("version: {spelling}")),
                edit(CLAIM, statement, &format!("statement: {spelling}")),
            ] {
                assert!(problems(&text).contains("plain decimal"), "{spelling}");
            }
        }
        let tools = "  tools:\n    cargo: 1.99.1\n";
        assert!(CHECK.contains(tools));
        for (decorated, what) in [
            ("  tools: !cargo 1.99.1\n", "tags"),
            ("  tools: ! x\n", "tags"),
            ("  tools: !!str x\n", "tags"),
            ("  tools: !!map\n    cargo: 1.99.1\n", "tags"),
            ("  tools: &t\n    cargo: 1.99.1\n", "anchors"),
        ] {
            let found = problems(&edit(CHECK, tools, decorated));
            assert!(
                found.contains(&format!("records do not use {what}")),
                "{decorated}"
            );
        }
        for (spelling, what) in [
            ("!!int 1", "tags"),
            ("!!int\n  1", "tags"),
            ("&v 1", "anchors"),
            ("!!str 1", "tags"),
        ] {
            let found = problems(&edit(CLAIM, "version: 1", &format!("version: {spelling}")));
            assert!(
                found.contains(&format!("records do not use {what}")),
                "{spelling}"
            );
        }
        let aliased = edit(CLAIM, "principal: ", "principal: &p ");
        let aliased = format!("{aliased}x-alias: *p\n");
        assert!(problems(&aliased).contains("records do not use anchors"));
        let alias_only = edit(CLAIM, statement, "statement: *p");
        assert!(problems(&alias_only).contains("records do not use aliases"));
        let nines = "9".repeat(310);
        for number in ["1", "1e999", ".inf", &nines] {
            assert!(
                problems(&edit(CLAIM, statement, &format!("statement: {number}")))
                    .contains("statement"),
                "{number}"
            );
        }
        let quoted_nines = format!("\"{nines}\"");
        for text in ["\"01\"", "'0b1'", "0x", "1_000", "0b2", &quoted_nines] {
            assert!(
                parse(&edit(CLAIM, statement, &format!("statement: {text}"))).is_ok(),
                "{text}"
            );
        }
        for arg in ["0b hello", "+0x 1", "-0o7 x", "0b", "0b2", "0x1F trailing"] {
            let ran = check(&edit(
                CHECK,
                "argv: [cargo, test, --locked]",
                &format!("argv: [cargo, {arg}, --locked]"),
            ));
            assert_eq!(ran.units[0].steps[0].argv[1], arg);
        }
        assert_eq!(core_int("0x1F").as_deref(), Some("31"));
        assert_eq!(core_int("-000").as_deref(), Some("0"));
        assert_eq!(core_int("0x"), None);
        assert_eq!(infinite_float("-1e999").as_deref(), Some("-.inf"));
        assert_eq!(infinite_float("1e308"), None);
        assert!(parse("record: claim\nversion: [01\n").is_err());
    }

    #[test]
    fn decimal_exit_codes_keep_their_exact_value() {
        let at = "argv: [cargo, test, --locked]\n        exit_code: 0\n";
        let ran = |exit: &str, expected: &str| {
            edit(
                CHECK,
                at,
                &format!(
                    "argv: [cargo, test, --locked]\n        exit_code: {exit}\n        expected_exit_code: {expected}\n"
                ),
            )
        };
        assert!(parse(&ran("3.0", "3")).is_ok());
        assert!(parse(&ran("9007199254740992.0", "9007199254740992")).is_ok());
        assert!(parse(&ran("9007199254740993.0", "9007199254740992")).is_err());
        assert!(parse(&ran("1.00000000000000001", "1")).is_err());
        assert_eq!(
            exact_integer("-9223372036854775808.0"),
            Some(Value::from(i64::MIN))
        );
        assert_eq!(exact_integer("1.2e1"), Some(Value::from(12u64)));
        assert_eq!(exact_integer("0.0e5"), Some(Value::from(0u64)));
        assert_eq!(exact_integer("18446744073709551616.0"), None);
        assert_eq!(exact_integer(".inf"), None);
        assert_eq!(exact_integer("0.1e-9223372036854775808"), None);
        for zero in [
            "0.0e+9223372036854775807",
            "0.0e+9223372036854775808",
            "-0.0e-9223372036854775809",
            "0e99999999999999999999999",
        ] {
            assert_eq!(exact_integer(zero), Some(Value::from(0u64)), "{zero}");
        }
        for bad in ["0.0e", "0.0e+", "0.0e1.5", "0.0e+-1"] {
            assert_eq!(exact_integer(bad), None, "{bad}");
        }
        assert_eq!(exact_integer("1e9223372036854775807"), None);
    }

    #[test]
    fn exit_codes_are_bounded_as_the_reader_stores_them() {
        let at = "argv: [cargo, test, --locked]\n        exit_code: 0\n";
        let ran = |code: &str| {
            edit(
                CHECK,
                at,
                &format!(
                    "argv: [cargo, test, --locked]\n        exit_code: {code}\n        expected_exit_code: {code}\n"
                ),
            )
        };
        assert!(parse(&ran("9223372036854775807")).is_ok());
        assert!(parse(&ran("-9223372036854775808")).is_ok());
        for zero in ["0.0e+9223372036854775808", "0.0e-9223372036854775809"] {
            assert!(parse(&ran(zero)).is_ok(), "{zero}");
        }
        for code in ["9223372036854775808", "-9223372036854775809"] {
            let text = problems(&ran(code));
            assert!(text.contains("exit_code"), "{code}: {text}");
            assert!(!text.contains("expected i64"), "{code}: {text}");
        }
        assert!(problems(&ran("9223372036854775808")).contains("number out of range"));
    }

    #[cfg(unix)]
    #[test]
    fn a_record_in_an_unlistable_directory_reads_the_same_in_any_case() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("concordance-unlisted-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["claims", "plain"] {
            fs::create_dir_all(root.join(directory)).expect("mkdir");
        }
        let id = "widget.release-checks-pass";
        fs::write(root.join(format!("claims/{id}.yaml")), CLAIM).expect("write");
        for file in ["any.yaml", "claims", "checks"] {
            fs::write(root.join("plain").join(file), CLAIM).expect("write");
        }
        for directory in ["claims", "plain"] {
            let search_only = fs::Permissions::from_mode(0o111);
            fs::set_permissions(root.join(directory), search_only).expect("chmod");
        }
        let listable = fs::read_dir(root.join("claims")).is_ok();
        let exact = load(root.join(format!("claims/{id}.yaml")));
        let upper = root.join(format!("claims/{}.yaml", id.to_uppercase()));
        let folded = upper.exists().then(|| load(&upper));
        let plain: Vec<_> = ["any.yaml", "claims", "checks"]
            .map(|file| load(root.join("plain").join(file)))
            .into_iter()
            .filter(Result::is_err)
            .collect();
        for directory in ["claims", "plain"] {
            let open = fs::Permissions::from_mode(0o755);
            fs::set_permissions(root.join(directory), open).expect("chmod");
        }
        fs::remove_dir_all(&root).expect("cleanup");
        assert!(plain.is_empty(), "{plain:?}");
        if listable {
            return;
        }
        let text = exact.expect_err("unlistable").join("\n");
        assert!(text.contains("cannot list"), "{text}");
        if let Some(folded) = folded {
            assert_eq!(
                folded.expect_err("unlistable").join("\n"),
                text.replace(id, &id.to_uppercase())
            );
        }
    }

    #[test]
    fn a_hard_linked_record_is_read_under_its_requested_name() {
        let names = || vec![OsString::from(".alpha.yaml"), OsString::from("alpha.yaml")];
        let pick = |given: &str| {
            pick_entry(names(), OsStr::new(given), |_| true)
                .map(|n| n.to_string_lossy().into_owned())
        };
        assert_eq!(pick("ALPHA.yaml").as_deref(), Some("alpha.yaml"));
        assert_eq!(pick(".ALPHA.yaml").as_deref(), Some(".alpha.yaml"));
        assert_eq!(pick("beta.yaml"), None);
    }

    #[cfg(unix)]
    #[test]
    fn records_directory_names_are_read_as_listed() {
        let root = std::env::temp_dir().join(format!("concordance-dircase-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["store", "plain/Claims"] {
            fs::create_dir_all(root.join(directory)).expect("mkdir");
        }
        std::os::unix::fs::symlink(root.join("store"), root.join("claims")).expect("link");
        fs::write(root.join("store/wrong.yaml"), CLAIM).expect("write");
        fs::write(root.join("plain/Claims/wrong.yaml"), CLAIM).expect("write");
        assert!(load(root.join("claims/wrong.yaml")).is_err());
        assert!(load(root.join("plain/Claims/wrong.yaml")).is_ok());
        // Where the filesystem ignores case, the other spelling must give the same result.
        if root.join("CLAIMS").exists() {
            assert!(load(root.join("CLAIMS/wrong.yaml")).is_err());
            assert!(load(root.join("plain/claims/wrong.yaml")).is_ok());
            // A record set opens `claims` whatever case lists it, so it checks link targets.
            let id = "widget.release-checks-pass";
            fs::remove_file(root.join("plain/Claims/wrong.yaml")).expect("rm");
            fs::write(root.join("plain/alternate.txt"), CLAIM).expect("write");
            std::os::unix::fs::symlink(
                root.join("plain/alternate.txt"),
                root.join(format!("plain/Claims/{id}.yaml")),
            )
            .expect("link");
            let text = RecordSet::load(root.join("plain"))
                .expect_err("misnamed target")
                .join("\n");
            assert!(
                text.contains(&format!("file must be named {id}.yaml")),
                "{text}"
            );
        }
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn record_set_checks_targets_through_a_linked_directory() {
        let root = std::env::temp_dir().join(format!("concordance-dirlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["store", "objects"] {
            fs::create_dir_all(root.join(directory)).expect("mkdir");
        }
        let id = "widget.release-checks-pass";
        std::os::unix::fs::symlink(root.join("store"), root.join("claims")).expect("link");
        fs::write(root.join(format!("objects/{id}.yaml")), CLAIM).expect("write");
        std::os::unix::fs::symlink(
            root.join(format!("objects/{id}.yaml")),
            root.join(format!("store/{id}.yaml")),
        )
        .expect("link");
        assert!(RecordSet::load(&root).is_ok());
        fs::remove_file(root.join(format!("store/{id}.yaml"))).expect("rm");
        fs::write(root.join("objects/alternate.txt"), CLAIM).expect("write");
        std::os::unix::fs::symlink(
            root.join("objects/alternate.txt"),
            root.join(format!("store/{id}.yaml")),
        )
        .expect("link");
        let text = RecordSet::load(&root)
            .expect_err("misnamed target")
            .join("\n");
        assert!(
            text.contains(&format!("file must be named {id}.yaml")),
            "{text}"
        );
        fs::remove_file(root.join("claims")).expect("rm");
        fs::create_dir_all(root.join("claims")).expect("mkdir");
        std::os::unix::fs::symlink(
            root.join("objects/alternate.txt"),
            root.join(format!("claims/{id}.yaml")),
        )
        .expect("link");
        assert!(RecordSet::load(&root).is_err());
        fs::write(root.join("store/kind.yaml"), CLAIM).expect("write");
        std::os::unix::fs::symlink(root.join("store"), root.join("checks")).expect("link");
        let text = load(root.join("checks/kind.yaml"))
            .expect_err("kind")
            .join("\n");
        assert!(text.contains("a claim in checks/"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn record_set_reports_unreadable_directories() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("concordance-perm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claims")).expect("mkdir");
        fs::write(root.join("claims/widget.release-checks-pass.yaml"), CLAIM).expect("write");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o600)).expect("chmod");
        // Privileged users ignore search permission; there is nothing to observe then.
        if fs::symlink_metadata(root.join("claims")).is_err() {
            let text = RecordSet::load(&root).expect_err("unreadable").join("\n");
            assert!(text.contains("claims"), "{text}");
        }
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("chmod");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn text_needs_a_visible_character() {
        for blank in [" ", "  ", "\t\n"] {
            let errors =
                schema::violations_of(&Value::from(blank), SCHEMA, "text").expect("schema");
            assert!(errors.join("\n").contains("all whitespace"), "{blank:?}");
        }
        assert!(schema::violations_of(&Value::from(" a "), SCHEMA, "text")
            .expect("schema")
            .is_empty());
        assert!(
            problems(&edit(CHECK, "ref: logs/cargo-test.txt", "ref: \"  \""))
                .contains("all whitespace")
        );
        assert!(problems(&edit(
            CLAIM,
            "statement: >-",
            "statement: \"   \"\nx-statement: >-"
        ))
        .contains("all whitespace"));
    }

    #[test]
    fn structure_is_enforced() {
        assert!(problems(&edit(CLAIM, "units:\n", "unitz:\n")).contains("unknown field"));
        assert!(problems(&edit(CLAIM, "record: claim", "record: receipt"))
            .contains("must be \"claim\" or \"check\""));
        assert!(problems(&edit(CLAIM, "version: 1", "version: 2")).contains("out of range"));
        assert!(
            problems(&edit(CLAIM, "  - id: lint\n", "  - id: unit-tests\n"))
                .contains("duplicate unit")
        );
        let unknown_unit = edit(CHECK, "  - unit: lint\n", "  - unit: lnit\n");
        assert!(
            assess(&claim(CLAIM), &check(&unknown_unit)).expect_err("unit")[0]
                .contains("no unit lnit")
        );
        let no_capture = edit(
            CHECK,
            "      - method: capture\n        capture: settings.empty\n",
            "      - method: inspection\n",
        );
        let no_capture = edit(
            &no_capture,
            "        outcome: passed\n    evidence:\n      - kind: catalog-verification",
            "        outcome: passed\n        evidence:\n          - kind: url\n            ref: https://example.org/screen.png\n    evidence:\n      - kind: catalog-verification",
        );
        assert!(
            assess(&claim(CLAIM), &check(&no_capture)).expect_err("requires")[0]
                .contains("requires a passed capture step")
        );
        assert!(
            problems(&edit(CHECK, "        platform: ios\n", "")).contains("platform: required")
        );
        let no_receipt = edit(
            CHECK,
            "    evidence:\n      - kind: url\n        ref: https://git.example.org/example/widget/pulls/42#comment-7\n",
            "",
        );
        assert!(problems(&no_receipt).contains("cites at least one receipt"));
    }

    #[test]
    fn record_set_layout() {
        let root = std::env::temp_dir().join(format!("concordance-records-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claims")).expect("mkdir");
        fs::create_dir_all(root.join("checks")).expect("mkdir");
        let claim_path = root.join("claims/widget.release-checks-pass.yaml");
        let check_path = root.join("checks/widget.release-checks-pass.checker-2026-12-01.yaml");
        fs::write(&claim_path, CLAIM).expect("write");
        fs::write(&check_path, CHECK).expect("write");
        let set = RecordSet::load(&root).expect("load");
        assert_eq!((set.claims.len(), set.checks.len()), (1, 1));

        fs::write(root.join("checks/renamed.yaml"), CHECK).expect("write");
        let errors = RecordSet::load(&root).expect_err("misnamed").join("\n");
        assert!(errors.contains("file must be named"), "{errors}");
        fs::remove_file(root.join("checks/renamed.yaml")).expect("rm");

        fs::write(root.join("checks/widget.release-checks-pass.yaml"), CLAIM).expect("write");
        let errors = RecordSet::load(&root).expect_err("misplaced").join("\n");
        assert!(errors.contains("belongs in claims/"), "{errors}");
        fs::remove_file(root.join("checks/widget.release-checks-pass.yaml")).expect("rm");

        fs::remove_file(&claim_path).expect("rm");
        let errors = RecordSet::load(&root).expect_err("dangling").join("\n");
        assert!(
            errors.contains("unknown claim widget.release-checks-pass"),
            "{errors}"
        );

        fs::write(&claim_path, [&[0xff_u8][..], CLAIM.as_bytes()].concat()).expect("write");
        let errors = RecordSet::load(&root).expect_err("utf-8").join("\n");
        assert!(errors.contains("not UTF-8"), "{errors}");
        let _ = fs::remove_dir_all(&root);
    }
}
