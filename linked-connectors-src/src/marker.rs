//! Resolve a connector frame on its marker body from the faces the host reports (`model.faces`).
//!
//! Rule `disc_top_pin_x` (marker bodies):
//! a disc (cylinder) with a pin across its side.
//! - z: the normal of the disc's top planar face, the one that points the way the table's nominal z
//!   points (in host coordinates);
//! - origin: where the disc's axis meets that top face;
//! - x: the normal of the pin's end face (the planar face pointing the way nominal x points),
//!   squared to z.
//!
//! The nominal frame is only used to tell the faces apart, so a marker may move or turn by a few
//! degrees and still resolve. The frame itself comes from the faces, exactly.

use crate::frame::{dot, norm, Frame};
use serde_json::Value;

/// The default attach rule: a marker disc with a pin.
pub const RULE_DISC_TOP_PIN_X: &str = "disc_top_pin_x";
/// A hole in a part: the bore's axis where it meets the planar face along z; x towards the
/// axis of another, parallel hole of the same part.
pub const RULE_HOLE_AXIS: &str = "hole_axis";
/// The rules this version knows.
pub const RULES: [&str; 2] = [RULE_DISC_TOP_PIN_X, RULE_HOLE_AXIS];
/// hole_axis: the end face may lie this far (mm) from the nominal origin along z.
const END_TOL: f64 = 1.0;
/// Normals within this of the nominal direction count as "pointing that way" (cos 2.6°).
const ALIGN: f64 = 0.999;

/// A face as `model.faces` lists it: only what the rule needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub name: String,
    pub kind: Kind,
    /// `model.faces`' centroid (not always on the face). Tells apart faces that lie in one
    /// plane or round one axis, e.g. the two tabs of a bent flange, or the same hole in both
    /// flanges of a symmetric part.
    pub centroid: Option<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Plane { normal: [f64; 3], point: [f64; 3] },
    Cylinder { origin: [f64; 3], axis: [f64; 3], radius: f64 },
    /// A cone (a chamfer or countersink at a hole's rim): `axis` points the way it opens.
    Cone { apex: [f64; 3], axis: [f64; 3], half_angle_deg: f64, centroid: [f64; 3] },
    Other,
}

/// The frame and the faces it was resolved from (the names a host origin and a joint keep):
/// `joint.origin {circle: rim_face, end: top_face, x: x_face}` gives this frame for both rules.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub frame: Frame,
    /// The round face the origin sits at the end of (`joint.origin` circle): the disc, or the bore.
    pub rim_face: String,
    /// The planar face across that end (`joint.origin` end): the disc's top, or the part's face.
    pub top_face: String,
    /// The face x is taken from (`joint.origin` x): the pin end face (its normal), or another
    /// bore (the way to its axis).
    pub x_face: String,
    pub radius: f64,
}

fn v3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    (a.len() == 3).then(|| Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?]))?
}

/// Read `model.faces`' reply.
pub fn faces(reply: &Value) -> Vec<Face> {
    reply["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let name = f["name"].as_str()?.to_string();
            let kind = match f["surface_type"].as_str() {
                Some("plane") => Kind::Plane { normal: v3(&f["plane_normal"])?, point: v3(&f["point"])? },
                Some("cylinder") => {
                    let c = &f["cylinder"];
                    Kind::Cylinder { origin: v3(&c["origin"])?, axis: v3(&c["axis"])?, radius: c["radius"].as_f64()? }
                }
                Some("cone") => {
                    let c = &f["cone"];
                    Kind::Cone { apex: v3(&c["apex"])?, axis: v3(&c["axis"])?, half_angle_deg: c["half_angle_deg"].as_f64()?, centroid: v3(&f["centroid"])? }
                }
                _ => Kind::Other,
            };
            Some(Face { name, kind, centroid: v3(&f["centroid"]) })
        })
        .collect()
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = norm(a);
    [a[0] / n, a[1] / n, a[2] / n]
}

/// Resolve a connector by its rule. `nominal` is the table's frame in host coordinates.
pub fn resolve_rule(rule: &str, faces: &[Face], nominal: &Frame) -> Result<Resolved, String> {
    match rule {
        RULE_DISC_TOP_PIN_X => resolve(faces, nominal),
        RULE_HOLE_AXIS => resolve_hole(faces, nominal),
        r => Err(format!("attach rule `{r}` is not one this plugin knows")),
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Faces this close (mm) along z lie in one plane; radii this close are one radius.
const SAME: f64 = 1e-6;
/// Of faces in one plane, the one whose centroid is nearest the nominal origin is taken
/// only when it is nearer than the next by at least this (mm); closer calls are refused as before.
const NEARER: f64 = 1.0;

/// The distance from p to a face's centroid (infinite without one).
fn to_centroid(f: &Face, p: [f64; 3]) -> f64 {
    f.centroid.map_or(f64::INFINITY, |c| norm(sub(c, p)))
}

/// Distance of point p from the line through o along unit u, and p's foot on it.
fn off_axis(p: [f64; 3], o: [f64; 3], u: [f64; 3]) -> (f64, [f64; 3]) {
    let t = dot(sub(p, o), u);
    let foot = [o[0] + t * u[0], o[1] + t * u[1], o[2] + t * u[2]];
    (norm(sub(p, foot)), foot)
}

/// Rule `hole_axis` (a hole in a part):
/// - the bore: the round face whose axis runs along the nominal z and passes the nominal origin
///   inside its radius (the nearest axis; of coaxial faces the smallest radius, then the one whose
///   centroid lies nearest the nominal origin (the same hole in both flanges), then the first name);
/// - the end: the planar face pointing the way nominal z points that lies nearest the nominal
///   origin, at most END_TOL along z (of faces in one plane, such as the two tabs of a bent flange,
///   the one whose centroid lies nearest the nominal origin, by NEARER at least): either face of the part (the inner face or
///   the outer one). Where a chamfer or countersink cone lies between the bore
///   and that face, the cone is the round face the origin is made on (its rim is on the face). A nominal that is off
///   along z by more than half the gap to the next parallel face picks that face; joint.origin then
///   lands elsewhere and sync's read-back refuses (nothing is changed);
/// - origin: where the bore's axis meets that face; z: its normal;
/// - x: the way to the axis of another bore of the part, parallel to this one: the one whose
///   direction from the origin is nearest the nominal x (within 2.6°; of bores on one line, the
///   nearest). A published nominal points at it exactly.
///
/// As with the disc rule, the nominal frame only tells the faces apart; the frame comes from the faces.
pub fn resolve_hole(faces: &[Face], nominal: &Frame) -> Result<Resolved, String> {
    let nz = unit(nominal.z);
    let nx = unit(nominal.x);
    let o = nominal.origin;
    // bores along z, by their axis' distance from the nominal origin
    let mut bores: Vec<(&Face, [f64; 3], [f64; 3], f64, f64)> = faces
        .iter()
        .filter_map(|f| match f.kind {
            Kind::Cylinder { origin, axis, radius } if dot(unit(axis), nz).abs() > ALIGN => {
                let u = unit(axis);
                Some((f, origin, u, radius, off_axis(o, origin, u).0))
            }
            _ => None,
        })
        .collect();
    bores.sort_by(|a, b| {
        let near = (a.4 - b.4).abs() <= 1e-6;
        (if near { std::cmp::Ordering::Equal } else { a.4.partial_cmp(&b.4).unwrap() })
            // radii equal to SAME are one radius (the kernel gives 2.7500000000000577 and 2.749999999999984
            // for the two ends of one slot cut through both flanges)
            .then(if (a.3 - b.3).abs() <= SAME { std::cmp::Ordering::Equal } else { a.3.partial_cmp(&b.3).unwrap() })
            // of coaxial faces of one radius (the same hole in both flanges), the nearer
            .then(to_centroid(a.0, o).partial_cmp(&to_centroid(b.0, o)).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.0.name.cmp(&b.0.name))
    });
    let Some(&(bore, b_origin, b_axis, radius, d)) = bores.first() else {
        return Err("no round face runs along the nominal z (no hole)".into());
    };
    if d >= radius {
        return Err(format!("no bore holds the nominal origin: the nearest axis ({}) is {d:.3} mm away, radius {radius:.3}", bore.name));
    }
    // the end face
    let mut ends: Vec<(&Face, [f64; 3], f64)> = faces
        .iter()
        .filter_map(|f| match f.kind {
            Kind::Plane { normal, point } if dot(unit(normal), nz) > ALIGN => Some((f, unit(normal), dot(sub(o, point), unit(normal)).abs())),
            _ => None,
        })
        .collect();
    // nearest along z; of faces in one plane (the tabs of a bent flange), the one whose centroid
    // lies nearest the nominal origin
    ends.sort_by(|a, b| {
        (if (a.2 - b.2).abs() <= SAME { std::cmp::Ordering::Equal } else { a.2.partial_cmp(&b.2).unwrap() })
            .then(to_centroid(a.0, o).partial_cmp(&to_centroid(b.0, o)).unwrap_or(std::cmp::Ordering::Equal))
    });
    let (end, z, h) = match ends.as_slice() {
        [] => return Err("no planar face points along the nominal z (no end face for the hole)".into()),
        [one, ..] if one.2 > END_TOL => return Err(format!("the nearest planar face along z ({}) is {:.3} mm from the nominal origin (more than {END_TOL})", one.0.name, one.2)),
        [a, b, ..] if (b.2 - a.2).abs() <= SAME && !(to_centroid(b.0, o) - to_centroid(a.0, o) >= NEARER) => {
            return Err(format!("two planar faces lie at the nominal origin along z ({} and {}) and neither is nearer it: cannot tell the end face", a.0.name, b.0.name))
        }
        [one, ..] => *one,
    };
    let _ = h;
    // origin: the bore's axis meets the end plane
    let Kind::Plane { point: e_pt, .. } = end.kind else { unreachable!() };
    let t = dot(sub(e_pt, b_origin), z) / dot(b_axis, z);
    let origin = [b_origin[0] + t * b_axis[0], b_origin[1] + t * b_axis[1], b_origin[2] + t * b_axis[2]];
    // the round face whose rim lies on the end face: the bore, or a chamfer or countersink cone
    // between them (joint.origin takes another end of the hole if the named end is not across
    // the named round face's rim, so the cone is named when there is one)
    let rim = faces
        .iter()
        .filter_map(|f| match f.kind {
            Kind::Cone { apex, axis, half_angle_deg, centroid } => {
                let u = unit(axis);
                if dot(u, b_axis).abs() <= ALIGN || off_axis(apex, b_origin, b_axis).0 > 1e-6 {
                    return None; // not on this hole's axis
                }
                let t_end = dot(sub(origin, apex), u); // the end face, measured from the apex the way the cone opens
                let t_mid = dot(sub(centroid, apex), u);
                let tan = half_angle_deg.to_radians().tan();
                // where the cone meets the bore: between the apex and the end face, the face between
                // there and the end face, and a whole ring round the axis (a partial cone, such as a
                // tapered pocket wall that shares the axis, has its centroid off it)
                let t_bore = radius / tan;
                let ring = off_axis(centroid, apex, u).0 < 0.1 * radius;
                (t_end > t_bore && t_mid > t_bore && t_mid < t_end && ring).then_some((f, t_end - t_mid))
            }
            _ => None,
        })
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap().then_with(|| a.0.name.cmp(&b.0.name)))
        .map(|(f, _)| f)
        .unwrap_or(bore);
    // x: towards another parallel bore, not coaxial with this one
    let towards = bores
        .iter()
        .filter(|c| c.0.name != bore.name)
        .filter_map(|&(f, c_origin, _, c_radius, _)| {
            let (dist, foot) = off_axis(origin, c_origin, b_axis);
            if dist <= 1e-6 {
                return None; // coaxial (a counterbore, a split face)
            }
            let v = sub(foot, origin);
            let v = sub(v, [dot(v, z) * z[0], dot(v, z) * z[1], dot(v, z) * z[2]]);
            let dir = unit(v);
            let c = dot(dir, nx);
            (c > ALIGN).then_some((f, dir, norm(v), c, c_radius))
        })
        // the bore most nearly the way nominal x points (a hole 2° off is another hole); of bores
        // on one line, the nearest
        .min_by(|a, b| {
            let same = (a.3 - b.3).abs() <= 1e-9;
            (if same { std::cmp::Ordering::Equal } else { b.3.partial_cmp(&a.3).unwrap() })
                .then(if (a.2 - b.2).abs() <= 1e-6 { std::cmp::Ordering::Equal } else { a.2.partial_cmp(&b.2).unwrap() })
                // coaxial faces (a boss fillet): the bore; radii equal to SAME are one radius
                .then(if (a.4 - b.4).abs() <= SAME { std::cmp::Ordering::Equal } else { a.4.partial_cmp(&b.4).unwrap() })
                // the same hole in both flanges of a symmetric part: the nearer
                .then(to_centroid(a.0, origin).partial_cmp(&to_centroid(b.0, origin)).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.0.name.cmp(&b.0.name))
        });
    let Some((xb, x, _, _, _)) = towards else {
        return Err("no other bore lies the way the nominal x points (x is taken towards another hole)".into());
    };
    Ok(Resolved { frame: Frame { origin, z, x }, rim_face: rim.name.clone(), top_face: end.name.clone(), x_face: xb.name.clone(), radius })
}

/// Resolve the `disc_top_pin_x` frame. `nominal` is the table's frame in host coordinates.
pub fn resolve(faces: &[Face], nominal: &Frame) -> Result<Resolved, String> {
    let nz = unit(nominal.z);
    let nx = unit(nominal.x);
    let planes = |dir: [f64; 3]| -> Vec<(&Face, [f64; 3], [f64; 3])> {
        faces
            .iter()
            .filter_map(|f| match f.kind {
                Kind::Plane { normal, point } if dot(unit(normal), dir) > ALIGN => Some((f, unit(normal), point)),
                _ => None,
            })
            .collect()
    };
    let tops = planes(nz);
    let (top, z, top_pt) = match tops.as_slice() {
        [one] => *one,
        [] => return Err("no planar face points along the nominal z (the marker turned or is not a disc marker)".into()),
        _ => return Err(format!("{} planar faces point along the nominal z: cannot tell the top face", tops.len())),
    };
    // The disc: the largest round face whose axis runs along z.
    let disc = faces
        .iter()
        .filter_map(|f| match f.kind {
            Kind::Cylinder { origin, axis, radius } if dot(unit(axis), z).abs() > ALIGN => Some((f, origin, radius)),
            _ => None,
        })
        .max_by(|a, b| a.2.partial_cmp(&b.2).unwrap().then_with(|| b.0.name.cmp(&a.0.name)));
    let Some((rim, c_origin, radius)) = disc else {
        return Err("no round face runs along z (no disc)".into());
    };
    let h = dot([top_pt[0] - c_origin[0], top_pt[1] - c_origin[1], top_pt[2] - c_origin[2]], z);
    let origin = [c_origin[0] + h * z[0], c_origin[1] + h * z[1], c_origin[2] + h * z[2]];
    let pins = planes(nx);
    let (pin, n, _) = match pins.as_slice() {
        [one] => *one,
        [] => return Err("no planar face points along the nominal x (no pin end face)".into()),
        _ => return Err(format!("{} planar faces point along the nominal x: cannot tell the pin end face", pins.len())),
    };
    let d = dot(n, z);
    let x = unit([n[0] - d * z[0], n[1] - d * z[1], n[2] - d * z[2]]);
    Ok(Resolved { frame: Frame { origin, z, x }, rim_face: rim.name.clone(), top_face: top.name.clone(), x_face: pin.name.clone(), radius })
}

/// A 4×4 placement as SolidCraft writes it: rows, translation in the last row (p' = p · M).
pub type Placement = [[f64; 4]; 4];

pub const IDENTITY: Placement = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub fn placement(v: &Value) -> Option<Placement> {
    let rows = v.as_array()?;
    if rows.len() != 4 {
        return None;
    }
    let mut m = IDENTITY;
    for (i, r) in rows.iter().enumerate() {
        let r = r.as_array()?;
        if r.len() != 4 {
            return None;
        }
        for j in 0..4 {
            m[i][j] = r[j].as_f64()?;
        }
    }
    Some(m)
}

/// a then b (p · a · b).
pub fn then(a: &Placement, b: &Placement) -> Placement {
    let mut m = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

pub fn point(p: [f64; 3], m: &Placement) -> [f64; 3] {
    let mut o = [0.0; 3];
    for j in 0..3 {
        o[j] = p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j];
    }
    o
}

pub fn direction(v: [f64; 3], m: &Placement) -> [f64; 3] {
    let mut o = [0.0; 3];
    for j in 0..3 {
        o[j] = v[0] * m[0][j] + v[1] * m[1][j] + v[2] * m[2][j];
    }
    o
}

pub fn frame(f: &Frame, m: &Placement) -> Frame {
    Frame { origin: point(f.origin, m), z: direction(f.z, m), x: direction(f.x, m) }
}
