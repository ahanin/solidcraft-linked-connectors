# Linked Connectors

A [SolidCraft](https://github.com/tangency-labs/solidcraft) plugin that keeps the joint origins and shared parameters of an assembly in line with the designs it links.

![Two demo parts whose holes carry connectors](docs/cover.png)

SolidCraft does not carry named joint origins or parameters across a link, so every assembly has to recreate them by hand. Origins on a linked part follow simple changes, but not a connector that is added, renamed, removed or moved to another face, and copied parameters go stale.

With this plugin, the linked design (the *source*) keeps a table of its connectors, and each assembly (a *host*) builds its own origins from that table. When the source changes, one command brings the host up to date and re-attaches the joints that need it.

- **Matched by stable id.** Rename a connector and its origin is renamed; its joints stay.
- **Shows the plan first.** *Check* lists every change and the joints it affects, and changes nothing.
- **Careful with your work.** Origins and parameters the plugin didn't make are never changed or deleted. Connectors that disappear are flagged, not removed.
- **Exact.** New origins are read back from SolidCraft and must match the source geometry to 1e-9 mm, or the whole sync is undone. (Reading back needs a second part in the host; see [Limits](#limits).)

## Install

Needs SolidCraft 0.70.0 or later.

In **Preferences › Plugins**, choose **Install from URL…** and enter `ahanin/solidcraft-linked-connectors`. Or download `ahanin-linked-connectors.zip` from the [latest release](https://github.com/ahanin/solidcraft-linked-connectors/releases/latest) and use **Install plugin…**.

The plugin asks for no file, network or settings access. Its three commands appear on the **Assemble** tab.

## Use

1. **Add a connector table to the source design.** There is no editor for this yet: the table is design metadata, set with SolidCraft's `document.metadata.set` command, from `solidcraft-cli` or an agent connected over MCP. [`examples/first-table.json`](examples/first-table.json) builds a plate with two holes and its table:

   ```sh
   solidcraft-cli run examples/first-table.json --save plate.sc
   ```

2. **Run _Publish connectors_ in the source.** It replaces the approximate frames you typed with exact ones read from the geometry. Save the design.
3. **Link the source into an assembly**, then run _Check linked connectors_ to see the plan and _Sync linked connectors_ to apply it. Use the new origins in joints as usual.
4. **When the source changes:** run _Publish_ there and save, update the link in the assembly, then _Check_ and _Sync_ again.

### Inputs

| Command | Input | Meaning |
|---|---|---|
| Check, Sync | Linked source | Name or id of one linked component. Empty: every link that has a table. |
| | Placement | Which placement of the source, when it is placed more than once. |
| | Import parameters | Shared parameters this host wants, e.g. `eye_w, eye_y`. Empty keeps the current list (none at first); `none` clears it. With several sources, name the source too. |
| Publish | Shared parameters | Parameters of this design to share. Empty keeps the current list. |
| | Date | Written into the table when something changes. |

## The connector table

Stored in the source design's metadata under `io.github.ahanin.linked-connectors`:

```json
{
  "schema": 1, "rev": 1, "design": "Plate", "units": "mm",
  "connectors": [
    {
      "id": "hole-left",
      "name": "HOLE_LEFT",
      "marker_body": "Plate",
      "attach": {"rule": "hole_axis"},
      "nominal": {"origin": [10, 20, 6], "z": [0, 0, 1], "x": [1, 0, 0]}
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `id` | Identifies the connector for good. Never reuse or change it. |
| `name` | The origin's name in hosts: `A-Z`, `0-9` and `_`. May change. |
| `marker_body` | The body it sits on. Default: a body with the connector's name. |
| `attach.rule` | `hole_axis` or `disc_top_pin_x`, below. |
| `nominal` | Roughly where it is, in the source's coordinates. It only tells faces apart; the exact frame comes from the geometry. `z` and `x` must be unit vectors at right angles. |
| `retired` | `true` takes it out of use but keeps the row. |

`rev` goes up by itself when *Publish* finds a change in frames or parameters. If you edit rows by hand, raise it yourself. *Publish* also maintains a `parameters` list with the shared values.

### `hole_axis`: a hole in a part

- **Origin:** where the hole's axis meets the flat face nearest the nominal origin. `nominal.z` points out of that face.
- **x:** towards another parallel hole of the same part, so the part needs at least two.
- The nominal origin must lie inside the hole and within 1 mm of the face along z, and the directions within about 2.5°. If another parallel face is close by, be more exact: the nearer face wins.

### `disc_top_pin_x`: a marker body

For places with no usable geometry, model a small marker: a disc with a thin pin sticking out of its side. This is the default rule.

- **Origin:** the centre of the disc's top face, with z along its normal.
- **x:** along the pin.

## What Sync does

| Situation | Result |
|---|---|
| Connector is new | Its origin is created. |
| Connector renamed | The origin is renamed. Joints are untouched. |
| Connector now sits on other faces | The origin is remade there and its joints re-attached. |
| Same faces, moved | The origin and its joints have already followed. Reported as `followed`. |
| Connector removed or retired | Flagged with the joints that use it. The origin stays. |
| You already have an origin of that name | Adopted if it matches exactly, otherwise left alone and reported. |

Shared parameters work the same way: missing ones are added, ones the plugin added follow the source, and a parameter of your own with a different value is reported and left alone.

The host remembers what the plugin made in its own metadata, under `io.github.ahanin.linked-connectors.host`.

## Limits

- After the source changes you have to publish, update the link and sync: nothing happens by itself.
- Sync verifies origins through a temporary joint, which needs a second top-level part in the host. Without one, it still syncs and says the origins were not verified.
- Placing the same source several times is not fully supported. Face positions are read from the first placement.
- SolidCraft allows a plugin 256 commands per run. Twelve marker connectors in a new host take about 73, so expect room for roughly 40 per sync.

## Build and test

Needs Rust, `wasm-tools` (`cargo install wasm-tools --locked`), Python 3 and `solidcraft-cli`.

```sh
./build.sh                                                            # unit tests, then the package
solidcraft-cli plugin test ahanin-linked-connectors --require-cases   # package tests
python3 e2e/run_e2e.py /tmp/linked-connectors                         # end to end, on demo designs
```

| Path | Holds |
|---|---|
| `linked-connectors-src/` | The Rust crate. `plugin.rs` talks to SolidCraft; the other modules are pure and unit tested. |
| `ahanin-linked-connectors/` | The package: manifest and package tests. |
| `e2e/` | The end-to-end test and the demo designs it builds. `--fixtures` rewrites the unit tests' fixtures. |

To release, set the version in `plugin.json`, `solidcraft-workshop.json` and `Cargo.toml`, add it to `CHANGELOG.md`, and push a tag such as `v0.1.0`. CI publishes the package.

## Licence

[MIT](LICENSE) © Alexey Hanin
