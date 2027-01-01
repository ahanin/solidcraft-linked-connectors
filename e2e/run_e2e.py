#!/usr/bin/env python3
"""End-to-end test of Linked Connectors on made-up designs (demo.py), headless, through plugin.run.

usage: python3 e2e/run_e2e.py <scratch folder> [--fixtures linked-connectors-src/tests/fixtures]

Needs the built package (./build.sh) and solidcraft-cli (or SOLIDCRAFT_CLI=/path/to/it).
--fixtures also rewrites the replies the Rust unit tests read, and the designs of the package tests.
"""
import copy, hashlib, json, os, shutil, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import demo
from demo import BRACKET, HOLES, IDS, KEY, MARKERS, NEXT, PLATE, TAB_HOLES

PLUGIN = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "ahanin-linked-connectors")
if len(sys.argv) < 2:
    raise SystemExit(__doc__)
W = os.path.abspath(sys.argv[1])
FIX = sys.argv[sys.argv.index("--fixtures") + 1] if "--fixtures" in sys.argv else None
HOST_KEY = KEY + ".host"
cli = demo.Cli(W)
fails = []
APPROVAL = cli([("plugin.inspect", {"path": PLUGIN})], tag="inspect")[0]["approval"]


def plugin(entry, params, inp, save=None, tag="p"):
    d = cli([("plugin.run", {"path": PLUGIN, "approval": APPROVAL, "entry": entry, "params": params})], inp, save, tag)
    return d[0]["result"], d[0]["usage"]


def expect(cond, what):
    print(("  ok   " if cond else "  FAIL ") + what)
    if not cond:
        fails.append(what)


def dist(a, b):
    return sum((x - y) ** 2 for x, y in zip(a, b)) ** 0.5


def fdev(a, b):
    return max(dist(a[k], b[k]) for k in ("origin", "z", "x"))


def meta(design, tag="meta"):
    return cli([("document.metadata", {})], design, tag=tag)[0]["metadata"]


def sha(p):
    return hashlib.sha256(open(p, "rb").read()).hexdigest()


def occurrences(design):
    comps = cli([("component.list", {})], design, tag="occ")[0]["components"]
    return {o["name"]: o["id"] for c in comps for o in c["occurrences"]}, comps


def body_path(design, link, body):
    """[the link's placement, the placement inside it that holds the body]"""
    occ, comps = occurrences(design)
    top = occ[link + ":1"]
    kids = {c["id"]: c for c in comps}
    of = {o["id"]: c for c in comps for o in c["occurrences"]}
    def walk(o):
        if body in (of[o].get("bodies") or []):
            return [o]
        for ch in of[o].get("children") or []:
            p = walk(ch["id"] if isinstance(ch, dict) else ch)
            if p:
                return [o] + p
    return walk(top)


def probe(design, names, a, b, tag="probe"):
    """Each origin's frame, read by SolidCraft through an as-built joint in an unsaved run."""
    cmds = []
    for n in names:
        cmds += [("joint.as_built", {"type": "rigid", "a": a, "b": b, "at": n, "name": "probe", "quiet": True}), ("joint.inspect", {"joint": "probe"}), ("joint.delete", {"joint": "probe"})]
    d = cli(cmds, design, tag=tag)
    return {n: d[3 * i + 1]["joints"][0]["a"]["frame"] for i, n in enumerate(names)}


def blocks():
    out = []
    for n, y in (("Part A", 300), ("Part B", 330)):
        out += [("component.activate", {"component": "root"}), ("component.create", {"name": n}), demo.box("Block " + n[-1], [-5, y - 5, -2], [5, y + 5, 2])]
    return out + [("component.activate", {"component": "root"}), ("joint.origin", {"name": "A_BOTTOM", "face": [0, 300, -2]}), ("joint.origin", {"name": "B_BOTTOM", "face": [0, 330, -2]})]


def insert(path, name):
    return ("component.insert_design", {"path": path, "name": name, "structure": True})


def verified(s):
    return [v for p in s["sources"] for v in p["done"]["verified"]]


def exact(vs, n):
    return len(vs) == n and all(v["off_mm"] <= 1e-9 and v["turned"] <= 1e-9 for v in vs)


SHARED = "eye_w, eye_y, eye_z"

print("1. publish in the source")
demo.frame(cli, f"{W}/frame_0.sc")
frameA = f"{W}/frame_A.sc"
r, _ = plugin("publish", {"parameters": SHARED, "date": demo.DATE}, f"{W}/frame_0.sc", frameA, "pubA")
tA = meta(frameA)[KEY]
expect(r["changed"] and tA["rev"] == r["rev"] == 2, "sharing parameters raises rev to 2")
expect([(p["name"], p["value"]) for p in tA["parameters"]] == [("eye_w", 20), ("eye_y", -12.5), ("eye_z", 30)], "three shared parameters in the table")
r, _ = plugin("publish", {}, frameA, None, "pubA2")
expect(not r["changed"], "publish again: nothing changes")

print("2. check and sync a fresh host")
host0 = f"{W}/host_0.sc"
cli([insert(frameA, "Frame")] + blocks() + [("parameters.add", {"name": "eye_z", "expression": "0 mm"}), ("joint.origin", {"name": "B_MID", "face": [5, 300, 0]})], save=host0, tag="host0")
before = sha(host0)
c, _ = plugin("check", {}, host0, None, "check0")
expect(sorted(a["name"] for a in c["actions"]) == sorted(MARKERS) and all(a["do"] == "create" for a in c["actions"]) and not c["issues"], "check: six origins to create, no issues; the user's own B_MID is not claimed")
expect(not c["parameters"]["actions"] and len(c["parameters"]["available"]) == 3, "check: parameter import is off by default")
c, _ = plugin("check", {"import": SHARED}, host0, None, "check0i")
expect([i["issue"] for i in c["parameters"]["issues"]] == ["conflict"], "check: the host's own eye_z is flagged as a conflict")
host1 = f"{W}/host_1.sc"
s, u = plugin("sync", {"import": SHARED}, host0, host1, "sync1")
expect(exact(verified(s), 6), f"sync: six origins, read back within 1e-9 ({u['host_calls']} host calls)")
expect(sha(host0) == before, "check changed nothing")
occ, _ = occurrences(host1)
fr = probe(host1, list(MARKERS), occ["Frame:1"], occ["Part A:1"])
worst = max(fdev(fr[n], {"origin": demo.NOMINAL[n], "z": [MARKERS[n][0], 0, 0], "x": [0, 1, 0]}) for n in MARKERS)
expect(worst <= 1e-9, f"SolidCraft reads them where the demo was designed: {worst:.1e}")
pv = {p["name"]: p["value"] for p in cli([("parameters.list", {"filter": "user"})], host1, tag="pv1")[0]["parameters"]}
expect(pv == {"eye_w": 20, "eye_y": -12.5, "eye_z": 0}, f"parameters: two added, the host's eye_z untouched: {pv}")
expect(HOST_KEY in meta(host1), "the host keeps a record")

print("3. the source changes: rename, move, re-point, add, remove, parameter")
host2 = f"{W}/host_2.sc"
cli([("joint.create", {"type": "rigid", "a": "CLAMP", "b": "A_BOTTOM", "name": "A on CLAMP"}), ("joint.create", {"type": "rigid", "a": "MID", "b": "B_BOTTOM", "name": "B on MID"})], host1, host2, "joints")
rows = copy.deepcopy(tA["connectors"])
by = {x["id"]: x for x in rows}
by[IDS["MID"]]["name"] = "MID_PLATE"
by[IDS["CLAMP"]]["marker_body"] = "CLAMP_2"
by[IDS["CLAMP"]]["nominal"]["origin"][0] += 20
rows = [x for x in rows if x["id"] != IDS["SIDE_HOLE"]]
rows.append({"id": "df-007", "name": "EXTRA", "marker_body": "EXTRA", "attach": {"rule": "disc_top_pin_x"}, "nominal": {"origin": [0, 100, 0], "z": [1, 0, 0], "x": [0, 1, 0]}})
frameBt, frameB = f"{W}/frame_Bt.sc", f"{W}/frame_B.sc"
cli([("component.activate", {"component": "Markers"})] + demo.marker_cmds("CLAMP_2", 1, "20 mm", "60 mm", "45 mm") + demo.marker_cmds("EXTRA", 1, "0 mm", "100 mm", "0 mm")
    + [("component.activate", {"component": "root"}), ("parameters.change", {"name": "eye_y", "expression": "-11.5 mm"}), ("parameters.change", {"name": "eye_w", "expression": "21 mm"}),
       ("document.metadata.set", {"key": KEY, "value": dict(tA, connectors=rows)})], frameA, frameBt, "frameB")
r, _ = plugin("publish", {"date": demo.DATE}, frameBt, frameB, "pubB")
expect(r["changed"] and r["rev"] == 3, f"publish: rev 3, {len(r['changes'])} changes")
host3 = f"{W}/host_3.sc"
cli([("component.relink", {"component": "Frame", "path": frameB})], host2, host3, "relink")
before = sha(host3)
c, _ = plugin("check", {}, host3, None, "check3")
acts = sorted((a["do"], a.get("name") or a["to"], tuple(a.get("joints", []))) for a in c["actions"])
expect(acts == [("create", "EXTRA", ()), ("rename", "MID_PLATE", ("B on MID",)), ("repoint", "CLAMP", ("A on CLAMP",))], f"check: the plan names the joints it touches: {acts}")
expect([(i["issue"], i["name"]) for i in c["issues"]] == [("removed", "SIDE_HOLE")], "check: the removed connector is flagged")
expect({f["name"] for f in c["followed"]} == {"EYE_UPPER_R", "EYE_UPPER_L", "EYE_LOWER_R"}, "check: the moved markers are reported as followed")
expect(sha(host3) == before, "check changed nothing")
host4 = f"{W}/host_4.sc"
s, u = plugin("sync", {}, host3, host4, "sync3")
expect(exact(verified(s), 3), f"sync: three origins made, read back within 1e-9 ({u['host_calls']} host calls)")


def place(design):
    d = cli([("component.list", {}), ("joint.list", {})], design, tag="place")
    return {o["name"]: o.get("transform") for c in d[0]["components"] for o in c["occurrences"]}, d[1]


(p2, _), (p4, jl) = place(host2), place(host4)
shift = [p4["Part A:1"][3][i] - p2["Part A:1"][3][i] for i in range(3)]
expect(dist(shift, [20, 0, 0]) <= 1e-9, f"Part A followed the re-pointed origin by 20 mm: {shift}")
names = {o["name"] for o in jl["origins"]}
expect({"MID_PLATE", "EXTRA", "SIDE_HOLE", "B_MID"} <= names and "MID" not in names and not jl["errors"] and not jl["conflicts"], "origins renamed, added and kept; no joint errors")
pv = {p["name"]: p["value"] for p in cli([("parameters.list", {"filter": "user"})], host4, tag="pv4")[0]["parameters"]}
expect(pv == {"eye_w": 21, "eye_y": -11.5, "eye_z": 0}, f"parameters follow the source: {pv}")
c, _ = plugin("check", {}, host4, None, "check4")
expect(not c["actions"] and not c["followed"] and [i["issue"] for i in c["issues"]] == ["removed"], "check afterwards: only the removed connector stays flagged")

print("4. several sources, holes")
plateA = f"{W}/plate_A.sc"
demo.plate(cli, f"{W}/plate_0.sc")
r, _ = plugin("publish", {}, f"{W}/plate_0.sc", plateA, "pubP")
expect(max([x["moved_mm"] for x in r["changes"]] or [0]) <= 1e-9, "publish reads the three holes back where they were designed")
demo.bracket(cli, f"{W}/bracket_0.sc")
multi0, multi1 = f"{W}/multi_0.sc", f"{W}/multi_1.sc"
cli([insert(frameA, "Frame"), insert(plateA, "Plate"), insert(f"{W}/bracket_0.sc", "Bracket")] + blocks(), save=multi0, tag="multi0")
s, u = plugin("sync", {}, multi0, multi1, "syncM")
expect(len(s["sources"]) == 3 and exact(verified(s), 13) and not s["issues"], f"sync: 13 origins from three sources ({u['host_calls']} host calls)")
expect(set(meta(multi1)[HOST_KEY]["sources"]) == {"Frame", "Plate", "Bracket"}, "one record per source")
c, _ = plugin("check", {}, multi1, None, "checkM")
expect(c["in_sync"], "check: in sync")
# the same origins made by hand, on faces picked from the designed geometry
occ, _ = occurrences(multi1)


def faces(design, body):
    return cli([("model.faces", {"body": body})], design, tag="faces")[0]["faces"]


def pick(fs, kind, near, ok=lambda f: True):
    return min((f for f in fs if f["surface_type"] == kind and ok(f)), key=lambda f: dist(f["centroid"], near))["name"]


along_x = lambda f: abs((f.get("cylinder") or f.get("cone"))["axis"][0]) > 0.999
pf, bf = faces(multi1, PLATE), faces(multi1, BRACKET)
hand = {}
for h in NEXT:
    (y, z), (ty, tz) = HOLES[h], HOLES[NEXT[h]]
    hand["HOLE_" + h] = ("Plate", PLATE, {"circle": pick(pf, "cone", [6, y, z]), "end": pick(pf, "plane", [6, 60, 40], lambda f: f["plane_normal"][0] > 0.999), "x": pick(pf, "cylinder", [3, ty, tz])})
inner = {"circle": pick(pf, "cylinder", [3, *HOLES["H1"]]), "end": pick(pf, "plane", [0, 60, 40], lambda f: f["plane_normal"][0] < -0.999 and abs(f["point"][0]) < 1e-9), "x": pick(pf, "cylinder", [3, *HOLES["H2"]])}
hand["INNER_H1"] = ("Plate", PLATE, inner)
for sd, side in ((1, "R"), (-1, "L")):
    for k, o in (("SLOT", "NUT"), ("NUT", "SLOT")):
        (y, z, _), (oy, oz, _) = TAB_HOLES[k], TAB_HOLES[o]
        hand[f"{k}_{side}"] = ("Bracket", BRACKET, {"circle": pick(bf, "cone" if k == "NUT" else "cylinder", [29 * sd, y, z], along_x),
                               "end": pick(bf, "plane", [30 * sd, 20, z], lambda f: f["plane_normal"][0] * sd > 0.999 and abs(abs(f["point"][0]) - 30) < 1e-9), "x": pick(bf, "cylinder", [28 * sd, oy, oz], along_x)})
paths = {b: body_path(multi1, l, b) for l, b in (("Plate", PLATE), ("Bracket", BRACKET), ("Frame", "EYE_UPPER_L"))}
multiH = f"{W}/multi_h.sc"
cli([("joint.origin", dict(args, name="HAND_" + n, path=paths[b])) for n, (_, b, args) in hand.items()], multi1, multiH, "hand")
fh = {}
for link in ("Plate", "Bracket"):
    ns = [n for n, v in hand.items() if v[0] == link]
    fh.update(probe(multiH, ["HAND_" + n for n in ns] + [n for n in ns if n != "INNER_H1"], occ[link + ":1"], occ["Part A:1"]))
worst = max(fdev(fh[n], fh["HAND_" + n]) for n in hand if n != "INNER_H1")
expect(worst <= 1e-9, f"the plugin's origins equal SolidCraft's own on the intended faces: {worst:.1e}")
ends = {n: hand[n][2]["end"] for n in hand if n[-2:] in ("_R", "_L")}
rec = {o["name"]: o for o in meta(multi1)[HOST_KEY]["sources"]["Bracket"]["origins"].values()}
expect(len(set(ends.values())) == 4 and all(rec[n]["top_face"] == e for n, e in ends.items()), "bracket: each origin sits on the tab its hole is in")

print("   the README's example: a body outside any component, and a host with nothing else in it")
ex = json.load(open(os.path.join(os.path.dirname(PLUGIN), "examples", "first-table.json")))["commands"]
exS, exP, exH = f"{W}/example_0.sc", f"{W}/example.sc", f"{W}/example_host.sc"
cli([(c["command"], c["params"]) for c in ex], save=exS, tag="example")
r, _ = plugin("publish", {}, exS, exP, "pubEx")
expect(r["rev"] in (1, 2), "publish reads both holes")
cli([insert(exP, "Plate")], save=exH, tag="exampleHost")
s, _ = plugin("sync", {}, exH, exH, "syncEx")
expect(len(s["actions"]) == 2 and not s["issues"] and any("not verified" in l.get("note", "") for l in s["done"]["log"]), "sync makes both origins and says they were not verified")
c, _ = plugin("check", {}, exH, None, "checkEx")
expect(c["in_sync"], "check: in sync")

if FIX:
    os.makedirs(FIX, exist_ok=True)

    def write(name, v):
        with open(f"{FIX}/{name}", "w") as f:
            json.dump(v, f, separators=(",", ":"))
            f.write("\n")
        print("  wrote", name)

    print("fixtures")
    # a host that links the frame directly and once more inside another linked design
    cli([insert(frameA, "Frame"), ("component.activate", {"component": "root"}), ("component.create", {"name": "Arm"}), demo.box("Arm", [-20, 200, 0], [-10, 220, 4]), ("component.activate", {"component": "root"})], save=f"{W}/arm.sc", tag="arm")
    cli([insert(frameA, "Frame"), insert(f"{W}/arm.sc", "Arm assembly")] + blocks(), save=f"{W}/fix_0.sc", tag="fix0")
    plugin("sync", {"source": "Frame"}, f"{W}/fix_0.sc", f"{W}/fix_1.sc", "fixsync")
    cli([("joint.create", {"type": "rigid", "a": "EYE_UPPER_L", "b": "A_BOTTOM", "name": "A on EYE_UPPER_L"}), ("joint.create", {"type": "rigid", "a": "EYE_UPPER_R", "b": "B_BOTTOM", "name": "B on EYE_UPPER_R"})], f"{W}/fix_1.sc", f"{W}/fix_2.sc", "fixj")
    d = cli([("component.list", {}), ("document.inspect", {"timeline": "summary", "bodies": False, "sketches": False, "measure": False}), ("joint.list", {}), ("joint.inspect", {})] + [("model.faces", {"body": n}) for n in MARKERS], f"{W}/fix_2.sc", tag="fixread")
    write("demo_frame_host.json", {"note": "replies for a host linking demo_frame directly and inside 'Arm assembly' (e2e/run_e2e.py --fixtures)",
          "component_list": d[0], "document_inspect": {"timeline": d[1]["timeline"]}, "joint_list": d[2], "joint_inspect": d[3], "table": {KEY: tA}, "model_faces": {n: d[4 + i] for i, n in enumerate(MARKERS)}})
    got = lambda n: dict(hand[n][2], frame=fh["HAND_" + n])
    write("demo_plate_faces.json", {"note": "model.faces of the demo plate in a host, and origins SolidCraft made on faces picked by hand (e2e/run_e2e.py --fixtures)",
          "model_faces": {"faces": pf}, "outer": {h: got("HOLE_" + h) for h in NEXT}, "inner_h1": got("INNER_H1")})
    write("demo_bracket_faces.json", {"note": "the same for the demo bracket", "model_faces": {"faces": bf}, "hand": {n: got(n) for n in ends}})

    # the designs `solidcraft-cli plugin test` runs on (a link keeps the linked bodies, so a host needs no second file)
    T = os.path.join(PLUGIN, "tests")
    shutil.copy(f"{W}/frame_0.sc", f"{T}/demo_frame.sc")
    shutil.copy(frameA, f"{W}/demo_frame.sc")
    cli([insert(f"{W}/demo_frame.sc", "Frame")] + blocks(), save=f"{W}/demo_host.sc", tag="pkghost")
    shutil.copy(f"{W}/demo_host.sc", T)  # saved beside its source, so the link path is a bare file name
    shutil.copy(exS, f"{T}/example.sc")
    print("  wrote the package test designs")

print("\nRESULT:", "PASS" if not fails else f"{len(fails)} FAILED: {fails}")
sys.exit(1 if fails else 0)
