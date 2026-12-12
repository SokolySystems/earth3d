# EPS-1: Earth3D Global Photorealism & Streaming Standard

**EPS-1 (Earth3D Photorealism Standard v1)** defines the repeatable, fully open-data engineering specification used to compile *any* metro corridor on Earth to consistent visual fidelity, structural accuracy, and S3-compatible edge streaming.

Rather than one-off manual meshes for a single skyline, EPS-1 encodes architectural rules synthesized from academic and industry literature—**Google 3D Tiles**, **Apple Maps Detailed City Experience (DCE)**, **Microsoft Flight Simulator / Blackshark.ai**, **TU Delft / 3D BAG**, and **CGA Shape Grammars**—into deterministic Rust geometry and streaming stages.

---

## 1. Benchmark Lineage & Architectural Pillars

| Reference Platform | Core Engineering Insight Adopted in `earth3d` | Rust Crate / Viewer Implementation |
|---|---|---|
| **Google Earth 3D Tiles & OGC 3D Tiles 1.1** | Bounding-region spatial quadtree with `KHR_mesh_quantization` `.glb`, `GeometricError`/SSE priority, and LRU tile budget | `earth3d-pack/src/tiles3d.rs` (`TilesetJson` + quantized GLB) & `photoreal-viewer.html` (`MAX_LOADED_TILES = 220`) |
| **Apple Maps Detailed City Experience (DCE)** | Bridge typologies with towers and cables, marked road surfaces, tunnel portals, and crisp facade material contrast | `earth3d-geom/src/bridge_mesh/*`, `earth3d-geom/src/tunnel_mesh.rs`, `earth3d-ingest/src/tunnels.rs` |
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

### 2.2 Bridges: Typology & Supports From Open Data (`bridges.rs`, `bridge_mesh/`)

No bridge is hand-modelled. Every crossing in every region is assembled from OpenStreetMap (Overpass) and Overture features, then meshed in a bridge-local frame `(right, up, forward)`:

- **Clustering**: ways tagged as bridges are grouped into one structure per crossing (collinear continuation, shared name, lateral overlap); a bridge lying on the prolongation of a structure but not adjoining it is a structure of its own, while two groups of one name whose decks on one `layer` would lie in each other are one structure. The deck width is measured from the ways the structure carries.
- **Typology**: `bridge:structure` (`suspension`, `cable-stayed`, `arch`, `truss`, `beam`) selects the form; the strongest declaration across a structure's ways wins. A suspension, cable-stayed, arch or truss declaration holds for the ways lying on the outline or beside the deck ways that carry it, and for ways named for the bridge or lying on another outline chained to it; the rest of a line running on over the structure forms girder structures of its own. Without a tag, span length and the terrain choose between beam-on-piers, cable-stayed over long water crossings, and arch over deep dry gorges. A water crossing is one unbroken water span between two banks, longer than a girder clears, with water on both sides of the structure; a trestle along a shore or over scattered channels stays beam-on-piers.
- **Supports**: mapped `bridge:support` pylons fix tower positions, count and height; anchorages bound the main cables of suspension bridges. Where no support is mapped, towers are placed by span rules, so the silhouette is generic.
- **Deck & piers**: the deck follows the Terrarium ground profile, meeting grade at both ends and clearing water mid-span, with kerbs, parapets and piers founded at or below ground. A girder bridge whose carriageways bend takes their shared course as its centre line, without the ways of a neighbour running beside it; towers, cables, trusses and arches span the straight axis fitted through the structure, and a straight deck is turned and centred onto the carriageways or tracks it carries where that puts more of them on it. A girder structure whose carriageways or tracks bend without a course in common, and leave the straight deck, is one girder per course: each lies along its longest run of carriageway with the ways running beside it from end to end, and a course that crosses a longer one or the deck of another structure on another `layer`, or loops back onto itself, is left to the slab decks built from the road ribbons, which stack by level. Link ramps set the course only of a structure built for them, and bending ramps that no single deck fits keep a straight girder only where no road ribbons give them decks.
- **Building suppression**: municipal building footprints that duplicate bridge towers, or sit in the deck corridor over water, are removed.
- **River bed carving (`photoreal-viewer.html`)**: DEM samples inside Overture vector water masks are flattened, so bridge-tower artefacts in the elevation data do not protrude through the water.

### 2.3 Tunnels, Approaches & Vent Towers (`tunnel.rs`, `tunnel_mesh.rs`, `tunnels.rs`)

Tunnel portals are placed where tunnel-flagged road segments (OSM `tunnel=*`, Overture segment flags) begin and end, oriented by the segment azimuth, with one bore per tube sized from its tagged lanes. The approach cutting follows the carriageways that leave the mouth:

1. Oriented **stone/concrete headwalls** with arched openings;
2. Twin or single **recessed dark matte bores** (`TUNNEL_BORE_ALPHA = 12`, non-metallic matte shader branch);
3. **Wing walls** tapering to grade beside the approach road;
4. **Ventilation towers** for long river crossings.

### 2.4 Roads (`overture_roads.rs`, `road_mesh/`)

Overture `transportation/segment` centrelines become ribbons with mitred joins, packed as pinned `roads_<n>.glb` tiles. Each segment is cut by the OpenStreetMap ways its `sources` name, and every piece takes that way's `lanes`, `lanes:forward`/`lanes:backward`, `oneway` and `width` tags; a way tagged `lane_markings=no` is painted bare. A way without lane tags takes as many lanes as fit its mapped `width`/`est_width`, else the lanes of the nearest tagged piece of the same named street, class and direction within 250 m along it, and only then its class default; service ways without lane tags are painted without markings. The build log reports the share of each. Same-direction one-way carriageways mapped as separate lane ways and running edge to edge are joined at their shared edge, which is painted as a dashed divider. Duplicate and overlapping parallel ribbons on the same surface are dropped or narrowed. Bridge pieces are seated on the modelled deck of their OSM `layer`, so each deck of a stacked bridge carries its own carriageways; bridge pieces that no ingested structure carries or names among its ways are grouped per crossing (carriageways, cycle and foot ways lying side by side, end to end or across each other) onto one slab deck shaped by their ribbons, whose top lies below every ribbon it carries and whose parapets stand only on its outer boundary, and where such a group runs beside or continues an ingested structure its slab stops at that structure's outline at its deck height; a ground way crossing under a grouped deck that stands less than a storey over the terrain is cut at the deck's edges; tunnel portions are left to the portals, while a road mapped below ground level without a tunnel or cover tag is an open cutting and stays drawn. The viewer drapes ground ribbons onto its own terrain, lifts a seated ribbon onto that terrain wherever its deck lies under it, lowers the ones inside a portal cutting onto its floor, and draws asphalt, edge lines, the tagged number of lane dashes and a centre line between opposing directions procedurally.

---

## 3. S3/R2 Edge Streaming & EFB Offline Pack Sync

`earth3d` separates bulk authoring from lightweight client delivery over plain HTTP Range / S3 / R2 / GitHub Pages static trees:

```text
bucket/
├── data/
│   ├── catalog.json              # GlobalPackCatalog (built packs + candidate presets, hashes, sizes, URLs)
│   ├── coverage_regions.geojson  # Footprint polygon + marker per region, tagged built | candidate
│   └── nyc-manhattan/
│       ├── manifest.json         # Schema-v2 SHA-256 provenance
│       ├── buildings.pmtiles     # Hilbert-ordered MVT v2.1 vector archive
│       ├── landmarks.pmtiles     # MLT v2 building meshes for map engines
│       ├── trees.json            # Overture canopy [lon,lat,elev,rad,seed]
│       └── 3dtiles/
│           ├── tileset.json      # Bounding-region quadtree index
│           └── tiles/*.glb       # Quantized GLB leaves + roads_*/bridges_*/water_* + tunnels.glb
├── styles/<slug>.json            # MapLibre style generated from the region's manifest
├── styles/coverage_globe.json    # Coverage globe style over coverage_regions.geojson
└── coverage-map.html             # Coverage map & offline pack manager
```

- **Online Streaming (`photoreal-viewer.html`)**: Pins global water, bridges, tunnels, and canopy tiles, scores building quadtree leaves by camera frustum + target distance SSE, and enforces an LRU cap (`MAX_LOADED_TILES = 220`).
- **Offline EFB Verification (`coverage-map.html` & `earth3d download-pack`)**: Downloads pack manifests and binary payloads into browser Cache Storage (`earth3d-offline-v2`) or local filesystem directories via atomic `.part` staging, cryptographically verifying `SHA-256` digests via WebCrypto / `sha2` before marking a region `VERIFIED READY`.
