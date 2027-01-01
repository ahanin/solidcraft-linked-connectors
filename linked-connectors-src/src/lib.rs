//! Linked Connectors (plugin id `ahanin-linked-connectors`).
//!
//! A source design (a frame, a master part) stores its connector table in design
//! metadata under [`table::META_KEY`]. The table reaches every host through the link
//! (`component.metadata` on the link component). Joint origins do not cross a link, so the
//! plugin re-creates them in each host from that table.
//!
//! This crate is split into pure modules and a thin wasm layer:
//! - [`table`]: parse and validate the connector table (pure).
//! - [`sync`]: work out the plan that brings a host in line with the table (pure). It never
//!   deletes: a connector that left the table is flagged with the joints that still use it.
//! - [`marker`]: resolve a connector frame on its marker body from the host's faces (pure).
//! - [`params`]: the shared-parameter plan (pure).
//! - [`host`]: read the host's replies and the host record (pure).
//! - `plugin` (wasm only): the SolidCraft glue for the entries `check`, `sync` and `publish`.

pub mod frame;
pub mod host;
pub mod marker;
pub mod params;
pub mod sync;
pub mod table;

/// Plugin id. SolidCraft refuses dots in an id, so the author prefix is dashed here.
pub const PLUGIN_ID: &str = "ahanin-linked-connectors";

#[cfg(target_arch = "wasm32")]
mod plugin;
