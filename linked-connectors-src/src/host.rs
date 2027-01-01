//! Reading a host's replies (pure, so it is tested natively on captured replies): which component
//! links the source, where each marker body sits in it, which joints use which origin, and the
//! record the plugin keeps in the host.

use crate::frame::Frame;
use crate::marker::{self, Placement, IDENTITY};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// What the plugin keeps about one origin it made: its name, the faces it sits on and the frame it
/// had at the last sync.
#[derive(Clone, Debug, PartialEq)]
pub struct OriginRecord {
    pub name: String,
    pub rim_face: String,
    pub top_face: String,
    pub x_face: String,
    pub frame: Frame,
    /// The attach rule it was made by.
    pub rule: String,
}

impl OriginRecord {
    /// Holes of one part share their end face, so the round face tells them apart.
    pub fn is_hole(&self) -> bool {
        self.rule == crate::marker::RULE_HOLE_AXIS
    }
}

/// The host record for one source (design metadata [`crate::sync::HOST_KEY`]; schema 2 keeps one
/// per source under `sources`, see [`Records`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub source_component: String,
    pub source_design: String,
    pub source_rev: u64,
    pub origins: BTreeMap<String, OriginRecord>,
    /// Parameters the plugin added or adopted.
    pub parameters: BTreeSet<String>,
    /// Shared parameters this host imports (opt-in; empty: none).
    pub imports: BTreeSet<String>,
}

fn v3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    (a.len() == 3).then(|| Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?]))?
}

pub fn frame_json(f: &Frame) -> Value {
    json!({"origin": f.origin, "z": f.z, "x": f.x})
}

pub fn frame_from(v: &Value) -> Option<Frame> {
    Some(Frame { origin: v3(&v["origin"])?, z: v3(&v["z"])?, x: v3(&v["x"])? })
}

impl Record {
    pub fn parse(v: Option<&Value>) -> Record {
        let Some(v) = v else { return Record::default() };
        let mut r = Record {
            source_component: v["source"]["component"].as_str().unwrap_or("").into(),
            source_design: v["source"]["design"].as_str().unwrap_or("").into(),
            source_rev: v["source"]["rev"].as_u64().unwrap_or(0),
            ..Default::default()
        };
        if let Some(o) = v["origins"].as_object() {
            for (id, e) in o {
                if let (Some(name), Some(frame)) = (e["name"].as_str(), frame_from(&e["frame"])) {
                    r.origins.insert(
                        id.clone(),
                        OriginRecord {
                            name: name.into(),
                            rim_face: e["rim_face"].as_str().unwrap_or("").into(),
                            top_face: e["top_face"].as_str().unwrap_or("").into(),
                            x_face: e["x_face"].as_str().unwrap_or("").into(),
                            frame,
                            rule: e["rule"].as_str().unwrap_or(crate::marker::RULE_DISC_TOP_PIN_X).into(),
                        },
                    );
                }
            }
        }
        let names = |k: &str| -> BTreeSet<String> { v[k].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect() };
        r.parameters = names("parameters");
        r.imports = names("imports");
        r
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        for (id, e) in &self.origins {
            o.insert(
                id.clone(),
                json!({"name": e.name, "rim_face": e.rim_face, "top_face": e.top_face, "x_face": e.x_face, "frame": frame_json(&e.frame), "rule": e.rule}),
            );
        }
        json!({"source": {"component": self.source_component, "design": self.source_design, "rev": self.source_rev},
               "origins": o, "parameters": self.parameters, "imports": self.imports})
    }

    /// The core plan's view: connector id → origin name.
    pub fn managed(&self) -> BTreeMap<String, String> {
        self.origins.iter().map(|(i, e)| (i.clone(), e.name.clone())).collect()
    }
}

/// The host's records, one per source component (schema 2):
/// `{"schema": 2, "plugin": …, "sources": {"<component name>": <record>}}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Records {
    pub by_source: BTreeMap<String, Record>,
}

impl Records {
    pub fn parse(v: Option<&Value>) -> Records {
        let mut r = Records::default();
        let Some(v) = v else { return r };
        for (name, rec) in v["sources"].as_object().into_iter().flatten() {
            let mut one = Record::parse(Some(rec));
            one.source_component = name.clone();
            r.by_source.insert(name.clone(), one);
        }
        r
    }

    pub fn to_json(&self) -> Value {
        let s: Map<String, Value> = self.by_source.iter().map(|(k, r)| (k.clone(), r.to_json())).collect();
        json!({"schema": 2, "plugin": crate::PLUGIN_ID, "sources": s})
    }

    /// The record of one source (empty when the host has not synced it yet).
    pub fn of(&self, source: &str) -> Record {
        self.by_source.get(source).cloned().unwrap_or_default()
    }
}

/// Components that may hold a linked source's table: every component that is not inside a link
/// (nested link copies carry `link`) and is not the root. Links come first.
pub fn candidates(list: &Value) -> Vec<(u64, String)> {
    let comps = list["components"].as_array().cloned().unwrap_or_default();
    let linked: BTreeSet<u64> = comps.iter().filter_map(|c| c["link"].as_u64()).collect();
    let mut v: Vec<(bool, u64, String)> = comps
        .iter()
        .filter_map(|c| {
            let id = c["id"].as_u64()?;
            (id != 0 && c["link"].is_null()).then(|| (!linked.contains(&id), id, c["name"].as_str().unwrap_or("").to_string()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, i, n)| (i, n)).collect()
}

fn comp<'a>(list: &'a Value, id: u64) -> Option<&'a Value> {
    list["components"].as_array()?.iter().find(|c| c["id"].as_u64() == Some(id))
}

/// Whether any component of the design holds this body, the root (which has no placement) included.
pub fn has_body(list: &Value, body: &str) -> bool {
    list["components"].as_array().into_iter().flatten().any(|c| c["bodies"].as_array().into_iter().flatten().any(|b| b.as_str() == Some(body)))
}

/// Occurrence id → (component it places, parent component, placement).
fn occurrences(list: &Value) -> BTreeMap<u64, (u64, Option<u64>, Placement)> {
    let mut m = BTreeMap::new();
    for c in list["components"].as_array().into_iter().flatten() {
        let cid = c["id"].as_u64().unwrap_or(u64::MAX);
        for o in c["occurrences"].as_array().into_iter().flatten() {
            if let Some(oid) = o["id"].as_u64() {
                m.insert(oid, (cid, o["parent"].as_u64(), marker::placement(&o["transform"]).unwrap_or(IDENTITY)));
            }
        }
    }
    m
}

/// The occurrence's placement in the world, and its path from the top ([top, …, occurrence]).
/// A parent component placed more than once is followed through its first placement.
pub fn world(list: &Value, occurrence: u64) -> Option<(Placement, Vec<u64>)> {
    let occ = occurrences(list);
    let mut m = IDENTITY;
    let mut path = vec![];
    let mut cur = occurrence;
    for _ in 0..64 {
        let (_, parent, p) = *occ.get(&cur)?;
        m = marker::then(&m, &p);
        path.push(cur);
        match parent {
            None | Some(0) => {
                path.reverse();
                return Some((m, path));
            }
            Some(pc) => {
                cur = *occ.iter().find(|(_, (c, _, _))| *c == pc)?.0;
            }
        }
    }
    None
}

/// The first placement of a component.
pub fn first_occurrence(list: &Value, component: u64) -> Option<u64> {
    comp(list, component)?["occurrences"].as_array()?.first()?["id"].as_u64()
}

/// Where a body of the source sits in the host: the host's name for it (a copy of a name the host
/// already has gets " (2)" …) and the occurrence that holds it, within the source link's placement.
pub fn find_marker(list: &Value, link_occurrence: u64, body: &str) -> Option<(String, u64)> {
    let occ = occurrences(list);
    // walk the placements below the link occurrence
    let mut stack = vec![link_occurrence];
    let mut seen = BTreeSet::new();
    while let Some(o) = stack.pop() {
        if !seen.insert(o) {
            continue;
        }
        let (cid, _, _) = *occ.get(&o)?;
        let c = comp(list, cid)?;
        for b in c["bodies"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if b == body || (b.starts_with(body) && b[body.len()..].starts_with(" (") && b.ends_with(')')) {
                return Some((b.to_string(), o));
            }
        }
        for ch in c["children"].as_array().into_iter().flatten() {
            if let Some(id) = ch["id"].as_u64().or_else(|| ch.as_u64()) {
                stack.push(id);
            }
        }
    }
    None
}

/// The link feature's id prefix in face names (`F3:link:…` for the feature 3 that links the source).
pub fn link_feature_prefix(timeline: &Value, link_name: &str) -> Option<String> {
    timeline["timeline"]
        .as_array()?
        .iter()
        .find(|f| f["type"].as_str() == Some("BaseFeature") && f["name"].as_str() == Some(link_name))
        .and_then(|f| f["id"].as_u64())
        .map(|id| format!("F{id}:"))
}

/// One end of a joint: which faces its origin sits on (from `joint.inspect`, sync) or, when only
/// `joint.list` could be read (check: `joint.inspect` counts as an edit command for a plugin), its
/// frame and the placements it sits in.
#[derive(Clone, Debug, PartialEq)]
pub struct JointEnd {
    pub joint: String,
    pub side: &'static str,
    pub end: String,
    pub x_face: String,
    /// The round face the end sits at (snap `face`).
    pub face: String,
    /// (origin, z) in the world, from `joint.list`.
    pub frame: Option<([f64; 3], [f64; 3])>,
    /// The occurrences the end sits on: its own and those inside it (`a`, `a_inside`).
    pub inside: Vec<u64>,
}

/// Every joint end that sits on a face circle (`joint.inspect`'s snaps).
pub fn joint_ends(inspect: &Value) -> Vec<JointEnd> {
    let mut out = vec![];
    for j in inspect["joints"].as_array().into_iter().flatten() {
        let name = j["name"].as_str().map(String::from).unwrap_or_else(|| j["id"].to_string());
        for side in ["a", "b"] {
            let s = &j[side]["snap"];
            if s["type"].as_str() != Some("circle_center") {
                continue;
            }
            out.push(JointEnd {
                joint: name.clone(),
                side,
                end: s["end"].as_str().unwrap_or("").into(),
                x_face: s["x"]["face"].as_str().unwrap_or("").into(),
                face: s["face"].as_str().unwrap_or("").into(),
                frame: None,
                inside: vec![],
            });
        }
    }
    out
}

/// Every joint end with its frame (`joint.list`).
pub fn joint_ends_from_list(list: &Value) -> Vec<JointEnd> {
    let mut out = vec![];
    for j in list["joints"].as_array().into_iter().flatten() {
        let name = j["name"].as_str().map(String::from).unwrap_or_else(|| j["id"].to_string());
        for side in ["a", "b"] {
            let f = &j[format!("frame_{side}")];
            let (Some(o), Some(z)) = (v3(&f["origin"]), v3(&f["z"])) else { continue };
            let mut inside: Vec<u64> = j[side].as_u64().into_iter().collect();
            inside.extend(j[format!("{side}_inside")].as_array().into_iter().flatten().filter_map(Value::as_u64));
            out.push(JointEnd { joint: name.clone(), side, end: String::new(), x_face: String::new(), face: String::new(), frame: Some((o, z)), inside });
        }
    }
    out
}

/// The joint ends that use a recorded origin: the same top and pin faces (from `joint.inspect`;
/// for a hole also the same bore, as the holes of a part share their end face),
/// or, read from `joint.list`, an end on the marker's placement at the origin's frame (`at`).
pub fn ends_using<'a>(ends: &'a [JointEnd], rec: &OriginRecord, at: &Frame, marker_occ: Option<u64>) -> Vec<&'a JointEnd> {
    ends.iter()
        .filter(|e| match e.frame {
            None => !rec.top_face.is_empty() && e.end == rec.top_face && e.x_face == rec.x_face && (!rec.is_hole() || e.face == rec.rim_face),
            Some((o, z)) => {
                let d = ((o[0] - at.origin[0]).powi(2) + (o[1] - at.origin[1]).powi(2) + (o[2] - at.origin[2]).powi(2)).sqrt();
                let c = (z[0] * at.z[0] + z[1] * at.z[1] + z[2] * at.z[2]).abs();
                d <= 1e-6 && c >= 1.0 - 1e-9 && marker_occ.is_none_or(|m| e.inside.contains(&m))
            }
        })
        .collect()
}

/// `joint.list`'s origin names.
pub fn origin_names(list: &Value) -> Vec<String> {
    list["origins"].as_array().into_iter().flatten().filter_map(|o| o["name"].as_str().map(String::from)).collect()
}

/// User parameters (`parameters.list`).
pub fn user_params(list: &Value) -> Vec<crate::params::HostParam> {
    list["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["source"].as_str().is_none_or(|s| s == "user"))
        .filter_map(|p| {
            Some(crate::params::HostParam {
                name: p["name"].as_str()?.into(),
                value: p["value"].as_f64()?,
                expression: p["expression"].as_str().unwrap_or("").into(),
            })
        })
        .collect()
}
