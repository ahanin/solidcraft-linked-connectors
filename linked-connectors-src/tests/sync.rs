use linked_connectors_src::frame::{Frame, TOL};
use linked_connectors_src::sync::{plan, Action, HostOrigin, HostRecord, Issue};
use linked_connectors_src::table::{self, TableError, META_KEY};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Twelve connectors, as a source publishes them.
fn demo(rev: u64) -> Value {
    let rows: Vec<Value> = (0..12)
        .map(|i| {
            // rev 2 moves the first seven by 0.78 mm
            let x = 10.0 * i as f64 + if rev == 2 && i < 7 { 0.78 } else { 0.0 };
            json!({"id": format!("df-{i:03}"), "name": format!("POINT_{i}"), "nominal": {"origin": [x, 0.0, 0.0], "z": [1.0, 0.0, 0.0], "x": [0.0, 1.0, 0.0]}})
        })
        .collect();
    json!({META_KEY: {"schema": 1, "rev": rev, "units": "mm", "design": "demo", "connectors": rows}})
}

fn f(o: [f64; 3]) -> Frame {
    Frame { origin: o, z: [1.0, 0.0, 0.0], x: [0.0, 1.0, 0.0] }
}

fn tbl(rows: &[(&str, &str, [f64; 3], bool)]) -> table::Table {
    let c: Vec<Value> = rows
        .iter()
        .map(|(id, n, o, ret)| json!({"id": id, "name": n, "nominal": {"origin": o, "z": [1.0, 0.0, 0.0], "x": [0.0, 1.0, 0.0]}, "retired": ret}))
        .collect();
    table::parse(&json!({META_KEY: {"schema": 1, "rev": 3, "units": "mm", "connectors": c}})).unwrap()
}

fn res(t: &table::Table) -> BTreeMap<String, Option<Frame>> {
    t.connectors.iter().map(|c| (c.id.clone(), Some(c.nominal))).collect()
}

fn ho(name: &str, o: [f64; 3], joints: &[&str]) -> HostOrigin {
    HostOrigin { name: name.into(), frame: Some(f(o)), joints: joints.iter().map(|s| s.to_string()).collect() }
}

fn rec(pairs: &[(&str, &str)]) -> HostRecord {
    HostRecord { source_rev: 1, managed: pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }
}

#[test]
fn reads_a_table() {
    let t = table::parse(&demo(1)).unwrap();
    assert_eq!((t.rev, t.connectors.len()), (1, 12));
    assert_eq!((t.connectors[0].id.as_str(), t.connectors[0].name.as_str()), ("df-000", "POINT_0"));
}

#[test]
fn a_table_under_another_key_is_not_read() {
    assert_eq!(table::parse(&json!({"com.example.other": demo(1)[META_KEY]})), Err(TableError::MissingKey));
}

#[test]
fn table_refuses_duplicates_bad_names_and_schemas() {
    let row = |id: &str, n: &str| json!({"id": id, "name": n, "nominal": {"origin": [0,0,0], "z": [0,0,1], "x": [1,0,0]}});
    let t = |rows: Vec<Value>, schema: u64| json!({META_KEY: {"schema": schema, "rev": 1, "connectors": rows}});
    assert_eq!(table::parse(&t(vec![row("a", "X"), row("a", "Y")], 1)), Err(TableError::DuplicateId("a".into())));
    assert_eq!(table::parse(&t(vec![row("a", "X"), row("b", "X")], 1)), Err(TableError::DuplicateName("X".into())));
    assert_eq!(table::parse(&t(vec![row("a", "b_lower")], 1)), Err(TableError::BadName("b_lower".into())));
    assert_eq!(table::parse(&t(vec![row("a", "X")], 2)), Err(TableError::Schema(2)));
    let skew = json!({META_KEY: {"schema": 1, "connectors": [{"id": "a", "name": "X", "nominal": {"origin": [0,0,0], "z": [0,0,1], "x": [0,0.5,0.866]}}]}});
    assert_eq!(table::parse(&skew), Err(TableError::BadFrame("a".into())));
}

#[test]
fn empty_host_creates_every_connector_and_records_it() {
    let t = table::parse(&demo(1)).unwrap();
    let p = plan(&t, &res(&t), &[], &HostRecord::default());
    assert_eq!(p.actions.len(), 12);
    assert!(p.actions.iter().all(|a| matches!(a, Action::Create { .. })));
    assert!(p.issues.is_empty());
    assert_eq!(p.record.managed.len(), 12);
    assert_eq!(p.record.source_rev, 1);
    // the second run, with the origins in place, is in sync
    let host: Vec<HostOrigin> = t.connectors.iter().map(|c| HostOrigin { name: c.name.clone(), frame: Some(c.nominal), joints: vec![] }).collect();
    let p2 = plan(&t, &res(&t), &host, &p.record);
    assert!(p2.in_sync(), "{p2:?}");
    assert_eq!(p2.unchanged.len(), 12);
}

#[test]
fn moved_marker_repoints_with_its_joints() {
    let t = tbl(&[("c1", "MP1", [0.0, 0.0, 0.0], false)]);
    let host = [ho("MP1", [0.0, 1.0, -1.0], &["Part on MP1"])];
    let p = plan(&t, &res(&t), &host, &rec(&[("c1", "MP1")]));
    match &p.actions[..] {
        [Action::Repoint { name, joints, deviation, .. }] => {
            assert_eq!(name, "MP1");
            assert_eq!(joints, &vec!["Part on MP1".to_string()]);
            assert!((deviation.unwrap().origin_mm - 2f64.sqrt()).abs() < 1e-12);
        }
        a => panic!("{a:?}"),
    }
}

#[test]
fn tolerance_is_1e_9() {
    let t = tbl(&[("c1", "MP1", [0.0; 3], false)]);
    let r = rec(&[("c1", "MP1")]);
    assert!(plan(&t, &res(&t), &[ho("MP1", [0.5 * TOL, 0.0, 0.0], &[])], &r).in_sync());
    assert!(!plan(&t, &res(&t), &[ho("MP1", [3.0 * TOL, 0.0, 0.0], &[])], &r).in_sync());
}

#[test]
fn renamed_connector_renames_its_origin_by_id() {
    let t = tbl(&[("c1", "FRAME_EYE_UPPER", [0.0; 3], false)]);
    let host = [ho("MP1", [0.0; 3], &["J1", "J2"])];
    let p = plan(&t, &res(&t), &host, &rec(&[("c1", "MP1")]));
    assert_eq!(p.actions, vec![Action::Rename { id: "c1".into(), from: "MP1".into(), to: "FRAME_EYE_UPPER".into(), joints: vec!["J1".into(), "J2".into()] }]);
    assert_eq!(p.record.managed["c1"], "FRAME_EYE_UPPER");
}

#[test]
fn an_origin_that_left_its_faces_is_repointed() {
    let t = tbl(&[("c1", "MID", [0.0; 3], false)]);
    let host = [HostOrigin { name: "MID".into(), frame: None, joints: vec!["J".into()] }];
    let p = plan(&t, &res(&t), &host, &rec(&[("c1", "MID")]));
    assert!(matches!(&p.actions[..], [Action::Repoint { deviation: None, .. }]), "{:?}", p.actions);
}

#[test]
fn a_foreign_origin_whose_frame_was_not_read_is_unverified() {
    let t = tbl(&[("c1", "MID", [0.0; 3], false)]);
    let host = [HostOrigin { name: "MID".into(), frame: None, joints: vec![] }];
    let p = plan(&t, &res(&t), &host, &HostRecord::default());
    assert!(p.actions.is_empty() && matches!(&p.issues[..], [Issue::Unverified { .. }]), "{p:?}");
}

#[test]
fn removed_or_retired_connectors_are_flagged_never_deleted() {
    let t = tbl(&[("c1", "MP1", [0.0; 3], false), ("c2", "MP2", [0.0, 0.0, -64.0], true)]);
    let host = [ho("MP1", [0.0; 3], &[]), ho("MP2", [0.0, 0.0, -64.0], &["Lower"]), ho("OLD", [9.0; 3], &["J9"])];
    let p = plan(&t, &res(&t), &host, &rec(&[("c1", "MP1"), ("c2", "MP2"), ("c9", "OLD")]));
    assert!(p.actions.is_empty(), "nothing may be deleted or changed: {:?}", p.actions);
    assert!(p.issues.contains(&Issue::Removed { id: "c2".into(), name: "MP2".into(), joints: vec!["Lower".into()], retired: true }));
    assert!(p.issues.contains(&Issue::Removed { id: "c9".into(), name: "OLD".into(), joints: vec!["J9".into()], retired: false }));
    assert_eq!(p.record.managed.len(), 3, "the record keeps flagged entries");
    assert!(!p.in_sync());
}

#[test]
fn foreign_origin_of_the_same_name_is_adopted_or_left_alone() {
    let t = tbl(&[("c1", "MP1", [0.0; 3], false)]);
    let same = plan(&t, &res(&t), &[ho("MP1", [0.0; 3], &[])], &HostRecord::default());
    assert_eq!(same.actions, vec![Action::Adopt { id: "c1".into(), name: "MP1".into() }]);
    let other = plan(&t, &res(&t), &[ho("MP1", [5.0, 0.0, 0.0], &[])], &HostRecord::default());
    assert!(other.actions.is_empty());
    assert!(matches!(&other.issues[..], [Issue::Conflict { name, .. }] if name == "MP1"));
    assert!(!other.record.managed.contains_key("c1"));
}

#[test]
fn rename_onto_a_taken_name_is_a_conflict() {
    let t = tbl(&[("c1", "MP2", [0.0; 3], false)]);
    let host = [ho("MP1", [0.0; 3], &[]), ho("MP2", [0.0, 0.0, -64.0], &[])];
    let p = plan(&t, &res(&t), &host, &rec(&[("c1", "MP1")]));
    assert!(p.actions.is_empty());
    assert!(matches!(&p.issues[..], [Issue::Conflict { name, .. }] if name == "MP2"));
}

#[test]
fn deleted_origin_is_made_again() {
    let t = tbl(&[("c1", "MP1", [0.0; 3], false)]);
    let p = plan(&t, &res(&t), &[], &rec(&[("c1", "MP1")]));
    assert!(matches!(&p.actions[..], [Action::Create { name, .. }] if name == "MP1"));
}

#[test]
fn unresolved_marker_and_nominal_drift_are_reported() {
    let t = tbl(&[("c1", "MP1", [0.0; 3], false), ("c2", "MP2", [0.0, 0.0, -64.0], false)]);
    let mut r = res(&t);
    r.insert("c1".into(), None);
    r.insert("c2".into(), Some(f([0.0, 0.0, -63.9])));
    let p = plan(&t, &r, &[], &HostRecord::default());
    assert!(matches!(p.issues[0], Issue::MarkerMissing { .. }));
    assert!(p.issues.iter().any(|i| matches!(i, Issue::NominalDrift { id, .. } if id == "c2")));
    // within the nominal tolerance (the table's origins are stored rounded): no drift
    r.insert("c2".into(), Some(f([0.0, 0.0, -64.004])));
    assert!(!plan(&t, &r, &[], &HostRecord::default()).issues.iter().any(|i| matches!(i, Issue::NominalDrift { .. })));
}

#[test]
fn a_new_revision_repoints_what_moved_and_keeps_the_rest() {
    let (v1, v2) = (table::parse(&demo(1)).unwrap(), table::parse(&demo(2)).unwrap());
    let host: Vec<HostOrigin> = v1.connectors.iter().map(|c| HostOrigin { name: c.name.clone(), frame: Some(c.nominal), joints: vec![format!("J_{}", c.name)] }).collect();
    let record = HostRecord { source_rev: 1, managed: v1.connectors.iter().map(|c| (c.id.clone(), c.name.clone())).collect() };
    let p = plan(&v2, &res(&v2), &host, &record);
    assert!(p.actions.iter().all(|a| matches!(a, Action::Repoint { .. })));
    assert_eq!((p.actions.len(), p.unchanged.len(), p.issues.len(), p.record.source_rev), (7, 5, 0, 2));
}
