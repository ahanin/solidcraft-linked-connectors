"""The made-up designs the tests use, built with solidcraft-cli. Nothing here is a real product.

demo_frame    six marker discs with a pin (rule `disc_top_pin_x`), placed by user parameters
demo_plate    a plate with five holes, outer rims chamfered (rule `hole_axis`)
demo_bracket  a U bracket: two tabs per flange in one plane, holes through both flanges
"""
import json, os, subprocess

CLI = os.environ.get("SOLIDCRAFT_CLI", "solidcraft-cli")
KEY = "io.github.ahanin.linked-connectors"
DATE = "2027-01-01"


class Cli:
    """Runs command lists headless, keeping each script and reply in the scratch folder."""

    def __init__(self, work):
        self.work = work
        os.makedirs(work, exist_ok=True)

    def __call__(self, cmds, inp=None, save=None, tag="x"):
        js, jo = f"{self.work}/{tag}.json", f"{self.work}/{tag}_out.json"
        if os.path.exists(jo):
            os.remove(jo)
        with open(js, "w") as f:
            json.dump({"commands": [{"command": c, "params": p} for c, p in cmds]}, f)
        a = [CLI, "run", js, "--results", "--json-out", jo, "--quiet"]
        a += ["--in", inp] if inp else []
        a += ["--save", save] if save else []
        p = subprocess.run(a, capture_output=True, text=True, timeout=600)
        d = json.load(open(jo)) if os.path.exists(jo) else None
        if p.returncode or d is None or (isinstance(d, dict) and d.get("error")):
            raise SystemExit(f"{tag}: rc {p.returncode} {d.get('error') if isinstance(d, dict) else ''} {p.stderr[-800:]}")
        return d


def box(name, lo, hi, op="new", targets=None):
    p = {"length": hi[0] - lo[0], "width": hi[1] - lo[1], "height": hi[2] - lo[2], "corner": lo, "operation": op}
    p.update({"targets": targets} if targets else {"body_name": name})
    return ("solid.box", p)


def cut_x(body, r, x0, x1, y, z):
    return ("solid.cylinder", {"radius": r, "height": x1 - x0, "base": [x0, y, z], "axis": [1, 0, 0], "operation": "cut", "targets": [body]})


# ---- demo_frame: name -> (side: which way z points along x, x of the disc's top, y, z)
PARAMS = {"eye_w": "20 mm", "eye_y": "-12.5 mm", "eye_z": "30 mm", "mid_z": "-25 mm"}
MARKERS = {
    "EYE_UPPER_R": (1, "eye_w / 2", "eye_y", "eye_z"),
    "EYE_UPPER_L": (-1, "-eye_w / 2", "eye_y", "eye_z"),
    "EYE_LOWER_R": (1, "eye_w / 2", "eye_y", "-eye_z"),
    "MID": (1, "0 mm", "15 mm", "mid_z"),
    "CLAMP": (1, "0 mm", "60 mm", "45 mm"),
    "SIDE_HOLE": (1, "35 mm", "80 mm", "5 mm"),
}
NOMINAL = {"EYE_UPPER_R": [10, -12.5, 30], "EYE_UPPER_L": [-10, -12.5, 30], "EYE_LOWER_R": [10, -12.5, -30],
           "MID": [0, 15, -25], "CLAMP": [0, 60, 45], "SIDE_HOLE": [35, 80, 5]}
IDS = {n: f"df-{i + 1:03d}" for i, n in enumerate(MARKERS)}


def table(design, rows, rev=1):
    return {"schema": 1, "rev": rev, "design": design, "units": "mm", "date": DATE, "connectors": rows, "parameters": []}


def marker_cmds(name, s, x, y, z):
    """A disc of radius 3 whose top is at x, with a pin of radius 0.5 out of its side along +y."""
    return [("solid.cylinder", {"radius": 3, "height": 1, "base": [f"{x} - {s} mm" if s > 0 else x, y, z], "axis": [1, 0, 0], "operation": "new", "body_name": name}),
            ("solid.cylinder", {"radius": 0.3, "height": 4.1, "base": [f"{x} - {0.5 * s} mm", y, z], "axis": [0, 1, 0], "operation": "join", "targets": [name]})]


def frame(cli, out):
    cmds = [("parameters.add", {"name": n, "expression": e}) for n, e in PARAMS.items()]
    cmds += [("component.create", {"name": "Markers", "grounded": True})]
    for n, m in MARKERS.items():
        cmds += marker_cmds(n, *m)
    rows = [{"id": IDS[n], "name": n, "marker_body": n, "attach": {"rule": "disc_top_pin_x"},
             "nominal": {"origin": NOMINAL[n], "z": [MARKERS[n][0], 0, 0], "x": [0, 1, 0]}} for n in MARKERS]
    cmds += [("component.activate", {"component": "root"}), ("document.metadata.set", {"key": KEY, "value": table("Demo frame", rows)})]
    cli(cmds, save=out, tag="build_" + os.path.basename(out)[:-3])


# ---- demo_plate: x 0 (inner face, with a pocket 1 mm deep) to 6 (outer face)
PLATE = "Demo Plate"
HOLE_R = 3.3
# H5 lies nearer H1 than H2 does, about 2.3 degrees off the line between them
HOLES = {"H1": (15, 15), "H2": (105, 20), "H3": (60, 65), "H4": (20, 60), "H5": (65, 15.8)}
NEXT = {"H1": "H2", "H2": "H3", "H3": "H1"}


def unit(a):
    n = sum(x * x for x in a) ** 0.5
    return [x / n for x in a]


def hole_frame(hole, toward, x=6.0, s=1):
    (y, z), (ty, tz) = HOLES[hole], HOLES[toward]
    return {"origin": [x, y, z], "z": [s, 0, 0], "x": unit([0, ty - y, tz - z])}


def plate(cli, out, with_table=True):
    cmds = [("component.create", {"name": "Plate", "grounded": True}), box(PLATE, [0, 0, 0], [6, 120, 80]),
            box(None, [0, 70, 35], [1, 90, 55], "cut", [PLATE])]
    cmds += [cut_x(PLATE, HOLE_R, -1, 7, y, z) for y, z in HOLES.values()]
    cmds += [("solid.chamfer", {"edges": [[6, y + HOLE_R, z] for y, z in HOLES.values()], "distance": 0.5, "body": PLATE}),
             ("component.activate", {"component": "root"})]
    if with_table:
        rows = [{"id": f"dp-{i + 1:03d}", "name": f"HOLE_{h}", "marker_body": PLATE, "attach": {"rule": "hole_axis"}, "nominal": hole_frame(h, NEXT[h])}
                for i, h in enumerate(NEXT)]
        cmds += [("document.metadata.set", {"key": KEY, "value": table("Demo plate", rows)})]
    cli(cmds, save=out, tag="build_" + os.path.basename(out)[:-3])


# ---- demo_bracket: flanges at x = +-27..30, each with an upper and a lower tab
BRACKET = "Demo Bracket"
TAB_HOLES = {"SLOT": (25, 80, 2.75), "NUT": (22, 20, 3.5)}  # y, z, radius


def bracket(cli, out):
    cmds = [("component.create", {"name": "Bracket", "grounded": True}), box(BRACKET, [-29.5, 0, 0], [29.5, 3, 100])]
    for x in (-30, 27):
        for z in (0, 60):
            cmds.append(box(None, [x, 0, z], [x + 3, 40, z + 40], "join", [BRACKET]))
    cmds += [cut_x(BRACKET, r, -31, 31, y, z) for y, z, r in TAB_HOLES.values()]
    y, z, r = TAB_HOLES["NUT"]
    cmds += [("solid.chamfer", {"edges": [[s * 30, y + r, z] for s in (1, -1)], "distance": 0.5, "body": BRACKET}), ("component.activate", {"component": "root"})]
    rows = []
    for s, side in ((1, "R"), (-1, "L")):
        for k, other in (("SLOT", "NUT"), ("NUT", "SLOT")):
            (y, z, _), (oy, oz, _) = TAB_HOLES[k], TAB_HOLES[other]
            rows.append({"id": f"db-{len(rows) + 1:03d}", "name": f"{k}_{side}", "marker_body": BRACKET, "attach": {"rule": "hole_axis"},
                         "nominal": {"origin": [30 * s, y, z], "z": [s, 0, 0], "x": unit([0, oy - y, oz - z])}})
    cmds += [("document.metadata.set", {"key": KEY, "value": table("Demo bracket", rows)})]
    cli(cmds, save=out, tag="build_" + os.path.basename(out)[:-3])
