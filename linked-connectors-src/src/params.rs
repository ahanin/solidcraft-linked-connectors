//! Shared parameters: the source's table lists parameters (name, value, unit) its hosts need, such
//! as a width or an eye position. A host keeps them as its own user
//! parameters, so its features can use them; this plan keeps those copies equal to the source.
//!
//! Import is opt-in per host: only the names in the host's import list are handled, and
//! the list is empty until the host asks for names. A shared parameter the host does not import is
//! only listed as available. Rules for the imported ones, the same as for origins:
//! - a missing parameter is added with the source's value;
//! - a parameter the plugin added (recorded) is set to the source's value when it differs
//!   (reported as a mismatch first, so check mode shows it);
//! - a parameter of that name the plugin did not add is adopted when it already has the source's
//!   value, otherwise it is left alone and reported as a conflict;
//! - nothing is deleted: a parameter the plugin added that the source stopped sharing, or that the
//!   host no longer imports, is reported and kept;
//! - an imported name the source does not share is reported.

use crate::table::SharedParam;
use std::collections::BTreeSet;

/// Values within this count as equal (mm, deg or plain).
pub const PARAM_TOL: f64 = 1e-9;

/// A host user parameter as `parameters.list` gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct HostParam {
    pub name: String,
    pub value: f64,
    pub expression: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParamAction {
    Add { name: String, expression: String, comment: String },
    /// The recorded copy differs from the source: set it.
    Set { name: String, from: f64, to: f64, expression: String },
    Adopt { name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParamIssue {
    /// A host parameter of this name the plugin did not add, with another value. Untouched.
    Conflict { name: String, host: f64, source: f64 },
    /// The plugin added it, and the source no longer shares it or the host no longer imports it. Kept.
    Removed { name: String },
    /// The host imports this name, and the source does not share it. Nothing to do.
    NotShared { name: String },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamPlan {
    pub actions: Vec<ParamAction>,
    pub issues: Vec<ParamIssue>,
    pub unchanged: Vec<String>,
    /// Shared by the source, not imported by this host (information only).
    pub available: Vec<String>,
    /// Names the plugin manages after the actions.
    pub managed: BTreeSet<String>,
}

impl ParamPlan {
    pub fn in_sync(&self) -> bool {
        self.actions.is_empty() && self.issues.is_empty()
    }
}

/// The expression a host parameter gets: the value with its unit, at full precision.
pub fn expression(p: &SharedParam) -> String {
    let v = format!("{}", p.value);
    if p.unit.is_empty() { v } else { format!("{v} {}", p.unit) }
}

/// `imports`: the names this host imports (opt-in; empty: none). `managed`: the names the plugin
/// added or adopted in earlier syncs.
pub fn plan(shared: &[SharedParam], host: &[HostParam], managed: &BTreeSet<String>, imports: &BTreeSet<String>) -> ParamPlan {
    let mut p = ParamPlan { managed: managed.clone(), ..Default::default() };
    for s in shared {
        if !imports.contains(&s.name) {
            p.available.push(s.name.clone());
            continue;
        }
        match host.iter().find(|h| h.name == s.name) {
            None => {
                p.actions.push(ParamAction::Add { name: s.name.clone(), expression: expression(s), comment: comment(s) });
                p.managed.insert(s.name.clone());
            }
            Some(h) if (h.value - s.value).abs() <= PARAM_TOL => {
                if managed.contains(&s.name) {
                    p.unchanged.push(s.name.clone());
                } else {
                    p.actions.push(ParamAction::Adopt { name: s.name.clone() });
                    p.managed.insert(s.name.clone());
                }
            }
            Some(h) if managed.contains(&s.name) => {
                p.actions.push(ParamAction::Set { name: s.name.clone(), from: h.value, to: s.value, expression: expression(s) });
            }
            Some(h) => p.issues.push(ParamIssue::Conflict { name: s.name.clone(), host: h.value, source: s.value }),
        }
    }
    let shared_has = |n: &str| shared.iter().any(|s| s.name == n);
    for m in managed {
        if !shared_has(m) || !imports.contains(m) {
            p.issues.push(ParamIssue::Removed { name: m.clone() });
        }
    }
    for i in imports {
        if !shared_has(i) && !managed.contains(i) {
            p.issues.push(ParamIssue::NotShared { name: i.clone() });
        }
    }
    p
}

/// The import list from an entry input: names separated by commas or spaces; `none` clears it.
/// `None`: the input left it empty, so the host keeps its list.
pub fn parse_imports(input: &str) -> Option<BTreeSet<String>> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("none") {
        return Some(BTreeSet::new());
    }
    Some(s.split(|c: char| c == ',' || c.is_whitespace()).map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect())
}

fn comment(s: &SharedParam) -> String {
    let base = "shared by the linked source (Linked Connectors); change it in the source";
    if s.comment.is_empty() { base.into() } else { format!("{}: {base}", s.comment) }
}
