//! The connector table a source design keeps in its design metadata.
//!
//! ```json
//! {"io.github.ahanin.linked-connectors": {"schema": 1, "rev": 1, "design": "...", "units": "mm",
//!   "connectors": [{"id": "bc-001", "name": "EYE_UPPER_R", "marker_body": "...",
//!                   "attach": {...}, "nominal": {"origin": [..], "z": [..], "x": [..]},
//!                   "retired": false, ...}]}}
//! ```
//! `id` is stable for the connector's life; `name` may change (the host origin is renamed).
//! `nominal` is informative and may be rounded: the host compares against the frame resolved
//! from `attach` on the linked marker, and against `nominal` only for drift (see [`NOMINAL_TOL`]).
//! `retired: true` takes a connector out of service without deleting its row.

use crate::frame::Frame;
use serde_json::Value;
use std::collections::BTreeSet;

/// Design-metadata key (reverse DNS).
pub const META_KEY: &str = "io.github.ahanin.linked-connectors";
/// The one schema this version reads.
pub const SCHEMA: u64 = 1;
/// The resolved frame may differ from the stored nominal by this much (mm, and per direction)
/// before the plan reports drift: the nominal is stored rounded.
pub const NOMINAL_TOL: f64 = 0.01;

#[derive(Clone, Debug, PartialEq)]
pub struct Connector {
    pub id: String,
    pub name: String,
    pub marker_body: Option<String>,
    pub nominal: Frame,
    pub retired: bool,
    /// Machine attach rule (`attach.rule`): [`crate::marker::RULE_DISC_TOP_PIN_X`] (default) or
    /// [`crate::marker::RULE_HOLE_AXIS`].
    pub rule: String,
}

/// A parameter the source shares with its hosts (`parameters[]` in the table, optional).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedParam {
    pub name: String,
    /// The value in mm (lengths), degrees (angles) or plain (unitless), as `parameters.list` gives it.
    pub value: f64,
    /// `mm`, `deg` or "" (unitless).
    pub unit: String,
    pub comment: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub rev: u64,
    pub design: String,
    pub connectors: Vec<Connector>,
    pub parameters: Vec<SharedParam>,
}

#[derive(Debug, PartialEq)]
pub enum TableError {
    MissingKey,
    Schema(u64),
    Units(String),
    Field { connector: usize, field: &'static str },
    DuplicateId(String),
    DuplicateName(String),
    BadName(String),
    BadFrame(String),
    BadRule { connector: String, rule: String },
    BadParameter(String),
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TableError::MissingKey => write!(f, "no `{META_KEY}` in the design metadata"),
            TableError::Schema(s) => write!(f, "connector table schema {s}: this plugin reads schema {SCHEMA}"),
            TableError::Units(u) => write!(f, "connector table units `{u}`: only mm"),
            TableError::Field { connector, field } => write!(f, "connector #{connector}: `{field}` missing or the wrong type"),
            TableError::DuplicateId(i) => write!(f, "connector id `{i}` appears twice"),
            TableError::DuplicateName(n) => write!(f, "connector name `{n}` appears twice"),
            TableError::BadName(n) => write!(f, "connector name `{n}`: use A-Z, 0-9 and _ only"),
            TableError::BadFrame(i) => write!(f, "connector `{i}`: nominal z and x must be unit vectors and square to each other"),
            TableError::BadRule { connector, rule } => write!(f, "connector `{connector}`: attach rule `{rule}` is not one this plugin knows (`disc_top_pin_x`, `hole_axis`)"),
            TableError::BadParameter(p) => write!(f, "shared parameter `{p}`: needs a name (letters, digits, _), a numeric value and unit mm, deg or \"\", once"),
        }
    }
}

fn vec3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?])
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Read the table from the metadata object (the whole `metadata` map, or the value under the key).
pub fn parse(metadata: &Value) -> Result<Table, TableError> {
    let t = match metadata.get(META_KEY) {
        Some(v) => v,
        None if metadata.get("connectors").is_some() => metadata,
        None => return Err(TableError::MissingKey),
    };
    let schema = t.get("schema").and_then(Value::as_u64).unwrap_or(0);
    if schema != SCHEMA {
        return Err(TableError::Schema(schema));
    }
    if let Some(u) = t.get("units").and_then(Value::as_str) {
        if u != "mm" {
            return Err(TableError::Units(u.into()));
        }
    }
    let rev = t.get("rev").and_then(Value::as_u64).unwrap_or(0);
    let design = t.get("design").and_then(Value::as_str).unwrap_or("").to_string();
    let rows = t.get("connectors").and_then(Value::as_array).ok_or(TableError::Field { connector: 0, field: "connectors" })?;
    let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
    let mut connectors = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let f = |field: &'static str| TableError::Field { connector: i, field };
        let id = r.get("id").and_then(Value::as_str).ok_or(f("id"))?.to_string();
        let name = r.get("name").and_then(Value::as_str).ok_or(f("name"))?.to_string();
        let nom = r.get("nominal").ok_or(f("nominal"))?;
        let nominal = Frame {
            origin: nom.get("origin").and_then(vec3).ok_or(f("nominal.origin"))?,
            z: nom.get("z").and_then(vec3).ok_or(f("nominal.z"))?,
            x: nom.get("x").and_then(vec3).ok_or(f("nominal.x"))?,
        };
        if !valid_name(&name) {
            return Err(TableError::BadName(name));
        }
        if !nominal.is_valid() {
            return Err(TableError::BadFrame(id));
        }
        if !ids.insert(id.clone()) {
            return Err(TableError::DuplicateId(id));
        }
        if !names.insert(name.clone()) {
            return Err(TableError::DuplicateName(name));
        }
        let rule = r.pointer("/attach/rule").and_then(Value::as_str).unwrap_or(crate::marker::RULE_DISC_TOP_PIN_X).to_string();
        if !crate::marker::RULES.contains(&rule.as_str()) {
            return Err(TableError::BadRule { connector: id, rule });
        }
        connectors.push(Connector {
            id,
            name,
            marker_body: r.get("marker_body").and_then(Value::as_str).map(String::from),
            nominal,
            retired: r.get("retired").and_then(Value::as_bool).unwrap_or(false),
            rule,
        });
    }
    let mut parameters = Vec::new();
    let mut pnames = BTreeSet::new();
    for p in t.get("parameters").and_then(Value::as_array).into_iter().flatten() {
        let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let ok_name = !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.chars().next().unwrap().is_ascii_digit();
        let value = p.get("value").and_then(Value::as_f64);
        let unit = p.get("unit").and_then(Value::as_str).unwrap_or("mm").to_string();
        if !ok_name || value.is_none() || !["mm", "deg", ""].contains(&unit.as_str()) || !pnames.insert(name.clone()) {
            return Err(TableError::BadParameter(name));
        }
        parameters.push(SharedParam { name, value: value.unwrap(), unit, comment: p.get("comment").and_then(Value::as_str).unwrap_or("").to_string() });
    }
    Ok(Table { rev, design, connectors, parameters })
}
