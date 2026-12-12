# GitHub Actions CI/CD & Cloudflare R2

Regions are built in GitHub Actions and served from Cloudflare R2 (or any S3-compatible store). The site on GitHub Pages carries the book, the viewers and the map engine, and streams tiles from the store.

## The region list

[`regions.json`](https://github.com/SokolySystems/earth3d/blob/main/regions.json) declares every published place. An entry is a `slug`, either a preset `region` or a `bbox` (`[west, south, east, north]`), its `sources`, and optionally `clip_polygon`, `min_zoom` / `max_zoom`, `building_meshes` and `serve`:

- `serve: "full"` (default) publishes vector tiles, 3D Tiles, the `.3tz` archive, trees, the viewer page and the manifest;
- `serve: "streaming"` leaves out the `.3tz` archive, the ML export and the viewer page;
- `serve: "vector"` publishes the vector tile archive and the manifest only, for a context region shown on the 2D map.

`building_meshes: true` also writes `landmarks.pmtiles` (`--building-meshes` on a direct build); it adds roughly a kilobyte per building.

Adding a place is adding an entry. `earth3d regions-plan` validates the list and prints the job matrix; `earth3d build-region --from regions.json --slug <slug>` builds an entry with the flags it records. `scripts/check-book-generated.sh` fails if a workflow carries region flags of its own.

## Workflows

- **CI Gate ([`ci.yml`](https://github.com/SokolySystems/earth3d/blob/main/.github/workflows/ci.yml))**: runs `./scripts/ci.sh` on every push to `main` and every pull request (the `scripts/check-*.sh` guards, `cargo fmt --check`, `clippy -D warnings`, `cargo test`, `cargo doc -D missing_docs`, and `#![no_std]` cross-compiles for `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`).
- **One region ([`region.yml`](https://github.com/SokolySystems/earth3d/blob/main/.github/workflows/region.yml))**: builds one region (an entry of the list, or an ad-hoc `bbox` + `slug` + `sources`), verifies it (`earth3d inspect`), estimates its storage cost, copies the tiles of its rehosted city-model layers into the store (`earth3d rehost-city-models`) and publishes it under `<prefix>/<slug>/`. Inputs: `slug`, `bbox`, `sources`, `clip_polygon`, `serve`, `prefix`, `dry_run`. It runs on `workflow_dispatch` and as a reusable workflow (`workflow_call`).
- **All regions ([`build-publish.yml`](https://github.com/SokolySystems/earth3d/blob/main/.github/workflows/build-publish.yml))**: reads the matrix from the region list, runs `region.yml` per region, then one serialised job runs `earth3d publish-catalog`. It runs on pushes to `main` that change `crates/**`, `regions.json`, `Cargo.toml` or these two workflows, and on dispatch with `slugs` (a subset; empty for all), `prefix` and `dry_run`.
- **Site ([`pages.yml`](https://github.com/SokolySystems/earth3d/blob/main/.github/workflows/pages.yml))**: `scripts/build-site-data.sh` copies the published catalog (URLs made absolute) into the site and writes the coverage tables; then the workflow fetches the pinned `maplibre-rs-experimental` bundle into `engine/`, compiles the Rust API docs, builds this book and deploys. It runs on pushes to `main`, on dispatch, and after every run of the all-regions workflow on `main`.

## What a publish does

`earth3d publish` uploads a region's data objects first, `3dtiles/tileset.json` after its tiles and `manifest.json` last, so a reader never finds a document that names missing objects. It then lists `<prefix>/<slug>/` and deletes the objects the publish no longer contains (`--keep-orphans` skips this). Objects live at stable keys that a rebuild overwrites, so tiles and archives are served with `Cache-Control: public, max-age=300` and the documents that point at them (`manifest.json`, `tileset.json`, the catalog, styles) with `max-age=60`.

`earth3d rehost-city-models` runs before the publish for a region with a `Rehost` city-model layer. It walks the publisher's tileset over the region, lists `<prefix>/mirrors/<model id>/<role>/` once and copies only the files that are not there, each one streamed from the publisher into the store without touching the disk, a few at a time. The files keep the publisher's bytes and relative paths, so regions over the same model share them, and are served with `Cache-Control: public, max-age=31536000, immutable`. Only when every file over the region is stored does the region's index name the copy; a copy that fails or reaches `--budget-minutes` leaves the region naming the publisher, and the next run copies the rest. `--copy-to <dir>` writes the same layout into a directory, `--dry-run` only counts. Nothing removes files from `mirrors/`.

`earth3d publish-catalog` lists the store, reads the `manifest.json` of every region directory it finds and compiles the catalog from them; it never edits an earlier catalog, so publishes of different regions cannot drop each other's entries. It uploads `catalog.json` last and removes styles and TileJSON of regions that are gone.

## The published prefix

Everything a client needs is under `<prefix>/` and described by standard formats:

| Path | Format |
|---|---|
| `data/catalog.json` | Index of built regions and candidate presets with the URLs below; schema in `data/catalog.schema.json` (JSON Schema 2020-12) |
| `data/coverage_regions.geojson` | Region footprints and centre points as GeoJSON |
| `<slug>/manifest.json` | Bounds, sources and licences, artifacts with SHA-256, `vector_layers` with their attributes, viewer hints |
| `<slug>/buildings.pmtiles` | PMTiles v3 archive of Mapbox Vector Tiles, read with HTTP range requests |
| `<slug>/landmarks.pmtiles` | For a region with `building_meshes`: PMTiles v3 archive of MapLibre Tiles (MLT v2) with one `landmarks` mesh layer, each building as triangles with its roof, heights relative to the ground, for a map engine with a `mesh` layer |
| `tilejson/<slug>.json` | TileJSON 3.0.0 of that archive (`vector_layers`, bounds, zooms) |
| `styles/<slug>.json` | MapLibre Style Specification document drawing the region |
| `<slug>/3dtiles/tileset.json` | OGC 3D Tiles 1.1 with glTF 2.0 binary content (`KHR_mesh_quantization`) |
| `<slug>/buildings.3tz` | The same tileset as one archive |
| `<slug>/trees.json` | Canopy instances |
| `<slug>/citymodel/<role>/tileset.json` | OGC 3D Tiles index of a published city-model layer over the region |
| `mirrors/<model id>/<role>/` | A rehosted layer's 3D Tiles files as their publisher serves them, shared by the regions over it |

Catalog URLs are absolute when `EARTH3D_PUBLIC_BASE_URL` is set and otherwise relative to the prefix root. `earth3d export-catalog --remote-base <public prefix URL> --regions regions.json` compiles the same bundle over plain HTTP, without store credentials.

## Configuration

Secrets of the `Cloudflare-r2` environment (**Settings → Environments → `Cloudflare-r2`**):

| Secret | Description |
|---|---|
| `R2_ENDPOINT` | `https://<account_id>.r2.cloudflarestorage.com`, or another S3-compatible endpoint |
| `R2_BUCKET` | Bucket name |
| `R2_ACCESS_KEY_ID` | S3 API Access Key ID |
| `R2_SECRET_ACCESS_KEY` | S3 API Secret Access Key |

Repository variables (**Settings → Secrets and variables → Actions → Variables**):

| Variable | Description |
|---|---|
| `EARTH3D_PUBLIC_BASE_URL` | Public URL of the bucket root (custom domain or `r2.dev` address). The site reads `<base>/<prefix>/data/catalog.json`; the catalog's URLs are absolute when it is set |
| `EARTH3D_PREFIX` | Key prefix the site reads; `earth3d` when unset |

Without the secrets, `region.yml` verifies the build and prints the upload plan, and the catalog job is skipped. Without `EARTH3D_PUBLIC_BASE_URL`, or when the store's CORS policy does not admit the site's origin, or the published catalog is unreachable or lists no built region, the site build falls back to building every entry of the region list and hosting the tiles on GitHub Pages; the job summary states which mode ran.

**CORS.** Browsers fetch the catalog, manifests, tilesets and tile ranges from the store's origin, so the bucket's CORS policy must allow `GET` and `HEAD` with the `Range` request header, and expose `Content-Length`, `Content-Range` and `ETag`, for every origin that embeds the data (the Pages site, local previews, other engines' hosts). That policy is a setting of the bucket.

## Calling the workflow from another repository

Another repository publishes its own regions to its own bucket by calling `region.yml`. It keeps its store secrets in an environment (named by the `environment` input) or passes them with `secrets: inherit`:

```yaml
jobs:
  region:
    uses: SokolySystems/earth3d/.github/workflows/region.yml@main
    with:
      tool_repository: SokolySystems/earth3d
      tool_ref: main
      slug: my-town
      bbox: "4.465,51.903,4.500,51.925"
      sources: overture,water,trees,bridges,tunnels,roads,dem,imagery
      prefix: tiles
      environment: my-store
    secrets: inherit
```

With `regions_file`, and without `bbox`, the workflow builds the `slug` entry of a region list in the calling repository. After the regions are published, `earth3d publish-catalog` against the same bucket and prefix writes the catalog for them.

## Hybrid R2 + IPFS Distribution

- **Real-time streaming (`PMTiles` + `3D Tiles`)**: Served from Cloudflare R2 (`$0.015/GB/mo`, zero egress fees, edge-cached HTTP `206` Range requests).
- **Bulk offline archives & ODbL sharing**: Regional `.pmtiles` and `.3tz` bundles can be pinned on Kubo / IPFS Cluster with deterministic chunking (`--cid-version=1 --raw-leaves --chunker=size-1048576`) via `earth3d publish --ipfs-api ...`.
