//! The `hole_axis` rule on the demo plate and bracket, against origins SolidCraft made on faces picked
//! by hand (e2e/run_e2e.py --fixtures), and the host record with several sources.

use linked_connectors_src::frame::{Frame, TOL};
use linked_connectors_src::host::{self, JointEnd, OriginRecord, Record, Records};
use linked_connectors_src::marker::{self, Face, RULE_HOLE_AXIS};
use linked_connectors_src::table::{self, TableError, META_KEY};
use serde_json::{json, Value};

fn fx() -> Value {
    serde_json::from_str(include_str!("fixtures/demo_plate_faces.json")).unwrap()
}

fn solidcraft_frame(f: &Value) -> Frame {
    host::frame_from(&f["inner_h1"]["frame"]).unwrap()
}

fn turned(f: &Frame, deg: f64, shift: [f64; 3]) -> Frame {
    // turn about the frame's own x by `deg`, move the origin
    let (s, c) = deg.to_radians().sin_cos();
    let y = [f.z[1] * f.x[2] - f.z[2] * f.x[1], f.z[2] * f.x[0] - f.z[0] * f.x[2], f.z[0] * f.x[1] - f.z[1] * f.x[0]];
    let z = [c * f.z[0] + s * y[0], c * f.z[1] + s * y[1], c * f.z[2] + s * y[2]];
    Frame { origin: [f.origin[0] + shift[0], f.origin[1] + shift[1], f.origin[2] + shift[2]], z, x: f.x }
}

#[test]
fn a_hole_resolves_exactly_where_solidcraft_puts_the_origin_and_on_the_same_faces() {
    let f = fx();
    let want = solidcraft_frame(&f);
    let faces = marker::faces(&f["model_faces"]);
    let r = marker::resolve_hole(&faces, &want).unwrap();
    let d = r.frame.deviation(&want);
    assert!(d.within(TOL), "{d:?}");
    assert_eq!(r.rim_face, f["inner_h1"]["circle"].as_str().unwrap());
    assert_eq!(r.top_face, f["inner_h1"]["end"].as_str().unwrap());
    assert_eq!(r.x_face, f["inner_h1"]["x"].as_str().unwrap());
    assert!((r.radius - 3.3).abs() < 1e-9);
}

/// Along z the nominal may be off by less than half the gap to the next parallel face (here the
/// pocket floor 1 mm in): the end face is the nearest one. Further off, sync's read-back refuses.
#[test]
fn a_rough_nominal_still_gives_the_exact_frame() {
    let f = fx();
    let want = solidcraft_frame(&f);
    let faces = marker::faces(&f["model_faces"]);
    for (deg, shift) in [(1.5, [-0.4, 0.5, -0.5]), (-2.0, [0.3, -1.0, 1.0])] {
        let r = marker::resolve_hole(&faces, &turned(&want, deg, shift)).unwrap();
        assert!(r.frame.deviation(&want).within(TOL), "{deg} {shift:?}");
    }
}

#[test]
fn a_nominal_that_misses_the_hole_or_its_face_or_its_x_hole_is_refused() {
    let f = fx();
    let want = solidcraft_frame(&f);
    let faces = marker::faces(&f["model_faces"]);
    // 4 mm across: outside the Ø6.6 bore
    let e = marker::resolve_hole(&faces, &Frame { origin: [want.origin[0], want.origin[1] + 4.0, want.origin[2]], ..want }).unwrap_err();
    assert!(e.contains("no bore holds the nominal origin"), "{e}");
    // 3 mm out of the part along z, off the inner face (outer face points the other way, the pocket floor is 1 mm in)
    let e = marker::resolve_hole(&faces, &Frame { origin: [want.origin[0] - 3.0, want.origin[1], want.origin[2]], ..want }).unwrap_err();
    assert!(e.contains("from the nominal origin"), "{e}");
    // x turned 90° about z: no hole that way within 2.6°
    let y = [want.z[1] * want.x[2] - want.z[2] * want.x[1], want.z[2] * want.x[0] - want.z[0] * want.x[2], want.z[0] * want.x[1] - want.z[1] * want.x[0]];
    let e = marker::resolve_hole(&faces, &Frame { x: y, ..want }).unwrap_err();
    assert!(e.contains("no other bore"), "{e}");
}

#[test]
fn the_table_takes_the_hole_rule_and_still_refuses_an_unknown_one() {
    let row = |rule: &str| json!({META_KEY: {"schema": 1, "rev": 1, "units": "mm", "connectors": [
        {"id": "dp-001", "name": "HOLE_H1", "marker_body": "Demo Plate", "attach": {"rule": rule},
         "nominal": {"origin": [-10.0, 73.0, 276.4], "z": [1.0, 0.0, 0.0], "x": [0.0, 1.0, 0.0]}}]}});
    let t = table::parse(&row(RULE_HOLE_AXIS)).unwrap();
    assert_eq!(t.connectors[0].rule, RULE_HOLE_AXIS);
    assert_eq!(marker::resolve_rule("nope", &[], &t.connectors[0].nominal).unwrap_err(), "attach rule `nope` is not one this plugin knows");
    assert!(matches!(table::parse(&row("nope")), Err(TableError::BadRule { .. })));
}

fn rec(name: &str, rule: &str, rim: &str) -> OriginRecord {
    OriginRecord { name: name.into(), rim_face: rim.into(), top_face: "F9:end#2".into(), x_face: "F9:other".into(), frame: Frame { origin: [0.0; 3], z: [1.0, 0.0, 0.0], x: [0.0, 1.0, 0.0] }, rule: rule.into() }
}

#[test]
fn joints_on_two_holes_of_one_face_are_told_apart_by_the_bore() {
    // both holes sit on the same end face with x towards the same third hole
    let end = |joint: &str, face: &str| JointEnd { joint: joint.into(), side: "a", end: "F9:end#2".into(), x_face: "F9:other".into(), face: face.into(), frame: None, inside: vec![] };
    let ends = [end("J1", "F9:bore1"), end("J2", "F9:bore2")];
    let h1 = rec("H1", RULE_HOLE_AXIS, "F9:bore1");
    let got: Vec<_> = host::ends_using(&ends, &h1, &h1.frame, None).iter().map(|e| e.joint.clone()).collect();
    assert_eq!(got, ["J1"]);
    // a disc marker is matched by its end and x face
    let d = rec("D", "disc_top_pin_x", "F9:bore1");
    assert_eq!(host::ends_using(&ends, &d, &d.frame, None).len(), 2);
}

#[test]
fn the_host_keeps_one_record_per_source() {
    let one = |source: &str, id: &str, o: OriginRecord| Record { source_component: source.into(), source_design: "x.sc".into(), source_rev: 1, origins: [(id.to_string(), o)].into(), ..Default::default() };
    let mut both = Records::default();
    both.by_source.insert("Frame".into(), one("Frame", "df-001", rec("MID", "disc_top_pin_x", "F3:r#2")));
    both.by_source.insert("Plate".into(), one("Plate", "dp-001", rec("HOLE_H1", RULE_HOLE_AXIS, "F9:bore")));
    let j = both.to_json();
    assert_eq!(j["schema"], json!(2));
    let back = Records::parse(Some(&j));
    assert_eq!(back, both);
    assert_eq!(back.of("Plate").origins["dp-001"].rule, RULE_HOLE_AXIS);
    assert_eq!(back.of("Other"), Record::default());
    assert_eq!(Records::parse(None), Records::default());
}

#[test]
fn x_goes_to_the_hole_the_nominal_points_at_not_a_nearer_one_a_few_degrees_off() {
    // H1 -> H2: H5 lies nearer, about 2.3 degrees off that line
    let f = fx();
    let faces = marker::faces(&f["model_faces"]);
    let want = host::frame_from(&f["outer"]["H1"]["frame"]).unwrap();
    let r = marker::resolve_hole(&faces, &want).unwrap();
    assert_eq!(r.x_face, f["outer"]["H1"]["x"].as_str().unwrap());
    let at = |name: &str| faces.iter().find(|x| x.name == name).unwrap().centroid.unwrap();
    assert!((at(&r.x_face)[1] - 105.0).abs() < 1e-6, "{:?}", at(&r.x_face));
}

#[test]
fn on_a_chamfered_face_the_origin_is_made_on_the_cone_and_sits_on_the_face() {
    // SolidCraft needs the cone as the round face there, else it takes the other end of the hole
    let f = fx();
    let faces = marker::faces(&f["model_faces"]);
    for h in ["H1", "H2", "H3"] {
        let o = &f["outer"][h];
        let want = host::frame_from(&o["frame"]).unwrap();
        let r = marker::resolve_hole(&faces, &turned(&want, 1.0, [0.3, 0.5, -0.5])).unwrap();
        assert!(r.frame.deviation(&want).within(TOL), "{h}: {:?}", r.frame.deviation(&want));
        assert_eq!((r.rim_face.as_str(), r.top_face.as_str()), (o["circle"].as_str().unwrap(), o["end"].as_str().unwrap()));
        assert!((r.frame.origin[0] - 6.0).abs() < 1e-9 && r.frame.z[0] > 0.999);
    }
}

// ---- a U bracket: two tabs per flange in one plane, each hole through both flanges on one axis

const K: [&str; 4] = ["SLOT_R", "NUT_R", "SLOT_L", "NUT_L"];

fn bracket() -> (Value, Vec<Face>) {
    let f: Value = serde_json::from_str(include_str!("fixtures/demo_bracket_faces.json")).unwrap();
    let faces = marker::faces(&f["model_faces"]);
    (f, faces)
}

#[test]
fn each_flange_hole_resolves_on_its_own_tab_and_flange() {
    let (f, faces) = bracket();
    for k in K {
        let h = &f["hand"][k];
        let want = host::frame_from(&h["frame"]).unwrap();
        // exact, and 0.1 mm off along z (the plate edge lies 0.5 mm further in) with 1 mm across
        for d in [0.0, 1.0] {
            let n = Frame { origin: [want.origin[0] + 0.1 * d * want.z[0], want.origin[1] + d, want.origin[2]], ..want };
            let r = marker::resolve_hole(&faces, &n).unwrap_or_else(|e| panic!("{k}: {e}"));
            assert!(r.frame.deviation(&want).within(TOL), "{k}: {:?}", r.frame.deviation(&want));
            for (got, key) in [(&r.top_face, "end"), (&r.rim_face, "circle"), (&r.x_face, "x")] {
                assert_eq!(got, h[key].as_str().unwrap(), "{k}: {key}");
            }
        }
    }
}

#[test]
fn coplanar_tabs_that_cannot_be_told_apart_are_refused() {
    let (f, faces) = bracket();
    let n = host::frame_from(&f["hand"]["SLOT_R"]["frame"]).unwrap();
    // without centroids, and with equal ones
    for c in [None, Some([30.0, 20.0, 50.0])] {
        let same: Vec<Face> = faces.iter().cloned().map(|x| Face { centroid: c, ..x }).collect();
        let e = marker::resolve_hole(&same, &n).unwrap_err();
        assert!(e.contains("cannot tell the end face"), "{e}");
    }
}
