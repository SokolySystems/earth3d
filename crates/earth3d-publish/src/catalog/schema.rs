//! JSON Schema of `data/catalog.json`, published beside it so any client can validate and
//! generate bindings for the catalog without this crate.

/// Reference written into the catalog's `$schema`, relative to the catalog document.
pub(super) const CATALOG_SCHEMA_REF: &str = "./catalog.schema.json";

/// JSON Schema (draft 2020-12) of the schema-version-2 catalog.
pub const CATALOG_JSON_SCHEMA: &str = include_str!("catalog.schema.json");
