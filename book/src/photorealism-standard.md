# EPS-1: Earth3D Global Photorealism & Streaming Standard

**EPS-1 (Earth3D Photorealism Standard v1)** defines the repeatable, fully open-data engineering specification used to compile *any* metro corridor on Earth to consistent visual fidelity, structural accuracy, and S3-compatible edge streaming.

Rather than one-off manual meshes for a single skyline, EPS-1 encodes architectural rules synthesized from academic and industry literature—**Google 3D Tiles**, **Apple Maps Detailed City Experience (DCE)**, **Microsoft Flight Simulator / Blackshark.ai**, **TU Delft / 3D BAG**, and **CGA Shape Grammars**—into deterministic Rust geometry and streaming stages.

---

## 1. Benchmark Lineage & Architectural Pillars

| Reference Platform | Core Engineering Insight Adopted in `earth3d` | Rust Crate / Viewer Implementation |
|---|---|---|
| **Google Earth 3D Tiles & OGC 3D Tiles 1.1** | Bounding-region spatial quadtree with `KHR_mesh_quantization` `.glb`, `GeometricError`/SSE priority, and LRU tile budget | `earth3d-pack/src/tiles3d.rs` (`TilesetJson` + quantized GLB) & `photoreal-viewer.html` (`MAX_LOADED_TILES = 220`) |
| **Apple Maps Detailed City Experience (DCE)** | Ground-truth bridge typologies (pylon coordinates, cables anchored to masonry shore anchorages), sunken highway portals, and crisp facade material contrast | `earth3d-geom/src/bridge_mesh/*`, `earth3d-geom/src/tunnel_mesh.rs`, `earth3d-ingest/src/tunnels.rs` |
| **MSFS / Blackshark.ai Procedural Reconstruction** | Global footprint/height vector inputs augmented with procedural roofs, mechanical superstructures, sky IBL, and shoreline water carving | `earth3d-geom/src/roof_details.rs`, `PMREMGenerator` IBL & 4-quadrant facade PBR atlases |
| **TU Delft 3D BAG & MLIT PLATEAU (`LoD2.2`)** | Authoritative municipal `CityJSON`/`CityGML` roof planes overriding generic 2.5D footprints wherever `L3/L4` data exists | `earth3d-ingest/src/{cityjson,citygml}.rs`, `earth3d-geom/src/fuse.rs` |
| **CGA Procedural Shape Grammars (Müller et al.)** | Metric floor-height (`3.35–3.8 m`) & bay-width (`2.5–2.8 m`) facade rules with derivative anti-aliasing (`fwidth()`) and retail podium transition | `photoreal-viewer.html` `cityMaterial` GLSL shader (`styleId` `0..=12`) |

---

## 2. Deterministic Geometry Standards

### 2.1 Multi-Tier Building Fusion & Rooftop Superstructures (`roof_details.rs`)

1. **Hierarchy of Truth**: Municipal LoD2 (`CityGML`/`CityJSON`) wins over municipal 2.5D LiDAR (`5zhs-2jue`), which wins over global **Overture Maps** footprints—unless a newer municipal record sits higher post-capture.
2. **Tangent-Aligned Rooftop Superstructures**: Flat roofs meeting the density threshold (`height_m >= 32.0 m`, minimum plan span `>= 16.5 m`, non-part volumes) deterministically receive:
   - Stair/elevator bulkhead **penthouses** topped with darker coping caps;
   - **NYC-style wooden cedar water tanks** on elevated steel trestles for mid-rise brick/stone structures (`height_m <= 105.0 m`);
   - Rooftop **HVAC mechanical chiller banks** on commercial/tall towers (`height_m >= 32.0 m`).
3. **Subsurface Skirts & IBL Glass**: Ground-level buildings extend `-3.0 m` (`Skirt`) to prevent floating edges over curved WGS-84 / Terrarium DEM terrain, while `PMREMGenerator` sky IBL illuminates low-roughness glass curtain walls (`styleId == 1`).

### 2.2 Bridges: Tangent Frame & 2D PCA Span Orientation (`bridge_mesh/`)

Previous naive bounding-box axis extrusions twisted vertical piers and skewed diagonal towers relative to bridge centerlines. EPS-1 enforces strict bridge-local frames `(right, up, forward)`:

- **Curated Landmark Crossings**: Uses verified OpenStreetMap pylon & shore anchorage coordinates (`Manhattan Bridge` #8eb4d2 Beaux-Arts blue steel towers, `Brooklyn Bridge` Gothic pointed limestone towers & anchorages, `Williamsburg Bridge` steel lattice towers, `GWB`, `Queensboro`, `RFK`, `High Bridge`).
- **Anchorage-Bounded Suspension Cables**: Main suspension cables clamp between actual shore masonry anchorages rather than hanging past deck ends, while side-span suspenders drop accurately to deck stringers.
- **2D PCA for Global Overture Viaducts (`overture_infra.rs`)**: Arbitrary global bridge footprints compute eigenvectors of the `2×2` XY covariance matrix (`extract_pca_span`) so decks, guardrails, and pier bents follow true river crossings at any azimuth.
- **River Bed Carving (`photoreal-viewer.html`)**: Terrarium DEM sampling widens waterfront water carving inside verified Overture vector water masks up to `rawH <= 90.0 m`, eliminating DEM bridge-tower pyramids protruding through East River water.

### 2.3 Tunnels, Approaches & Vent Towers (`tunnel.rs`, `tunnel_mesh.rs`, `tunnels.rs`)

Tunnels follow a consistent `TunnelPortalSpec` contract ingested from both curated metro portals (Hugh L. Carey, Battery Park Underpass, Holland, Lincoln, Queens-Midtown, Park Ave) and **OSM `tunnel=yes` GeoJSON** portals:

1. Oriented **granite/concrete headwalls** and parapets aligned to road approach azimuth;
2. Twin or single **recessed dark matte bores** (`TUNNEL_BORE_ALPHA = 12`, non-metallic matte shader branch);
3. **Sunken retaining-wall approach trenches** with sloped transition ramps + asphalt decks;
4. **Separate HVAC ventilation shafts** mapped at true offshore/waterfront caisson coordinates.

---

## 3. S3/R2 Edge Streaming & EFB Offline Pack Sync

`earth3d` separates bulk authoring from lightweight client delivery over plain HTTP Range / S3 / R2 / GitHub Pages static trees:

```text
bucket/
├── data/
│   ├── catalog.json              # GlobalPackCatalog (hashes, sizes, tiers, URLs)
│   ├── coverage_regions.geojson  # Dual Polygon + Point GeoJSON for WASM Globe
│   └── nyc-manhattan/
│       ├── manifest.json         # Schema-v2 SHA-256 provenance
│       ├── buildings.pmtiles     # Hilbert-ordered MVT v2.1 vector archive
│       ├── trees.json            # Overture canopy [lon,lat,elev,rad,seed]
│       └── 3dtiles/
│           ├── tileset.json      # Bounding-region quadtree index
│           └── tiles/*.glb       # Quantized GLB leaves + bridges.glb + tunnels.glb
├── styles/coverage_globe.json    # maplibre-rs-experimental globe stylesheet
└── coverage-map.html             # EFB Offline Pack Manager & Globe
```

- **Online Streaming (`photoreal-viewer.html`)**: Pins global water, bridges, tunnels, and canopy tiles, scores building quadtree leaves by camera frustum + target distance SSE, and enforces an LRU cap (`MAX_LOADED_TILES = 220`).
- **Offline EFB Verification (`coverage-map.html` & `earth3d download-pack`)**: Downloads pack manifests and binary payloads into browser Cache Storage (`earth3d-offline-v2`) or local filesystem directories via atomic `.part` staging, cryptographically verifying `SHA-256` digests via WebCrypto / `sha2` before marking a region `VERIFIED READY`.
