//! Who may use an entry's control, an agent or only the person, and the
//! `colophon/area/1` document an app and its agents read that from.
use crate::controls::{check_inputs, Input};
use crate::{fail, Catalog, Entry, Result, ValidationReport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const FORMAT: &str = "colophon/area/1";
const MAX_CONTROLS: usize = 32;
/// Bytes in `section__action`, the name an agent calls.
const MAX_NAME: usize = 64;
/// What an action may take when its section has one letter.
const MAX_ACTION: usize = MAX_NAME - "s__".len();
const MAX_IDENTIFIER: usize = 128;
const MAX_LINE: usize = 200;
const MAX_WRITES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// The agent may call it and the person may press it.
    Agent,
    /// The person only.
    Person,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Does {
    Look,
    /// Changes only what is on the screen; nothing is saved.
    Draft,
    /// Leaves something the person answers.
    Suggest,
    /// Opens the app's own page.
    Open,
    /// The person says no to what an agent offered.
    Decline,
    /// Takes back what was done.
    Undo,
    Save,
    Send,
    Approve,
    Pay,
    Share,
    Remove,
}
impl Does {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Look => "look",
            Self::Draft => "draft",
            Self::Suggest => "suggest",
            Self::Open => "open",
            Self::Decline => "decline",
            Self::Undo => "undo",
            Self::Save => "save",
            Self::Send => "send",
            Self::Approve => "approve",
            Self::Pay => "pay",
            Self::Share => "share",
            Self::Remove => "remove",
        }
    }
    fn open_to_agents(self) -> bool {
        matches!(self, Self::Look | Self::Draft | Self::Suggest)
    }
    fn saves_nothing(self) -> bool {
        matches!(self, Self::Look | Self::Draft | Self::Open)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub who: Who,
    pub does: Does,
    pub action: String,
    /// Absent: the inputs of the entry's `control`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<Input>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writes: Option<Written>,
    /// Calling it opens a new card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub card: bool,
}

/// One kind of record, or several.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Written {
    One(Writes),
    Several(Vec<Writes>),
}
impl Written {
    fn list(&self) -> &[Writes] {
        match self {
            Self::One(one) => std::slice::from_ref(one),
            Self::Several(list) => list,
        }
    }
}

/// The records a control changes, so that a replay finds the control of a change.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Writes {
    pub kind: String,
    pub fields: Vec<String>,
}

/// `[a-z][a-z0-9_]*`
pub(crate) fn valid_action(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `[a-z][A-Za-z0-9_]*`
fn valid_input(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A section of a Colophon library: `reading.saved`.
fn valid_library(s: &str) -> bool {
    s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_'))
        && s.split(['.', '_']).all(|part| !part.is_empty())
}

fn valid_section(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Characters that hide, reorder or imitate text. U+200D stays: emoji are joined with it.
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}' | '\u{200C}' | '\u{200E}' | '\u{200F}'
        | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FEFF}'
        | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}' | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E007F}')
}

/// Characters that show nothing by themselves.
fn blank(c: char) -> bool {
    c.is_whitespace()
        || matches!(c, '\u{200D}' | '\u{2800}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Whether U+200C changes how a word with this letter looks: Arabic and its relatives, and the
/// scripts of India. It is allowed between two of these, as in Colophon's rules.
fn joins(c: Option<&char>) -> bool {
    c.is_some_and(|c| {
        c.is_alphanumeric()
            && matches!(c, '\u{0600}'..='\u{077F}' | '\u{0860}'..='\u{08FF}' | '\u{0900}'..='\u{0DFF}')
            || matches!(c, '\u{064B}'..='\u{0652}' | '\u{094D}' | '\u{09CD}' | '\u{0A4D}' | '\u{0ACD}'
                | '\u{0B4D}' | '\u{0BCD}' | '\u{0C4D}' | '\u{0CCD}' | '\u{0D4D}' | '\u{0DCA}')
    })
}

/// Why a text is not one plain line of at most `max` code points.
fn line_problem(text: &str, max: usize) -> Option<String> {
    if text.chars().all(blank) {
        return Some("must not be blank".into());
    }
    let all: Vec<char> = text.chars().collect();
    for (n, &c) in all.iter().enumerate() {
        let spelled = c == '\u{200C}' && n > 0 && joins(all.get(n - 1)) && joins(all.get(n + 1));
        let what = match c {
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => "control character",
            c if hidden(c) && !spelled => "hidden character",
            _ => continue,
        };
        return Some(format!(
            "must be one plain line, without the {what} U+{:04X}",
            u32::from(c)
        ));
    }
    let count = text.chars().count();
    (count > max).then(|| format!("is {count} characters; at most {max}"))
}

impl Agent {
    fn inputs<'a>(&'a self, entry: &'a Entry) -> &'a [Input] {
        match (&self.inputs, &entry.control) {
            (Some(own), _) => own,
            (None, Some(control)) => &control.inputs,
            (None, None) => &[],
        }
    }

    pub(crate) fn validate(&self, entry: &Entry, report: &mut ValidationReport) {
        let mut error = |message: String| report.error("agent", &entry.id, "", "agent", &message);
        let does = self.does.as_str();
        if self.who == Who::Agent && !self.does.open_to_agents() {
            error(format!(
                "an agent may only look, draft or suggest; {does} needs who: person"
            ));
        }
        if self.does.saves_nothing() && !entry.data.writes.is_empty() {
            error(format!("{does} saves nothing, so data.writes must be []"));
        }
        if (self.does.open_to_agents() || self.does.saves_nothing()) && self.writes.is_some() {
            error(format!(
                "{does} changes no record the app keeps, so it takes no writes"
            ));
        }
        if self.card && self.who == Who::Person {
            error("card is for an action that an agent calls".into());
        }
        if self.action.len() > MAX_ACTION {
            error(format!("action is longer than {MAX_ACTION} characters"));
        }
        let identifier = &entry.accessibility.identifier;
        if !(1..=MAX_IDENTIFIER).contains(&identifier.len())
            || !identifier.bytes().all(|b| b.is_ascii_graphic())
        {
            error(format!(
                "accessibility.identifier must be 1 to {MAX_IDENTIFIER} visible ASCII characters"
            ));
        }
        let mut line = |what: &str, text: &str, max| {
            if let Some(problem) = line_problem(text, max) {
                error(format!("{what} {problem}"));
            }
        };
        line("accessibility.label", &entry.accessibility.label, MAX_LINE);
        let inputs = || {
            self.inputs(entry)
                .iter()
                .flat_map(|i| std::iter::once(i).chain(&i.of))
        };
        for input in inputs() {
            line(
                &format!("label of input {}", input.name),
                &input.label,
                MAX_LINE,
            );
            for choice in &input.choices {
                line(&format!("choice of input {}", input.name), choice, MAX_LINE);
            }
        }
        let written = self.writes.as_ref().map_or(&[][..], Written::list);
        for writes in written {
            line("writes.kind", &writes.kind, MAX_LINE);
            for field in &writes.fields {
                line("a field in writes", field, MAX_LINE);
            }
        }
        if self.writes.is_some() {
            let kinds: BTreeSet<_> = written.iter().map(|w| &w.kind).collect();
            if !(1..=MAX_WRITES).contains(&written.len()) || kinds.len() < written.len() {
                error(format!("writes names 1 to {MAX_WRITES} kinds, each once"));
            }
        }
        for input in inputs() {
            if !valid_input(&input.name) {
                error(format!(
                    "input name {:?} must be a lowercase letter, then letters, digits and _",
                    input.name
                ));
            }
        }
        if let Some(own) = &self.inputs {
            check_inputs(own, &mut error);
        }
    }
}

type Declared<'a> = (&'a Entry, &'a Agent);

fn declared<'a>(entries: impl Iterator<Item = &'a Entry>) -> Vec<Declared<'a>> {
    entries
        .filter_map(|entry| Some((entry, entry.agent.as_ref()?)))
        .collect()
}

/// What stops these entries from sharing one area, with the entry to change.
fn clashes(entries: &[Declared]) -> Vec<(String, String)> {
    let mut actions = BTreeMap::new();
    let mut controls = BTreeMap::new();
    let mut out = Vec::new();
    for (entry, agent) in entries {
        if let Some(first) = actions.insert(&agent.action, &entry.id) {
            out.push((
                entry.id.clone(),
                format!("action {} is already that of {first}", agent.action),
            ));
        }
        let identifier = &entry.accessibility.identifier;
        let (who, first) = *controls.entry(identifier).or_insert((agent.who, &entry.id));
        if who != agent.who {
            out.push((
                entry.id.clone(),
                format!(
                    "control {identifier} is also that of {first}; one that an agent may call and one only the person may use cannot share it"
                ),
            ));
        }
    }
    out
}

impl Catalog {
    fn on_surface<'a>(&'a self, surface: &'a str) -> impl Iterator<Item = &'a Entry> {
        self.entries
            .values()
            .filter(move |entry| entry.surfaces.iter().any(|s| s == surface))
    }

    /// Rules between the entries of one surface.
    pub(crate) fn check_agents(&self, report: &mut ValidationReport) {
        let surfaces: BTreeSet<&String> = self
            .entries
            .values()
            .filter(|entry| entry.agent.is_some())
            .flat_map(|entry| &entry.surfaces)
            .collect();
        for surface in surfaces {
            let area = declared(self.on_surface(surface));
            for (id, message) in clashes(&area) {
                report.error("agent", &id, "", surface, &message);
            }
            let Some((callable, _)) = area.iter().find(|(_, a)| a.who == Who::Agent) else {
                continue;
            };
            for entry in self.on_surface(surface) {
                if entry.agent.is_none() && !entry.data.writes.is_empty() {
                    report.error(
                        "agent",
                        &entry.id,
                        "",
                        surface,
                        &format!(
                            "writes data on a surface where an agent may call {}; add an agent field saying who may use it",
                            callable.id
                        ),
                    );
                }
            }
        }
    }

    /// The `colophon/area/1` document of every entry with an `agent` field, or of those on
    /// one surface. Its controls are in the order of their actions.
    /// `library` is the section of the library it works in.
    pub fn agent_area(
        &self,
        section: &str,
        name: &str,
        library: Option<&str>,
        surface: Option<&str>,
    ) -> Result<Value> {
        if !valid_section(section) {
            return fail(format!(
                "section {section:?} must be a lowercase letter, then lowercase letters and digits"
            ));
        }
        if let Some(library) = library.filter(|l| !valid_library(l)) {
            return fail(format!(
                "library {library:?} must be a section of a library, such as reading.saved"
            ));
        }
        if let Some(problem) = line_problem(name, MAX_LINE) {
            return fail(format!("name {problem}"));
        }
        let entries = match surface {
            Some(surface) => declared(self.on_surface(surface)),
            None => declared(self.entries.values()),
        };
        let hint = if surface.is_none() {
            " (--surface takes the entries of one surface)"
        } else {
            ""
        };
        if entries.is_empty() {
            return fail(match surface {
                Some(surface) => format!("no entry on surface {surface} has an agent field"),
                None => "no entry has an agent field".into(),
            });
        }
        if let Some((id, message)) = clashes(&entries).first() {
            return fail(format!("{id}: {message}{hint}"));
        }
        if entries.len() > MAX_CONTROLS {
            return fail(format!(
                "{} controls; an area holds at most {MAX_CONTROLS}{hint}",
                entries.len()
            ));
        }
        let mut controls = Map::new();
        for (entry, agent) in entries {
            let called = format!("{section}__{}", agent.action);
            if called.len() > MAX_NAME {
                return fail(format!(
                    "{}: {called} is longer than {MAX_NAME} characters; shorten the section or the action",
                    entry.id
                ));
            }
            let mut control = json!({
                "who": agent.who, "does": agent.does,
                "control": entry.accessibility.identifier, "label": entry.accessibility.label
            });
            let inputs = agent.inputs(entry);
            if !inputs.is_empty() {
                control["inputs"] = json!(inputs);
            }
            if let Some(writes) = &agent.writes {
                control["writes"] = json!(writes);
            }
            if agent.card {
                control["card"] = json!(true);
            }
            controls.insert(agent.action.clone(), control);
        }
        let mut area =
            json!({"format": FORMAT, "section": section, "name": name, "controls": controls});
        if let Some(library) = library {
            area["library"] = json!(library);
        }
        Ok(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_shows_all_it_holds() {
        for good in [
            "Send to the reading app",
            "👩\u{200D}🚀",
            "حفظ",
            "می\u{200C}خواهم",
        ] {
            assert_eq!(line_problem(good, MAX_LINE), None, "{good:?}");
        }
        assert_eq!(line_problem(&"é".repeat(MAX_LINE), MAX_LINE), None);
        assert!(line_problem(&"é".repeat(MAX_LINE + 1), MAX_LINE).is_some());
        for blank in ["", " \u{3000}", "\u{200D}"] {
            assert_eq!(
                line_problem(blank, MAX_LINE).as_deref(),
                Some("must not be blank")
            );
        }
        for c in "\0\t\n\r\u{7F}\u{85}\u{2028}\u{2029}\u{AD}\u{34F}\u{61C}\u{115F}\u{1160}\u{17B4}\u{17B5}\u{180B}\u{180F}\u{200B}\u{200C}\u{200E}\u{200F}\u{202A}\u{202E}\u{2060}\u{2066}\u{2069}\u{3164}\u{FEFF}\u{FFA0}\u{FFF9}\u{FFFB}\u{E0001}\u{E007F}".chars() {
            assert!(line_problem(&format!("a{c}b"), MAX_LINE).is_some(), "{c:?}");
        }
    }

    /// The text rules are Colophon's. Its table of cards lists the characters, and this repository
    /// keeps a copy: `vendor/colophon-cards.json`, from the commit in the file beside it.
    #[test]
    fn hidden_and_blank_are_what_colophon_says() -> Result<()> {
        let table: Value = serde_json::from_str(include_str!("../vendor/colophon-cards.json"))?;
        let listed = |name: &str| -> Vec<std::ops::RangeInclusive<u32>> {
            let point = |s: &str| u32::from_str_radix(s, 16).expect("a code point");
            let ranges = table["characters"][name].as_array().into_iter().flatten();
            ranges
                .filter_map(Value::as_str)
                .map(|r| {
                    let (from, to) = r.split_once('-').unwrap_or((r, r));
                    point(from)..=point(to)
                })
                .collect()
        };
        let (hides, blanks) = (listed("hidden"), listed("blank"));
        assert!(!hides.is_empty() && !blanks.is_empty());
        let among = |list: &[std::ops::RangeInclusive<u32>], c: char| {
            list.iter().any(|r| r.contains(&u32::from(c)))
        };
        for c in '\0'..=char::MAX {
            assert_eq!(hidden(c), among(&hides, c), "{c:?}");
            assert_eq!(blank(c), c.is_whitespace() || among(&blanks, c), "{c:?}");
        }
        assert_eq!(table["limits"]["line"], MAX_LINE);
        Ok(())
    }

    #[test]
    fn an_area_holds_at_most_32_controls() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut catalog = Catalog::load(root.join("examples/agent-area"))?;
        let mut entry = catalog.entry("links.send-links")?.clone();
        for n in catalog
            .entries
            .values()
            .filter(|e| e.agent.is_some())
            .count()..MAX_CONTROLS
        {
            entry.id = format!("links.more-{n}");
            if let Some(agent) = &mut entry.agent {
                agent.action = format!("more_{n}");
            }
            catalog.entries.insert(entry.id.clone(), entry.clone());
        }
        catalog.agent_area("links", "Save links", None, None)?;
        entry.id = "links.one-more".into();
        if let Some(agent) = &mut entry.agent {
            agent.action = "one_more".into();
        }
        catalog.entries.insert(entry.id.clone(), entry);
        let refused = catalog.agent_area("links", "Save links", None, None);
        assert!(refused.is_err_and(|e| e.to_string().starts_with("33 controls")));
        Ok(())
    }
}
