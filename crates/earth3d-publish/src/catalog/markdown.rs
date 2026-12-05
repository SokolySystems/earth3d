//! Coverage tables of the book, generated from the catalog so they never drift from what
//! was built.

use std::fmt::Write as _;

use earth3d_core::pack_catalog::{BuiltFacts, GlobalPackCatalog, PackCatalogEntry, PackUrls};

/// `1234567` as `1,234,567`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn mebibytes(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / 1_048_576.0)
}

/// Keeps cell text from breaking the table.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn roads_cell(facts: &BuiltFacts) -> String {
    let net = &facts.network;
    match net.lane_tagged_share() {
        Some(share) => format!(
            "{:.1} km carriageway, {:.0}% with tagged lanes",
            net.carriageway_km,
            share * 100.0
        ),
        None => "—".to_string(),
    }
}

fn built_cell(facts: &BuiltFacts) -> String {
    let day = facts.created_utc.split('T').next().unwrap_or_default();
    match facts.commit.as_deref().and_then(|c| c.get(..7)) {
        Some(short) => format!("{day} `{short}`"),
        None => day.to_string(),
    }
}

fn links_cell(entry: &PackCatalogEntry, urls: &PackUrls) -> String {
    let mut links = Vec::new();
    if urls.style.is_some() {
        links.push(format!(
            "[map](./engine/index.html?example=../region-map.js&region={})",
            entry.id
        ));
    }
    if let Some(tileset) = &urls.tileset_3d {
        links.push(format!(
            "[3D Tiles viewer](./photoreal-viewer.html?tileset={tileset})"
        ));
        links.push(format!("[tileset]({tileset})"));
    }
    if let Some(style) = &urls.style {
        links.push(format!("[style]({style})"));
    }
    if let Some(pmtiles) = &urls.pmtiles {
        links.push(format!("[pmtiles]({pmtiles})"));
    }
    links.push(format!("[manifest]({})", urls.manifest));
    links.join(" · ")
}

/// Facts and links of every built region, then the sources each one was built from. Two
/// tables, because one holding both is wider than a book page.
fn built_tables(catalog: &GlobalPackCatalog) -> String {
    let mut facts_table = String::from(
        "| Region | Buildings | Tallest | Roads | Bridges / tunnel portals | Served | Built | Open |\n\
         |---|--:|--:|---|--:|--:|---|---|\n",
    );
    let mut sources_table = String::from(
        "| Region | Sources used (records) | Imagery |\n\
         |---|---|---|\n",
    );
    for (entry, facts) in catalog.built() {
        let links = entry.urls.as_ref().map(|urls| links_cell(entry, urls));
        // A row is one line; `write!` to a `String` cannot fail.
        writeln!(
            facts_table,
            "| `{}` | {} | {:.1} m | {} | {} / {} | {} | {} | {} |",
            entry.id,
            thousands(facts.building_count as u64),
            facts.max_height_m,
            roads_cell(facts),
            facts.network.bridge_count,
            facts.network.tunnel_portal_count,
            mebibytes(facts.served_bytes()),
            built_cell(facts),
            links.unwrap_or_default(),
        )
        .ok();

        let sources: Vec<String> = facts
            .sources
            .iter()
            .map(|s| {
                format!(
                    "`{}` ({})",
                    cell(&s.source),
                    thousands(s.feature_count as u64)
                )
            })
            .collect();
        let imagery: Vec<String> = facts.imagery.iter().map(|id| format!("`{id}`")).collect();
        writeln!(
            sources_table,
            "| `{}` | {} | {} |",
            entry.id,
            sources.join(", "),
            if imagery.is_empty() {
                "—".to_string()
            } else {
                imagery.join(", ")
            },
        )
        .ok();
    }
    format!("{facts_table}\n{sources_table}")
}

fn candidate_table(catalog: &GlobalPackCatalog) -> String {
    let mut out = String::from(
        "| Preset (`--region`) | Area | Readiness of sources | Building sources | Imagery | Bridges |\n\
         |---|---|---|---|---|---|\n",
    );
    for (entry, sources) in catalog.candidates() {
        let area = match &entry.country {
            Some(country) => format!("{}, {country}", entry.name),
            None => entry.name.clone(),
        };
        writeln!(
            out,
            "| `{}` | {} | {} | {} | {} | {} |",
            entry.id,
            cell(&area),
            sources.level.label(),
            cell(&sources.building_sources),
            cell(&sources.aerial_source),
            cell(&sources.bridge_source),
        )
        .ok();
    }
    out
}

/// Renders the built-region and candidate tables, each inside an mdBook `ANCHOR` so a
/// chapter includes one with `{{#include coverage.md:built}}`.
#[must_use]
pub fn coverage_markdown(catalog: &GlobalPackCatalog) -> String {
    let built = if catalog.built().next().is_some() {
        built_tables(catalog)
    } else {
        "No region has been built into this site.\n".to_string()
    };
    format!(
        "<!-- Generated by `earth3d export-catalog --markdown`; edits are overwritten. -->\n\
         <!-- ANCHOR: built -->\n{built}<!-- ANCHOR_END: built -->\n\n\
         <!-- ANCHOR: candidates -->\n{}<!-- ANCHOR_END: candidates -->\n",
        candidate_table(catalog)
    )
}
