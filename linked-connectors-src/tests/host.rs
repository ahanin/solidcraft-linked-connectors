//! The host layer's pure parts, on replies captured from a host that links the demo
//! frame (e2e/run_e2e.py --fixtures), and the shared-parameter plan.

use linked_connectors_src::frame::{Frame, TOL};
use linked_connectors_src::host::{self, OriginRecord, Record};
use linked_connectors_src::marker::{self, Kind};
use linked_connectors_src::params::{self, HostParam, ParamAction, ParamIssue};
use linked_connectors_src::table::{self, SharedParam, META_KEY};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn fx() -> Value {
    serde_json::from_str(include_str!("fixtures/demo_frame_host.json")).unwrap()
}

fn dev(a: &Frame, b: &Frame) -> (f64, f64) {
    let d = a.deviation(b);
    (d.origin_mm, d.direction)
}

#[test]
fn every_marker_resolves_to_its_table_frame() {
    let f = fx();
    let t = table::parse(&f["table"]).unwrap();
    assert_eq!(t.rev, 2);
    let (world, _) = host::world(&f["component_list"], 2).unwrap();
    let mut worst = (0.0f64, 0.0f64);
    for c in &t.connectors {
        let faces = marker::faces(&f["model_faces"][&c.name]);
        let r = marker::resolve(&faces, &marker::frame(&c.nominal, &world)).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        let (o, d) = dev(&r.frame, &c.nominal);
        worst = (worst.0.max(o), worst.1.max(d));
        assert!(r.top_face.starts_with("F3:link:") && r.x_face.starts_with("F3:link:"), "{}", c.name);
        assert!((r.radius - 3.0).abs() < 1e-9);
    }
    // the table stores its nominal frames to 6–9 decimals
    assert!(worst.0 < 1e-6 && worst.1 < 1e-6, "{worst:?}");
}

#[test]
fn resolves_exactly_where_the_existing_joint_sits() {
    // the joint was made on EYE_UPPER_L (circle pick, x on the pin end face): its frame
    // is SolidCraft's own resolution of that origin
    let f = fx();
    let t = table::parse(&f["table"]).unwrap();
    let c = t.connectors.iter().find(|c| c.name == "EYE_UPPER_L").unwrap();
    let r = marker::resolve(&marker::faces(&f["model_faces"][&c.name]), &c.nominal).unwrap();
    let j = f["joint_inspect"]["joints"].as_array().unwrap().iter().find(|j| j["name"] == "A on EYE_UPPER_L").unwrap();
    let a = host::frame_from(&j["a"]["frame"]).unwrap();
    let (o, d) = dev(&r.frame, &a);
    assert!(o <= TOL && d <= TOL, "{o:e} {d:e}");
    // and the faces are the ones the joint keeps
    assert_eq!(j["a"]["snap"]["end"], json!(r.top_face));
    assert_eq!(j["a"]["snap"]["x"]["face"], json!(r.x_face));
}

#[test]
fn a_marker_that_turned_too_far_or_lost_its_pin_is_refused() {
    let f = fx();
    let t = table::parse(&f["table"]).unwrap();
    let c = &t.connectors[0];
    let faces = marker::faces(&f["model_faces"][&c.name]);
    // nominal z turned by 10 degrees: no top face is found
    let (s, co) = (10f64.to_radians().sin(), 10f64.to_radians().cos());
    let turned = Frame { z: [c.nominal.z[0] * co, s, 0.0], ..c.nominal };
    assert!(marker::resolve(&faces, &turned).unwrap_err().contains("nominal z"));
    let no_pin: Vec<_> = faces.iter().filter(|x| !matches!(x.kind, Kind::Plane { normal, .. } if normal[1] > 0.9)).cloned().collect();
    assert!(marker::resolve(&no_pin, &c.nominal).unwrap_err().contains("pin"));
}

#[test]
fn placements_compose_and_move_the_nominal_frame() {
    let m = marker::placement(&json!([[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 0.0, 0.0, 1.0]])).unwrap();
    let f = Frame { origin: [1.0, 0.0, 0.0], z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0] };
    let g = marker::frame(&f, &m);
    assert_eq!(g.origin, [10.0, 1.0, 0.0]);
    assert_eq!(g.x, [0.0, 1.0, 0.0]);
    let mm = marker::then(&m, &m);
    assert_eq!(marker::point([1.0, 0.0, 0.0], &mm), [9.0, 10.0, 0.0]);
}

#[test]
fn finds_the_source_marker_not_the_copy_inside_another_link() {
    let f = fx();
    let l = &f["component_list"];
    // the assembly holds the markers twice: in the frame's link (occurrence 2) and inside the arm assembly's (7)
    assert_eq!(host::find_marker(l, 2, "EYE_UPPER_L"), Some(("EYE_UPPER_L".into(), 5)));
    assert_eq!(host::find_marker(l, 7, "EYE_UPPER_L"), Some(("EYE_UPPER_L (2)".into(), 13)));
    assert_eq!(host::world(l, 5).unwrap().1, vec![2, 5]);
    assert_eq!(host::world(l, 13).unwrap().1, vec![7, 12, 13]);
    assert_eq!(host::link_feature_prefix(&f["document_inspect"], "Frame").as_deref(), Some("F3:"));
    let cands: Vec<u64> = host::candidates(l).into_iter().map(|c| c.0).collect();
    assert!(cands.starts_with(&[1, 6]) && !cands.contains(&9), "{cands:?}");
    assert_eq!(host::first_occurrence(l, 1), Some(2));
}

#[test]
fn joints_are_matched_to_origins_by_faces_and_by_frame() {
    let f = fx();
    let t = table::parse(&f["table"]).unwrap();
    let c = t.connectors.iter().find(|c| c.name == "EYE_UPPER_L").unwrap();
    let r = marker::resolve(&marker::faces(&f["model_faces"][&c.name]), &c.nominal).unwrap();
    let rec = OriginRecord { name: c.name.clone(), rim_face: r.rim_face.clone(), top_face: r.top_face.clone(), x_face: r.x_face.clone(), frame: r.frame, rule: "disc_top_pin_x".into() };
    let by_faces = host::joint_ends(&f["joint_inspect"]);
    let users: Vec<_> = host::ends_using(&by_faces, &rec, &r.frame, Some(5)).iter().map(|e| (e.joint.clone(), e.side)).collect();
    assert_eq!(users, vec![("A on EYE_UPPER_L".to_string(), "a")]);
    let by_frame = host::joint_ends_from_list(&f["joint_list"]);
    let users2: Vec<_> = host::ends_using(&by_frame, &rec, &r.frame, Some(5)).iter().map(|e| (e.joint.clone(), e.side)).collect();
    assert_eq!(users2, users);
    // a marker no joint uses
    let mid = t.connectors.iter().find(|c| c.name == "MID").unwrap();
    let rm = marker::resolve(&marker::faces(&f["model_faces"][&mid.name]), &mid.nominal).unwrap();
    let recm = OriginRecord { name: mid.name.clone(), rim_face: rm.rim_face, top_face: rm.top_face, x_face: rm.x_face, frame: rm.frame, rule: "disc_top_pin_x".into() };
    assert!(host::ends_using(&by_faces, &recm, &rm.frame, Some(5)).is_empty());
    assert!(host::ends_using(&by_frame, &recm, &rm.frame, Some(5)).is_empty());
}

#[test]
fn host_record_round_trips() {
    let mut r = Record { source_component: "Frame".into(), source_design: "x.sc".into(), source_rev: 4, ..Default::default() };
    r.imports.insert("link_w".into());
    r.origins.insert("df-001".into(), OriginRecord { name: "A".into(), rim_face: "F3:a#2".into(), top_face: "F3:b".into(), x_face: "F3:c".into(), frame: Frame { origin: [1.0, 2.0, 3.0], z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0] }, rule: "disc_top_pin_x".into() });
    r.parameters.insert("link_w".into());
    let back = Record::parse(Some(&r.to_json()));
    assert_eq!(back, r);
    assert_eq!(Record::parse(None), Record::default());
}

fn sp(name: &str, v: f64) -> SharedParam {
    SharedParam { name: name.into(), value: v, unit: "mm".into(), comment: String::new() }
}
fn hp(name: &str, v: f64) -> HostParam {
    HostParam { name: name.into(), value: v, expression: format!("{v} mm") }
}

#[test]
fn shared_parameters_add_set_adopt_and_flag() {
    let shared = [sp("link_w", 23.0), sp("eye_upper_y", -14.266297), sp("eye_lower_z", -28.628145), sp("eye_upper_z", 28.401855)];
    let host = [hp("link_w", 22.0), hp("eye_lower_z", 0.0), hp("eye_upper_z", 28.401855), hp("old", 1.0)];
    let managed: BTreeSet<String> = ["link_w".to_string(), "old".to_string()].into();
    let all: BTreeSet<String> = shared.iter().map(|s| s.name.clone()).collect();
    let p = params::plan(&shared, &host, &managed, &all);
    assert!(p.actions.contains(&ParamAction::Set { name: "link_w".into(), from: 22.0, to: 23.0, expression: "23 mm".into() }));
    assert!(p.actions.iter().any(|a| matches!(a, ParamAction::Add { name, expression, .. } if name == "eye_upper_y" && expression == "-14.266297 mm")));
    assert!(p.actions.contains(&ParamAction::Adopt { name: "eye_upper_z".into() }));
    assert!(p.issues.contains(&ParamIssue::Conflict { name: "eye_lower_z".into(), host: 0.0, source: -28.628145 }));
    assert!(p.issues.contains(&ParamIssue::Removed { name: "old".into() }));
    assert!(!p.actions.iter().any(|a| matches!(a, ParamAction::Set { name, .. } | ParamAction::Add { name, .. } if name == "eye_lower_z")), "a foreign parameter is never changed");
    assert!(p.managed.contains("eye_upper_y") && p.managed.contains("eye_upper_z") && !p.managed.contains("eye_lower_z"));
    // after the actions, the same plan is in sync apart from the flagged ones
    let host2 = [hp("link_w", 23.0), hp("eye_lower_z", 0.0), hp("eye_upper_z", 28.401855), hp("eye_upper_y", -14.266297), hp("old", 1.0)];
    let p2 = params::plan(&shared, &host2, &p.managed, &all);
    assert!(p2.actions.is_empty(), "{:?}", p2.actions);
    assert_eq!(p2.issues.len(), 2);
    // tolerance 1e-9
    let p3 = params::plan(&[sp("a", 1.0)], &[hp("a", 1.0 + 0.5e-9)], &["a".to_string()].into(), &["a".to_string()].into());
    assert!(p3.in_sync());
}

#[test]
fn table_reads_shared_parameters_and_rules() {
    let mut f = fx()["table"].clone();
    let t = &mut f[META_KEY];
    t["parameters"] = json!([{"name": "link_w", "value": 22.0, "unit": "mm"}, {"name": "n", "value": 3.0, "unit": ""}]);
    let tb = table::parse(&f).unwrap();
    assert_eq!(tb.parameters.len(), 2);
    assert!(tb.connectors.iter().all(|c| c.rule == "disc_top_pin_x"));
    f[META_KEY]["parameters"] = json!([{"name": "link_w", "value": 22.0, "unit": "in"}]);
    assert!(matches!(table::parse(&f), Err(table::TableError::BadParameter(_))));
    f[META_KEY]["parameters"] = json!([{"name": "link_w", "value": 22.0}, {"name": "link_w", "value": 23.0}]);
    assert!(matches!(table::parse(&f), Err(table::TableError::BadParameter(_))));
    f[META_KEY]["parameters"] = json!([]);
    f[META_KEY]["connectors"][0]["attach"]["rule"] = json!("face_centre");
    assert!(matches!(table::parse(&f), Err(table::TableError::BadRule { .. })));
}

#[test]
fn parameter_import_is_opt_in_and_off_by_default() {
    let shared = [sp("link_w", 23.0), sp("eye_upper_y", -14.266297)];
    let none = BTreeSet::new();
    // a new host imports nothing: no add, no flag, nothing to do; the shared names are only listed
    let p = params::plan(&shared, &[], &none, &none);
    assert!(p.actions.is_empty() && p.issues.is_empty() && p.in_sync(), "{p:?}");
    assert_eq!(p.available, vec!["link_w".to_string(), "eye_upper_y".to_string()]);
    // a host parameter of a shared name is not touched or flagged when not imported
    let p = params::plan(&shared, &[hp("link_w", 22.0)], &none, &none);
    assert!(p.in_sync(), "{p:?}");
    // importing one name handles that name only
    let im: BTreeSet<String> = ["link_w".to_string()].into();
    let p = params::plan(&shared, &[], &none, &im);
    assert_eq!(p.actions.len(), 1);
    assert!(matches!(&p.actions[0], ParamAction::Add { name, .. } if name == "link_w"));
    assert_eq!(p.available, vec!["eye_upper_y".to_string()]);
    // dropping it from the list flags the copy the plugin added, and keeps it
    let p = params::plan(&shared, &[hp("link_w", 23.0)], &im, &none);
    assert!(p.actions.is_empty() && p.issues == vec![ParamIssue::Removed { name: "link_w".into() }], "{p:?}");
    // importing a name the source does not share is reported
    let p = params::plan(&shared, &[], &none, &["wall_t".to_string()].into());
    assert_eq!(p.issues, vec![ParamIssue::NotShared { name: "wall_t".into() }]);
    // the entry input
    assert_eq!(params::parse_imports(""), None);
    assert_eq!(params::parse_imports(" none "), Some(BTreeSet::new()));
    assert_eq!(params::parse_imports("link_w, eye_upper_y eye_upper_z"), Some(["link_w", "eye_upper_y", "eye_upper_z"].iter().map(|s| s.to_string()).collect()));
}

#[test]
fn a_body_in_the_root_component_is_found() {
    let l = json!({"components": [{"id": 0, "bodies": ["Plate"], "occurrences": []}]});
    assert!(host::has_body(&l, "Plate") && !host::has_body(&l, "Other"));
    assert!(host::has_body(&fx()["component_list"], "CLAMP"));
}
