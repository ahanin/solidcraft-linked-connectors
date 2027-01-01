//! SolidCraft glue (wasm only): reads the host, plans with the pure modules, and for `sync`
//! carries the plan out. A host may link several sources with a table (a frame, a plate,
//! a bracket): check and sync go through every one of them unless
//! `source` names one, and the host keeps one record per source. `check` changes nothing. `publish` runs in the source design and
//! refreshes its own table from its markers and parameters.

wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

use crate::frame::{Frame, TOL};
use crate::host::{self, JointEnd, OriginRecord, Record, Records};
use crate::marker::{self, Resolved};
use crate::params::{self, ParamAction, ParamIssue, ParamPlan};
use crate::sync::{self, Action, HostOrigin, HostRecord, Issue, Plan, HOST_KEY};
use crate::table::{self, Table, META_KEY};
use craft::plugin::commands;
use craft::plugin::types::{FieldFailure, PluginError};
use exports::craft::plugin::entry::Guest;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

const PROBE: &str = "__linked_connectors_probe";

struct Plugin;

fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.to_string() })
}
fn run(cmd: &str, args: &Value) -> Result<Value, PluginError> {
    let r = commands::run(cmd, &args.to_string())?;
    serde_json::from_str(&r).map_err(|e| invalid(cmd, format!("unreadable reply: {e}")))
}

/// What is read from the host once per run, for every source.
struct Common {
    list: Value,
    records: Records,
    origins: Vec<String>,
    ends: Vec<JointEnd>,
    /// model.faces replies by body name (several holes sit on one body).
    faces: RefCell<BTreeMap<String, Value>>,
}

/// One linked source that carries a table, and what the host has for it.
struct Host {
    source_id: u64,
    source_name: String,
    table: Table,
    link_occ: u64,
    record: Record,
    /// Per active connector: the resolved frame and faces with the occurrence path, or why not.
    resolved: BTreeMap<String, Result<(Resolved, Vec<u64>), String>>,
}

fn faces_of(c: &Common, body: &str) -> Result<Value, PluginError> {
    if let Some(v) = c.faces.borrow().get(body) {
        return Ok(v.clone());
    }
    let v = run("model.faces", &json!({"body": body}))?;
    c.faces.borrow_mut().insert(body.to_string(), v.clone());
    Ok(v)
}

fn read(params: &Value, edit: bool) -> Result<(Common, Vec<Host>), PluginError> {
    let list = run("component.list", &json!({}))?;
    // document.inspect carries the design metadata too (document.metadata counts as an edit command)
    let timeline = run("document.inspect", &json!({"timeline": "summary", "bodies": false, "sketches": false, "measure": false}))?;
    let records = Records::parse(timeline["metadata"].get(HOST_KEY));

    // ---- the sources: the one named, else every linked component with a table
    let wanted = params["source"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from).or_else(|| params["source"].as_u64().map(|i| i.to_string()));
    let mut found: Vec<(u64, String, Value)> = vec![];
    for (id, name) in host::candidates(&list) {
        if wanted.as_ref().is_some_and(|w| *w != name && *w != id.to_string()) {
            continue;
        }
        let m = run("component.metadata", &json!({"component": id}))?;
        if let Some(t) = m["metadata"].get(META_KEY) {
            found.push((id, name, json!({META_KEY: t})));
        }
    }
    if found.is_empty() {
        return Err(invalid("source", match &wanted {
            Some(w) => format!("`{w}` is not a linked component with a connector table (`{META_KEY}`); run component.update_links if the source has one now"),
            None => format!("no linked component carries a connector table (`{META_KEY}`)"),
        }));
    }
    if found.len() > 1 && params["occurrence"].as_u64().is_some() {
        return Err(invalid("occurrence", format!("several linked components carry a table ({}): name the source the placement belongs to", found.iter().map(|f| f.1.clone()).collect::<Vec<_>>().join(", "))));
    }
    if found.len() > 1 && params::parse_imports(params["import"].as_str().unwrap_or("")).is_some() {
        return Err(invalid("import", "several linked components carry a table: name the source whose parameters to import"));
    }

    let jl = run("joint.list", &json!({}))?;
    let origins = host::origin_names(&jl);
    // joint.inspect (the faces each joint end sits on) is an edit command for a plugin: sync reads it,
    // check matches joint ends by frame from joint.list
    let ends = if edit { host::joint_ends(&run("joint.inspect", &json!({}))?) } else { host::joint_ends_from_list(&jl) };
    let common = Common { list, records, origins, ends, faces: RefCell::new(BTreeMap::new()) };

    let mut hosts = vec![];
    for (source_id, source_name, tv) in found {
        let table = table::parse(&tv).map_err(|e| invalid("source", format!("{source_name}: {e}")))?;
        let link_occ = match params["occurrence"].as_u64() {
            Some(o) => o,
            None => host::first_occurrence(&common.list, source_id).ok_or_else(|| invalid("source", format!("{source_name} is not placed")))?,
        };
        let (link_world, _) = host::world(&common.list, link_occ).ok_or_else(|| invalid("occurrence", format!("occurrence {link_occ} is not in the design")))?;
        let prefix = host::link_feature_prefix(&timeline, &source_name);
        let mut resolved = BTreeMap::new();
        for c in table.connectors.iter().filter(|c| !c.retired) {
            let body = c.marker_body.clone().unwrap_or_else(|| c.name.clone());
            let r = (|| -> Result<(Resolved, Vec<u64>), String> {
                let (hbody, occ) = host::find_marker(&common.list, link_occ, &body).ok_or_else(|| format!("marker body `{body}` is not in the linked source"))?;
                let (_, path) = host::world(&common.list, occ).ok_or("marker placement not found")?;
                let f = faces_of(&common, &hbody).map_err(|e| format!("model.faces `{hbody}`: {e:?}"))?;
                let res = marker::resolve_rule(&c.rule, &marker::faces(&f), &marker::frame(&c.nominal, &link_world))?;
                if let Some(p) = &prefix {
                    if !res.top_face.starts_with(p.as_str()) {
                        return Err(format!("`{hbody}` answered with faces of another link ({}): place the source once or name `occurrence`", res.top_face));
                    }
                }
                Ok((res, path))
            })();
            resolved.insert(c.id.clone(), r);
        }
        let record = common.records.of(&source_name);
        hosts.push(Host { source_id, source_name, table, link_occ, record, resolved });
    }
    Ok((common, hosts))
}

/// The joint ends that use the origin the plugin made for connector `id`.
fn users<'a>(c: &'a Common, h: &Host, id: &str, rec: &OriginRecord) -> Vec<&'a JointEnd> {
    let (at, occ) = match h.resolved.get(id) {
        Some(Ok((r, path))) if same_faces(rec, r) => (r.frame, path.last().copied()),
        Some(Ok((_, path))) => (rec.frame, path.last().copied()),
        _ => (rec.frame, None),
    };
    host::ends_using(&c.ends, rec, &at, occ)
}

fn same_faces(rec: &OriginRecord, r: &Resolved) -> bool {
    rec.top_face == r.top_face && rec.x_face == r.x_face && (!rec.is_hole() || rec.rim_face == r.rim_face)
}

fn record_of(h: &Host, id: &str, name: &str, r: &Resolved) -> OriginRecord {
    let rule = h.table.connectors.iter().find(|c| c.id == id).map(|c| c.rule.clone()).unwrap_or_default();
    OriginRecord { name: name.to_string(), rim_face: r.rim_face.clone(), top_face: r.top_face.clone(), x_face: r.x_face.clone(), frame: r.frame, rule }
}

/// The plan's inputs. `probed`: frames read for origins the plugin did not make (sync only).
fn plan_for(c: &Common, h: &Host, probed: &BTreeMap<String, Frame>) -> Plan {
    let want: BTreeMap<String, Option<Frame>> = h.table.connectors.iter().map(|k| (k.id.clone(), h.resolved.get(&k.id).and_then(|r| r.as_ref().ok()).map(|r| r.0.frame))).collect();
    // origins another source's record holds are not this source's to adopt or report
    let theirs: BTreeSet<&str> = c.records.by_source.iter().filter(|(k, _)| **k != h.source_name).flat_map(|(_, r)| r.origins.values().map(|e| e.name.as_str())).collect();
    let mut origins = vec![];
    for name in c.origins.iter().filter(|n| !theirs.contains(n.as_str())) {
        let mine = h.record.origins.iter().find(|(_, e)| &e.name == name);
        let (frame, joints) = match mine {
            Some((id, rec)) => {
                let joints = users(c, h, id, rec).iter().map(|e| e.joint.clone()).collect();
                let f = match h.resolved.get(id) {
                    Some(Ok((r, _))) if same_faces(rec, r) => Some(r.frame),
                    Some(Ok(_)) => None,
                    _ => Some(rec.frame),
                };
                (f, joints)
            }
            None => (probed.get(name).copied(), vec![]),
        };
        origins.push(HostOrigin { name: name.clone(), frame, joints });
    }
    let record = HostRecord { source_rev: h.record.source_rev, managed: h.record.managed() };
    sync::plan(&h.table, &want, &origins, &record)
}

/// The import list for this run: the entry's `import` input, else the host's recorded list.
fn imports(h: &Host, params: &Value) -> BTreeSet<String> {
    params::parse_imports(params["import"].as_str().unwrap_or("")).unwrap_or_else(|| h.record.imports.clone())
}

fn param_plan(h: &Host, imports: &BTreeSet<String>, user: &RefCell<Option<Value>>) -> Result<ParamPlan, PluginError> {
    // nothing imported and nothing added before: no need to read the host's parameters
    if imports.is_empty() && h.record.parameters.is_empty() {
        return Ok(params::plan(&h.table.parameters, &[], &h.record.parameters, imports));
    }
    if user.borrow().is_none() {
        *user.borrow_mut() = Some(run("parameters.list", &json!({"filter": "user"}))?);
    }
    Ok(params::plan(&h.table.parameters, &host::user_params(user.borrow().as_ref().unwrap()), &h.record.parameters, imports))
}

fn dev_json(d: &Option<crate::frame::Deviation>) -> Value {
    match d {
        Some(d) => json!({"origin_mm": d.origin_mm, "direction": d.direction}),
        None => json!(null),
    }
}

/// One source's part of the report.
fn report_one(c: &Common, h: &Host, p: &Plan, pp: &ParamPlan, imports: &BTreeSet<String>, done: Value) -> Value {
    let src = &h.source_name;
    let actions: Vec<Value> = p
        .actions
        .iter()
        .map(|a| match a {
            Action::Create { id, name, .. } => json!({"source": src, "do": "create", "id": id, "name": name}),
            Action::Rename { id, from, to, joints } => json!({"source": src, "do": "rename", "id": id, "from": from, "to": to, "joints": joints}),
            Action::Repoint { id, name, deviation, joints, .. } => json!({"source": src, "do": "repoint", "id": id, "name": name, "off_by": dev_json(deviation), "joints": joints}),
            Action::Adopt { id, name } => json!({"source": src, "do": "adopt", "id": id, "name": name}),
        })
        .collect();
    let issues: Vec<Value> = p
        .issues
        .iter()
        .map(|i| match i {
            Issue::Removed { id, name, joints, retired } => json!({"source": src, "issue": if *retired {"retired"} else {"removed"}, "id": id, "name": name, "joints": joints, "note": "origin kept; delete it yourself once no joint needs it"}),
            Issue::Conflict { id, name, deviation } => json!({"source": src, "issue": "conflict", "id": id, "name": name, "off_by": dev_json(deviation), "note": "an origin of this name that the plugin did not make; left alone"}),
            Issue::Unverified { id, name } => json!({"source": src, "issue": "unverified", "id": id, "name": name, "note": "an origin the plugin did not make; check cannot read its frame. Sync reads it and adopts it if it matches, else leaves it alone"}),
            Issue::MarkerMissing { id, name } => json!({"source": src, "issue": "marker", "id": id, "name": name, "why": h.resolved.get(id).and_then(|r| r.as_ref().err()).cloned().unwrap_or_default()}),
            Issue::NominalDrift { id, name, deviation } => json!({"source": src, "issue": "nominal_drift", "id": id, "name": name, "off_by": dev_json(&Some(*deviation)), "note": "the marker and the table's nominal frame disagree: run publish in the source"}),
        })
        .collect();
    // origins the plugin made that followed their marker (no action needed: the origin and its joints moved with it)
    let followed: Vec<Value> = h
        .record
        .origins
        .iter()
        .filter_map(|(id, rec)| match h.resolved.get(id) {
            Some(Ok((r, _))) if same_faces(rec, r) && !rec.frame.deviation(&r.frame).within(TOL) => {
                let d = rec.frame.deviation(&r.frame);
                Some(json!({"source": src, "id": id, "name": rec.name, "moved_mm": d.origin_mm, "turned": d.direction, "joints": users(c, h, id, rec).iter().map(|e| e.joint.clone()).collect::<Vec<_>>()}))
            }
            _ => None,
        })
        .collect();
    let params = json!({
        "actions": pp.actions.iter().map(|a| match a {
            ParamAction::Add { name, expression, .. } => json!({"source": src, "do": "add", "name": name, "expression": expression}),
            ParamAction::Set { name, from, to, expression } => json!({"source": src, "do": "set", "name": name, "from": from, "to": to, "expression": expression, "issue": "mismatch"}),
            ParamAction::Adopt { name } => json!({"source": src, "do": "adopt", "name": name}),
        }).collect::<Vec<_>>(),
        "issues": pp.issues.iter().map(|i| match i {
            ParamIssue::Conflict { name, host, source } => json!({"source": src, "issue": "conflict", "name": name, "host": host, "source_value": source, "note": "a parameter of this name that the plugin did not add; left alone"}),
            ParamIssue::Removed { name } => json!({"source": src, "issue": "removed", "name": name, "note": "added by the plugin, now not shared by the source or not imported by this host; kept"}),
            ParamIssue::NotShared { name } => json!({"source": src, "issue": "not_shared", "name": name, "note": "this host imports it, and the source does not share it"}),
        }).collect::<Vec<_>>(),
        "unchanged": pp.unchanged,
        "imports": imports,
        "available": pp.available,
    });
    let in_sync = p.in_sync() && followed.is_empty() && pp.in_sync() && h.record.source_rev == h.table.rev;
    json!({"in_sync": in_sync, "source": {"component": h.source_name, "id": h.source_id, "occurrence": h.link_occ, "design": h.table.design, "rev": h.table.rev, "host_synced_rev": h.record.source_rev},
           "actions": actions, "issues": issues, "followed": followed, "unchanged": p.unchanged, "parameters": params, "done": done})
}

/// The whole report: every source's part, and their union at the top (`in_sync`,
/// `actions`, `issues`, `followed`, `parameters.actions/issues`).
fn report(mode: &str, parts: Vec<Value>) -> Value {
    let cat = |k: &str| -> Vec<Value> { parts.iter().flat_map(|p| p[k].as_array().cloned().unwrap_or_default()).collect() };
    let pcat = |k: &str| -> Vec<Value> { parts.iter().flat_map(|p| p["parameters"][k].as_array().cloned().unwrap_or_default()).collect() };
    let in_sync = parts.iter().all(|p| p["in_sync"].as_bool() == Some(true));
    let mut out = json!({"mode": mode, "in_sync": in_sync, "actions": cat("actions"), "issues": cat("issues"), "followed": cat("followed"),
                         "unchanged": cat("unchanged"), "parameters": {"actions": pcat("actions"), "issues": pcat("issues")}});
    if parts.len() == 1 {
        // one source: its fields at the top level too
        out["source"] = parts[0]["source"].clone();
        out["parameters"] = parts[0]["parameters"].clone();
        out["done"] = parts[0]["done"].clone();
    }
    out["sources"] = json!(parts);
    out
}

/// A second top-level placement to hang a probe joint on (as-built: nothing moves).
fn probe_partner(c: &Common, h: &Host) -> Option<u64> {
    let top = host::world(&c.list, h.link_occ)?.1.first().copied()?;
    c.list["components"].as_array()?.iter().flat_map(|k| k["occurrences"].as_array().cloned().unwrap_or_default()).find_map(|o| {
        let id = o["id"].as_u64()?;
        (id != top && o["parent"].as_u64().is_none_or(|p| p == 0)).then_some(id)
    })
}

/// Read an origin's frame: an as-built rigid joint at it, read, deleted again.
fn probe(c: &Common, h: &Host, partner: u64, origin: &str) -> Result<Frame, PluginError> {
    let top = host::world(&c.list, h.link_occ).map(|w| w.1[0]).unwrap_or(h.link_occ);
    run("joint.as_built", &json!({"type": "rigid", "a": top, "b": partner, "at": origin, "name": PROBE, "quiet": true}))?;
    let r = run("joint.inspect", &json!({"joint": PROBE}))?;
    run("joint.delete", &json!({"joint": PROBE}))?;
    host::frame_from(&r["joints"][0]["a"]["frame"]).ok_or_else(|| invalid("probe", format!("no frame read for `{origin}`")))
}

fn create(name: &str, r: &Resolved, path: &[u64]) -> Result<(), PluginError> {
    // the same call for both rules: x is the pin end face (its normal) or another bore (the way to its axis)
    run("joint.origin", &json!({"name": name, "path": path, "circle": r.rim_face, "end": r.top_face, "x": r.x_face}))?;
    Ok(())
}

fn check(params: &Value) -> Result<Value, PluginError> {
    let (c, hosts) = read(params, false)?;
    let user = RefCell::new(None);
    let mut parts = vec![];
    for h in &hosts {
        let p = plan_for(&c, h, &BTreeMap::new());
        let im = imports(h, params);
        let pp = param_plan(h, &im, &user)?;
        parts.push(report_one(&c, h, &p, &pp, &im, json!(null)));
    }
    Ok(report("check", parts))
}

fn apply(params: &Value) -> Result<Value, PluginError> {
    let (c, hosts) = read(params, true)?;
    let user = RefCell::new(None);
    let mut records = c.records.clone();
    let mut parts = vec![];
    for h in &hosts {
        parts.push(apply_one(&c, h, params, &user, &mut records)?);
    }
    run("document.metadata.set", &json!({"key": HOST_KEY, "value": records.to_json()}))?;
    Ok(report("sync", parts))
}

fn apply_one(c: &Common, h: &Host, params: &Value, user: &RefCell<Option<Value>>, records: &mut Records) -> Result<Value, PluginError> {
    let partner = probe_partner(c, h);
    // frames of same-named origins the plugin did not make, so the plan can adopt or refuse them
    let theirs: BTreeSet<String> = c.records.by_source.iter().filter(|(k, _)| **k != h.source_name).flat_map(|(_, r)| r.origins.values().map(|e| e.name.clone())).collect();
    let mut probed = BTreeMap::new();
    if let Some(b) = partner {
        for k in h.table.connectors.iter().filter(|k| !k.retired) {
            let n = &k.name;
            if c.origins.contains(n) && !theirs.contains(n) && !h.record.origins.values().any(|e| &e.name == n) {
                probed.insert(n.clone(), probe(c, h, b, n)?);
            }
        }
    }
    let p = plan_for(c, h, &probed);
    let im = imports(h, params);
    let pp = param_plan(h, &im, user)?;
    let res = |id: &str| -> Result<(Resolved, Vec<u64>), PluginError> {
        h.resolved.get(id).cloned().unwrap_or_else(|| Err("not resolved".into())).map_err(|e| invalid("source", format!("{}: {id}: {e}", h.source_name)))
    };
    let mut log = vec![];
    let mut made: Vec<(String, Frame)> = vec![];
    let mut rec = h.record.clone();
    for a in &p.actions {
        match a {
            Action::Create { id, name, .. } => {
                let (r, path) = res(id)?;
                create(name, &r, &path)?;
                made.push((name.clone(), r.frame));
                rec.origins.insert(id.clone(), record_of(h, id, name, &r));
                log.push(json!({"created": name}));
            }
            Action::Rename { id, from, to, joints } => {
                // the joints keep their own copy of the faces, so they are not touched
                let (r, path) = res(id)?;
                create(to, &r, &path)?;
                run("joint.delete", &json!({"origin": from}))?;
                made.push((to.clone(), r.frame));
                rec.origins.insert(id.clone(), record_of(h, id, to, &r));
                log.push(json!({"renamed": from, "to": to, "joints_unchanged": joints}));
            }
            Action::Repoint { id, name, .. } => {
                let (r, path) = res(id)?;
                let users: Vec<JointEnd> = match h.record.origins.get(id) {
                    Some(old) => users(c, h, id, old).into_iter().cloned().collect(),
                    None => vec![],
                };
                run("joint.delete", &json!({"origin": name}))?;
                create(name, &r, &path)?;
                for u in &users {
                    let mut e = serde_json::Map::new();
                    e.insert("joint".into(), json!(u.joint));
                    e.insert(u.side.into(), json!(name));
                    run("joint.edit", &Value::Object(e))?;
                }
                made.push((name.clone(), r.frame));
                rec.origins.insert(id.clone(), record_of(h, id, name, &r));
                log.push(json!({"repointed": name, "joints_reattached": users.iter().map(|u| json!({"joint": u.joint, "side": u.side})).collect::<Vec<_>>()}));
            }
            Action::Adopt { id, name } => {
                let (r, _) = res(id)?;
                rec.origins.insert(id.clone(), record_of(h, id, name, &r));
                log.push(json!({"adopted": name}));
            }
        }
    }
    // origins that followed their marker: the record takes the new frame
    for (id, e) in rec.origins.iter_mut() {
        if let Some(Ok((r, _))) = h.resolved.get(id) {
            if same_faces(e, r) {
                e.frame = r.frame;
            }
        }
    }
    // check what was made against the plan, exactly
    let mut verified = vec![];
    match partner {
        Some(b) => {
            for (name, want) in &made {
                let got = probe(c, h, b, name)?;
                let d = got.deviation(want);
                if !d.within(TOL) {
                    return Err(invalid("source", format!("origin `{name}` came out {:.3e} mm / {:.3e} off the marker frame: nothing was changed", d.origin_mm, d.direction)));
                }
                verified.push(json!({"origin": name, "off_mm": d.origin_mm, "turned": d.direction}));
            }
        }
        None => log.push(json!({"note": "no second top-level placement to read frames with: origins not verified"})),
    }
    // shared parameters
    for a in &pp.actions {
        match a {
            ParamAction::Add { name, expression, comment } => {
                run("parameters.add", &json!({"name": name, "expression": expression, "comment": comment}))?;
            }
            ParamAction::Set { name, expression, .. } => {
                run("parameters.change", &json!({"name": name, "expression": expression}))?;
            }
            ParamAction::Adopt { .. } => {}
        }
    }
    rec.parameters = pp.managed.clone();
    rec.imports = im.clone();
    rec.source_component = h.source_name.clone();
    rec.source_design = h.table.design.clone();
    rec.source_rev = h.table.rev;
    let out = report_one(c, h, &p, &pp, &im, json!({"log": log, "verified": verified}));
    records.by_source.insert(h.source_name.clone(), rec);
    Ok(out)
}

/// In the source design: refresh the table's nominal frames from the markers and the shared
/// parameters' values from the design's parameters; a change raises `rev`.
fn publish(params: &Value) -> Result<Value, PluginError> {
    let meta = run("document.inspect", &json!({"timeline": false, "bodies": false, "sketches": false, "measure": false}))?;
    let mut raw = meta["metadata"].get(META_KEY).cloned().ok_or_else(|| invalid("design", format!("this design has no `{META_KEY}` table; publish runs in the source")))?;
    let t = table::parse(&json!({META_KEY: raw.clone()})).map_err(|e| invalid("design", e))?;
    let list = run("component.list", &json!({}))?;
    let mut changes = vec![];
    let mut faces: BTreeMap<String, Value> = BTreeMap::new();
    let rows = raw["connectors"].as_array_mut().ok_or_else(|| invalid("design", "table has no connectors"))?;
    for (row, c) in rows.iter_mut().zip(&t.connectors) {
        if c.retired {
            continue;
        }
        let body = c.marker_body.clone().unwrap_or_else(|| c.name.clone());
        if !host::has_body(&list, &body) {
            return Err(invalid("design", format!("marker body `{body}` of `{}` is not in this design", c.name)));
        }
        if !faces.contains_key(&body) {
            faces.insert(body.clone(), run("model.faces", &json!({"body": body}))?);
        }
        let r = marker::resolve_rule(&c.rule, &marker::faces(&faces[&body]), &c.nominal).map_err(|e| invalid("design", format!("{}: {e}", c.name)))?;
        let d = c.nominal.deviation(&r.frame);
        if d.origin_mm > 1e-12 || d.direction > 1e-12 {
            changes.push(json!({"connector": c.name, "moved_mm": d.origin_mm, "turned": d.direction}));
            row["nominal"] = host::frame_json(&r.frame);
        }
        if row.pointer("/attach/rule").is_none() {
            if let Some(a) = row["attach"].as_object_mut() {
                a.insert("rule".into(), json!(marker::RULE_DISC_TOP_PIN_X));
            }
        }
    }
    // shared parameters: the given names, else the ones the table already shares
    let names: Vec<String> = match params["parameters"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.split(|c: char| c == ',' || c.is_whitespace()).filter(|x| !x.is_empty()).map(String::from).collect(),
        None => t.parameters.iter().map(|p| p.name.clone()).collect(),
    };
    let pl = run("parameters.list", &json!({"filter": "user"}))?;
    let mut shared = vec![];
    for n in &names {
        let p = pl["parameters"].as_array().into_iter().flatten().find(|p| p["name"].as_str() == Some(n.as_str())).ok_or_else(|| invalid("parameters", format!("`{n}` is not a user parameter of this design")))?;
        let unit = match p["unit"].as_str().unwrap_or("") {
            "mm" => "mm",
            "deg" | "°" => "deg",
            "" => "",
            u => return Err(invalid("parameters", format!("`{n}` has unit `{u}`: shared parameters are mm, deg or unitless"))),
        };
        let value = p["value"].as_f64().ok_or_else(|| invalid("parameters", format!("`{n}` has no value")))?;
        let old = t.parameters.iter().find(|q| &q.name == n);
        if old.is_none_or(|q| (q.value - value).abs() > params::PARAM_TOL || q.unit != unit) {
            changes.push(json!({"parameter": n, "from": old.map(|q| q.value), "to": value}));
        }
        shared.push(json!({"name": n, "value": value, "unit": unit, "expression": p["expression"], "comment": p["comment"]}));
    }
    if t.parameters.iter().any(|q| !names.contains(&q.name)) {
        changes.push(json!({"parameters_dropped": t.parameters.iter().filter(|q| !names.contains(&q.name)).map(|q| q.name.clone()).collect::<Vec<_>>()}));
    }
    raw["parameters"] = json!(shared);
    let rev = t.rev + if changes.is_empty() { 0 } else { 1 };
    if !changes.is_empty() {
        raw["rev"] = json!(rev);
        if let Some(d) = params["date"].as_str().filter(|d| !d.is_empty()) {
            raw["date"] = json!(d);
        }
        table::parse(&json!({META_KEY: raw.clone()})).map_err(|e| invalid("design", format!("the refreshed table does not read back: {e}")))?;
        run("document.metadata.set", &json!({"key": META_KEY, "value": raw}))?;
    }
    Ok(json!({"mode": "publish", "rev": rev, "changed": !changes.is_empty(), "changes": changes}))
}

impl Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        let params: Value = if params.trim().is_empty() { json!({}) } else { serde_json::from_str(&params).map_err(|e| invalid("params", e))? };
        match entry.as_str() {
            "check" => Ok(check(&params)?.to_string()),
            "sync" => Ok(apply(&params)?.to_string()),
            "publish" => Ok(publish(&params)?.to_string()),
            _ => Err(invalid("entry", format!("no entry `{entry}`"))),
        }
    }
}

export!(Plugin);
