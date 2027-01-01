//! The sync plan: what to do in a host so its joint origins match the source's connector table.
//!
//! Rules:
//! - Connectors are matched by stable `id`, never by name alone. The host remembers which origin
//!   it made for which id ([`HostRecord`], kept in the host's design metadata under [`HOST_KEY`]).
//! - A missing origin is created with the connector's exact name.
//! - An origin whose frame differs from the one resolved on the linked marker by more than
//!   [`TOL`] is re-pointed: the host layer deletes it, creates it again under the same name and
//!   re-attaches every joint that used it (`joint.edit`), because a re-created origin is not
//!   picked up by its joints on its own.
//! - A renamed connector renames its origin; the joints are re-attached the same way.
//! - Nothing is ever deleted. A connector that left the table (or is retired) is reported with
//!   the joints that still use its origin; the origin and the record stay.
//! - An origin of the same name that the plugin did not make is never touched: it is adopted
//!   when its frame already matches, otherwise reported as a conflict.
//! - Check mode is the same plan, applied to nothing: the host is in sync when the plan has no
//!   actions and no issues.

use crate::frame::{Deviation, Frame, TOL};
use crate::table::{Table, NOMINAL_TOL};
use std::collections::BTreeMap;

/// Host design-metadata key for the record of what the plugin made.
pub const HOST_KEY: &str = "io.github.ahanin.linked-connectors.host";
/// A joint origin as the host has it now.
#[derive(Clone, Debug, PartialEq)]
pub struct HostOrigin {
    pub name: String,
    /// The origin's frame. `None`: not known. For an origin the plugin made, the host layer gives
    /// `None` when the origin no longer sits on the faces the rule picks now (so it is re-pointed);
    /// for any other origin, when its frame was not read (check mode reads nothing it would have to
    /// build first).
    pub frame: Option<Frame>,
    /// Joints (names or ids) that use this origin as a or b.
    pub joints: Vec<String>,
}

/// What the host remembers between syncs: which origin name it made for which connector id,
/// and the table revision it last synced to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostRecord {
    pub source_rev: u64,
    pub managed: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Create { id: String, name: String, frame: Frame },
    Rename { id: String, from: String, to: String, joints: Vec<String> },
    /// `deviation`: how far the origin is off, `None` when it no longer sits on the rule's faces.
    Repoint { id: String, name: String, frame: Frame, deviation: Option<Deviation>, joints: Vec<String> },
    /// An origin of this name already exists with the right frame: record it as ours.
    Adopt { id: String, name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    /// The connector left the table or was retired. The origin stays; these joints still use it.
    Removed { id: String, name: String, joints: Vec<String>, retired: bool },
    /// An origin of this name exists that the plugin did not make, at another frame. Untouched.
    Conflict { id: String, name: String, deviation: Option<Deviation> },
    /// An origin of this name that the plugin did not make, whose frame was not read (check mode).
    /// Sync reads it: it adopts it when it matches, and otherwise reports a conflict.
    Unverified { id: String, name: String },
    /// The marker the connector sits on could not be resolved in the host (link not updated,
    /// marker body renamed or gone). Nothing is done for this connector.
    MarkerMissing { id: String, name: String },
    /// The frame resolved on the marker is further from the table's nominal than NOMINAL_TOL:
    /// the source moved its marker without updating the table, or the other way round.
    NominalDrift { id: String, name: String, deviation: Deviation },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub actions: Vec<Action>,
    pub issues: Vec<Issue>,
    /// Connector ids already in sync.
    pub unchanged: Vec<String>,
    /// The record to store after the actions are carried out.
    pub record: HostRecord,
}

impl Plan {
    /// Check mode: in sync when there is nothing to do and nothing to report.
    pub fn in_sync(&self) -> bool {
        self.actions.is_empty() && self.issues.is_empty()
    }
}

/// Work out the plan.
///
/// `resolved` holds, per connector id, the frame its attach rule gives on the linked marker in
/// this host (`None`: the marker could not be found). The host layer resolves it; this function
/// only compares.
pub fn plan(table: &Table, resolved: &BTreeMap<String, Option<Frame>>, host: &[HostOrigin], record: &HostRecord) -> Plan {
    let by_name: BTreeMap<&str, &HostOrigin> = host.iter().map(|o| (o.name.as_str(), o)).collect();
    let mut p = Plan { record: HostRecord { source_rev: table.rev, managed: record.managed.clone() }, ..Default::default() };
    // Which ids own which host names, so a rename never takes another connector's origin.
    let owner_of = |name: &str| record.managed.iter().find(|(_, n)| n.as_str() == name).map(|(i, _)| i.clone());

    for c in table.connectors.iter().filter(|c| !c.retired) {
        let Some(Some(want)) = resolved.get(&c.id).copied() else {
            p.issues.push(Issue::MarkerMissing { id: c.id.clone(), name: c.name.clone() });
            continue;
        };
        let drift = want.deviation(&c.nominal);
        if !drift.within(NOMINAL_TOL) {
            p.issues.push(Issue::NominalDrift { id: c.id.clone(), name: c.name.clone(), deviation: drift });
        }

        // The origin this connector owns now (recorded but gone from the host: make it again).
        let current: Option<String> = record.managed.get(&c.id).filter(|n| by_name.contains_key(n.as_str())).cloned();

        match current {
            Some(cur) => {
                let o = by_name[cur.as_str()];
                let mut name = cur.clone();
                if cur != c.name {
                    if let Some(other) = by_name.get(c.name.as_str()) {
                        // The new name is taken by an origin this connector does not own.
                        p.issues.push(Issue::Conflict { id: c.id.clone(), name: c.name.clone(), deviation: other.frame.map(|f| f.deviation(&want)) });
                        continue;
                    }
                    p.actions.push(Action::Rename { id: c.id.clone(), from: cur.clone(), to: c.name.clone(), joints: o.joints.clone() });
                    name = c.name.clone();
                }
                let dev = o.frame.map(|f| f.deviation(&want));
                if !dev.is_some_and(|d| d.within(TOL)) {
                    p.actions.push(Action::Repoint { id: c.id.clone(), name: name.clone(), frame: want, deviation: dev, joints: o.joints.clone() });
                } else if name == cur {
                    p.unchanged.push(c.id.clone());
                }
                p.record.managed.insert(c.id.clone(), name);
            }
            None => match by_name.get(c.name.as_str()) {
                Some(o) if owner_of(&c.name).is_none() => {
                    let Some(dev) = o.frame.map(|f| f.deviation(&want)) else {
                        p.issues.push(Issue::Unverified { id: c.id.clone(), name: c.name.clone() });
                        continue;
                    };
                    if dev.within(TOL) {
                        p.actions.push(Action::Adopt { id: c.id.clone(), name: c.name.clone() });
                        p.record.managed.insert(c.id.clone(), c.name.clone());
                    } else {
                        p.issues.push(Issue::Conflict { id: c.id.clone(), name: c.name.clone(), deviation: Some(dev) });
                    }
                }
                Some(o) => {
                    // Owned by another id (a name handed from one connector to another).
                    p.issues.push(Issue::Conflict { id: c.id.clone(), name: c.name.clone(), deviation: o.frame.map(|f| f.deviation(&want)) });
                }
                None => {
                    p.actions.push(Action::Create { id: c.id.clone(), name: c.name.clone(), frame: want });
                    p.record.managed.insert(c.id.clone(), c.name.clone());
                }
            },
        }
    }

    // Recorded connectors that are no longer active in the table: flag, never delete.
    for (id, name) in &record.managed {
        let row = table.connectors.iter().find(|c| &c.id == id);
        if row.map_or(true, |c| c.retired) {
            let joints = by_name.get(name.as_str()).map(|o| o.joints.clone()).unwrap_or_default();
            p.issues.push(Issue::Removed { id: id.clone(), name: name.clone(), joints, retired: row.is_some() });
        }
    }
    p
}
