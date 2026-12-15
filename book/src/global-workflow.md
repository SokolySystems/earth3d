# Mechanic Workflow for Expanding Worldwide

To scale `earth3d` reliably from New York City to every urban corridor on Earth without bespoke fragile scripts, every new city follows the **5-stage mechanic pipeline** below.

## Stage 1 — Scout & Classify (`L0`–`L4`)

1. Run `cargo run -p earth3d-cli -- coverage` to list the preset regions and their readiness. Registered city models are not in that list; they are the entries of `crates/earth3d-core/src/coverage/city_model.rs`.
2. Verify upstream open data availability and copyleft/public-domain compatibility (`ODbL-1.0`, `CC-BY-4.0`, `CC0`, or municipal open terms):
   - **Buildings (`Tier 0`..`Tier 3`)**: Always start from **Overture Maps** (`overture` source via STAC GeoParquet Range requests) for global baseline footprints and `building_part`s, then add municipal LoD2 if the city is `L3`: `3dbag` in `--sources` anywhere in the Netherlands, `plateau` anywhere in Japan that Project PLATEAU has published, or local CityGML (`--citygml`) / CityJSON (`--cityjson`) files, whose declared coordinate reference system is honoured.
   - **Aerial Orthophoto**: The build picks verified open imagery for the region from the per-country registry in `crates/earth3d-core/src/coverage/imagery.rs` (`USGSImageryOnly` for the US, `PDOK Luchtfoto` for the Netherlands, GSI `seamlessphoto` for Japan, over the global 10 m EOX Sentinel-2 cloudless 2016 mosaic) and records it in the manifest's `viewer` hints. To cover a new country, add its openly licensed, CORS-enabled `{z}/{x}/{y}` endpoint there; regions without one are drawn from the global mosaic alone, which shows city blocks but not individual roofs or lanes.
   - **Published City Models & Photomeshes**: With `city-model` in `--sources`, the viewer can display an open 3D Tiles service. For meshes on the scene’s sea-level datum, `generated_fallback` signals that the pack also contains a generated scene for uncovered ground. Ellipsoidal meshes require exclusive coverage until their heights are reconciled. Entries live in `crates/earth3d-core/src/coverage/city_model.rs`: the coverage box, the licence and credit line as the publisher states them, the page that states them, the height convention, and one tileset URL per role (`buildings`, `bridges`, `trees`, or `mesh` for a whole-scene photomesh) with an `error_scale` (1.0 unless the layer looks soft in the viewer because its publisher's geometric errors understate its coarseness). Object layers (`buildings`, `bridges`, `trees`) are `Mirror`: their binary glTF 2.0 tiles are converted and published with the region, which is what lets the build drop the generated features they cover. A `mesh` layer is too large to convert, so the region stores only an index of it and its delivery says whose server the tiles come from: `Rehost` copies the publisher's files byte for byte into the store (`earth3d rehost-city-models`, once per model, shared by every region over it), `Upstream` leaves them on the publisher's CORS-enabled server. A photomesh streamed only as an Esri I3S scene layer (an ArcGIS `SceneServer`) is registered with `format: CityModelFormat::I3s`, its `…/SceneServer/layers/0` address as the tileset URL and `Mirror` delivery: the build rewrites the nodes over the region as glTF tiles and publishes them with the region, about 8.4 GB and 78,000 objects per km² for a 2 cm capture, so keep such regions small. Size a box before registering it: `cargo run -p earth3d-cli -- scene-layer-estimate --url <layer> --bbox W,S,E,N` counts the tiles the layer holds over the box and converts a sample of them to estimate what the mirror would weigh, or names what in the layer the mirror does not read. The mirror reads integrated-mesh layers in WGS 84 degrees or Web Mercator that offer uncompressed geometry and JPEG textures, and names what it found otherwise. To add a city:
     1. **Find the service.** The publisher's dataset page states the licence and credit; the `tileset.json` address is often only in the layer list of the city's own 3D viewer or geoportal. A layer list often gives the service's directory; the entry needs the `tileset.json` inside it. Fetching that document is enough before going further: the live check in step 6 walks to a leaf tile, reads it (`b3dm` and `glb` tiles are both drawn) and prints the root extent in degrees. `reference` is the page that states the terms, even when the address comes from another page; prefer a record address the publisher keeps stable.
     2. **Add the entry** to `city_model.rs` and to `CITY_MODEL_SOURCES`. Name the id `<city>-<dataset>` with the dataset's year when the publisher gives it one, and give the entry a doc comment like its neighbours'. The coverage box is the root tile's extent in degrees to three decimals (the root volume is written in radians), or the city's real extent when a stray tile stretches the root. Give the licence by name. The `attribution` string is the source note shown in the viewer: keep the publisher's wording verbatim, even where it is generic, and add whatever the licence text itself requires there. Read the licence text before choosing a delivery; a licence you could not read is not grounds for `Rehost`. Choose `Rehost` for a mesh whose licence allows redistribution, `Upstream` only when it does not and the server allows cross-origin reads. For heights, start with `SeaLevelOnEllipsoid` and let the live check confirm it; `Ellipsoidal` is for a mesh whose ground sits a geoid's distance from the terrain. Start `error_scale` at 1.0; it is tuned by a maintainer once the region is published and can be looked at. A `ground` role can be registered but region builds do not take it.
     3. **Add a region** to `regions.json` inside the coverage. Include `overture`, `water` and `roads` alongside `city-model` for a generated fallback. Include `dem` where the fallback needs terrain elevations.
     4. **Add the credit** to `ATTRIBUTION.md` and `book/src/credits.md` with a link to the `reference` page, and the licence to `book/src/licensing.md`; `scripts/check-city-model-credits.sh` fails when a registered source is missing from the first two. Add a test beside the others in `coverage/city_model/tests.rs` that pins the phrases the licence requires in the credit.
     5. **Run the offline tests**: `cargo test -p earth3d-core city_model` and `cargo test -p earth3d-cli -p earth3d-publish` (the second holds the test that every region asking for `city-model` lies inside a registered coverage). They reject entries without terms, https tilesets or a height convention the scene can place.
     6. **Run the live check**: `cargo run -p earth3d-cli -- city-models-check --id <id>`. It asks the publisher's service what the offline tests cannot see (that the tileset and a leaf tile read, cross-origin access, which an `Upstream` layer must have and a `Rehost` layer needs only until its copy is whole, the coverage box against the root tile, a mesh's heights) and exits non-zero on any failed check. Read the lines as well as the exit code: a `not judged` line (a height beyond 60° latitude, or a `Rehost` layer whose publisher refuses other origins) passes without having been confirmed. Leave out `--cache-dir` so a cached answer cannot stand in for a dead address. A pull request that changes the registry runs the same check on every registered source (the `City models` workflow).

     Before opening the pull request, run `./scripts/ci.sh`, which is what CI runs (formatting, lints, tests, the guard scripts). A contribution ends there. Copying a `Rehost` mesh into the store (`rehost-city-models`) happens in the publish workflow after the pull request merges; `--dry-run` on a local build lists what it would copy.
   - **Roads, Water, Bridges, Tunnels & Trees**: Enable `roads,water,bridges,tunnels,trees` in `--sources` to add Overture `transportation/segment` road ribbons (`roads_*.glb`), Overture `base/water` vector polygons (`water_*.glb`), trees (`trees.json`) placed where Overture `base/land` maps a tree or a tree row and scattered over its woods, over `base/land_use` parks, gardens and cemeteries (lawns, pitches and plazas mapped inside them stay bare) and over `base/land_cover` forest cover, and bridges and tunnel portals derived from OpenStreetMap and Overture tags (`bridges_*.glb`, `tunnels.glb`). Nothing is entered by hand per city. See [**EPS-1 Photorealism Standard**](./photorealism-standard.md) for the full fidelity spec.

### Optional local landmarks

Run `earth3d pack-landmark --coarse far.glb --fine near.glb --origin 24.95945,60.16715,19 --error-m 2 --out-dir wheel` beside a local region manifest. Add `{"role":"landmark","tileset":"wheel/tileset.json","error_scale":4}` to its `viewer.city_model` array before signing. The viewer lights the model with the scene and masks it under resident survey coverage. Use a generated scene without a duplicate building at the anchor. This layer is for local preview and needs separate license and packaging review for redistribution.

Both inputs must use the same anchor and local axes (east, up, south in metres). Supply the longitude, latitude and height in the scene’s datum, and a conservative coarse error in metres. Use self-contained indexed triangles with float positions and normals, opaque base colours and common roughness, metallic and sidedness. The default batches the parts into one quantized primitive. For repeated mesh nodes with positive scales and no shear, `--instances` keeps up to 64 prototypes and requires a viewer with `EXT_mesh_gpu_instancing`. The optional `scripts/build-harbour-wheel.mjs` example uses Vork only for authoring the two inputs.

## Stage 2 — Add the Place to the Region List

Any place builds directly from `--bbox W,S,E,N --slug <slug>`. To have it built and published by the workflows, add one entry to `regions.json` (slug, `bbox` or preset `region`, `sources`, optional `clip_polygon`); `earth3d regions-plan` validates the list and `earth3d build-region --from regions.json --slug <slug>` builds the entry. See [CI/CD & R2](./ci-and-r2.md).

A preset is optional. Add a recurring corridor to `GLOBAL_COVERAGE_CATALOG` in `crates/earth3d-core/src/coverage.rs` (`#![no_std]` + `alloc`) and optional clipping hull in `crates/earth3d-core/src/manifest.rs`. Both `earth3d coverage` and `earth3d build-region --region <slug>` read from the same canonical Rust registry.

## Stage 3 — Mechanically Build Corridor (`--clip-polygon`) or Concentric Rings

Either clip a whole island/metro cleanly with `--clip-polygon` (with `water,trees,bridges`) or split ultra-dense metros into hero + outer rings so deployed artifacts fit cleanly in GitHub Pages and GPU budgets:

```bash
# Single-command whole corridor build (Manhattan)
./target/release/earth3d build-region \
  --region nyc-manhattan \
  --clip-polygon manhattan-corridor \
  --sources overture,nyc-opendata,nyc-citygml,water,trees,bridges,tunnels,roads,dem,imagery \
  --cache-dir cache \
  --out-dir dist/nyc-manhattan

# Alternative: Outer Skyline Context Ring (`--exclude-bbox` + `--min-height`)
./target/release/earth3d build-region \
  --region nyc-harbor \
  --exclude-bbox -74.022,40.698,-73.988,40.730 \
  --min-height 16 \
  --sources overture,nyc-opendata,water,bridges,dem,imagery \
  --cache-dir cache \
  --out-dir dist/nyc-context
```

The same command builds an LoD2 city elsewhere, with no preset and no manual downloads:

```bash
# Central Rotterdam: 3DBAG LoD2 + Overture + PDOK orthophoto
./target/release/earth3d build-region \
  --bbox 4.465,51.903,4.500,51.925 --slug rotterdam-centre \
  --sources overture,3dbag,water,trees,bridges,tunnels,roads,dem,imagery \
  --cache-dir cache \
  --out-dir dist/rotterdam-centre
```

For other LoD2 cities, pass downloaded files with `--cityjson <file>` or `--citygml <file>` (repeatable) to the same command.

## Stage 4 — Automated Quality & Determinism Gates

Every PR and local iteration runs the same deterministic checks before shipping:

```bash
./scripts/check-structure.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo check -p earth3d-core --no-default-features --target wasm32-unknown-unknown
earth3d inspect --pmtiles dist/<slug>/buildings.pmtiles
earth3d inspect --tz dist/<slug>/buildings.3tz
```

## Stage 5 — Publish S3 Catalog, Verify Offline Pack & Promote Tier

1. Publish the region to **Cloudflare R2** / S3 and recompile the catalog, the coverage GeoJSON and one MapLibre style and TileJSON per built region from the manifests in the store (the `build-publish.yml` workflow runs both for every entry of the region list):
   ```bash
   earth3d publish --dist dist/<slug> --r2-endpoint "$R2_ENDPOINT" --r2-bucket "$R2_BUCKET" --r2-prefix earth3d --verify
   earth3d publish-catalog --r2-endpoint "$R2_ENDPOINT" --r2-bucket "$R2_BUCKET" --r2-prefix earth3d --base-url https://cdn.example.com/earth3d --out-dir catalog-out
   earth3d download-pack --catalog https://cdn.example.com/earth3d/data/catalog.json --region <slug> --out-dir ./offline_packs/<slug>
   ```
   For a MapLibre client, add `--scope vector` to install only MVT or `--scope compact` to include MLT building meshes when the catalog offers them. These modes store archives by digest and switch the local manifest only after verification. Read the active filenames from `manifest.json`. Older archives remain available for reuse. Terrain and imagery require separate sources. The default `--scope full` requires all manifest artifacts, including research exports.

   For an offline MapLibre site, install packs into `site/data/<slug>` and run `earth3d export-catalog --dist site/data --out-dir site --offline`. The regional styles use local vectors, and the globe shows coverage without a remote basemap. Only archives in the active manifest are advertised. Loose tilesets and tree sidecars are excluded. Serve the site with HTTP Range support and supply the renderer locally.

   For a self-hosted static site, `earth3d export-catalog --dist dist --out-dir site_out --base-url <site URL> --pack-prefix data` writes the same bundle from built directories.
2. Open `photoreal-viewer.html?region=<slug>`; it reads bounds, imagery and camera presets from the region's `manifest.json`. Step through the generated presets and check console errors, roads, bridges, tunnel portals, and water shorelines.
3. Promote the region's `ReadinessLevel` in `GLOBAL_COVERAGE_CATALOG` (e.g. `L2 -> L3` or `L3 -> L4`) ; the coverage tables and map regenerate from the catalog on the next site build.

### Signed offline maps

Use `sign-release` for generated MapLibre archives and authored instanced landmarks. Review the grants for **all inputs** to each layer before signing. The publisher supplies a policy like this one, replacing the placeholders with the SHA-256 of the exact `manifest.json` bytes and RFC 3339 timestamps.

```json
{
  "region_id": "example",
  "revision": 1,
  "manifest_sha256": "<hex>",
  "valid_from": "<start>",
  "expires": "<end>",
  "layers": {
    "buildings.pmtiles": {"origin":"generated","uses":["offline"],"share_alike":true},
    "landmarks.pmtiles": {"origin":"generated","uses":["offline"],"share_alike":true}
  }
}
```

Omitted uses are denied. The policy distinguishes `stream`, `cache`, `offline`, `redistribute`, `peer_share`, `derive` and `ml_use`. Peer distribution also requires `redistribute` and separate user consent. No sharing service starts during installation. External photomesh is outside this format.

To include a locally authored landmark, run `pack-landmark --instances` with `--out-dir dist/example/landmarks/harbour-wheel` in a fresh build. Run `earth3d register-landmark --dist dist/example --id harbour-wheel --license "$LICENSE" --reference "$SOURCE" --credit "$CREDIT"` before signing. Use the resulting manifest hash in the policy. Grant `offline` separately for `landmarks/harbour-wheel/tileset.json`, `landmarks/harbour-wheel/coarse.glb` and optionally `landmarks/harbour-wheel/fine.glb`. Use the generated origin and specify the reviewed share-alike requirement for each file. Publish the authorized files at those exact paths.

Use `--scope silhouette` for vectors with authorized coarse landmarks, `city` for vectors, MLT and all authorized landmark levels, or `detailed` to include terrain and imagery as well. The `vector`, `compact` and `scenery` scopes omit landmarks. In a native client, enumerate `OpenMap::landmark_ids()` and load by ID with `landmark_blocking(id, encoded_byte_limit)`. It returns only the coarse representation if fine detail is unselected or exceeds the remaining budget. Use the supplied buffers directly. The relative GLB names in the index are logical labels within the signed selection.

Keep the Ed25519 PKCS#8 DER private key outside all published directories. Serve `release.json` alongside its authorized archives. Distribute local trust files through an independent trusted channel. For example, `keys/example.json` contains `{"region_id":"example","min_revision":1,"keys":["<raw public key hex>"]}`. Rotate by adding a second key, then remove retired keys. Increase the revision whenever the signed content changes.

```bash
earth3d sign-release --dist dist/example --policy policy.json --key private/publisher.der
earth3d install-release --release dist/example/release.json --trust keys/example.json --region example --scope compact --out-dir site/data/example
earth3d verify-release --trust keys/example.json --region example --out-dir site/data/example
earth3d export-catalog --offline --trust-dir keys --dist site/data --out-dir site
```

A release can also come from an HTTPS URL. The default signed scope requires the vector archive. Compact requires both offline grants. Use a dedicated install directory per region. To reproduce an expired release in a separate directory, pass its exact `--pin <release_id>`. Pins still require an active key and the minimum trusted revision. Expiry controls new installs. Offline verification uses local trust and rechecks all selected bytes. An export without `--trust-dir` does not verify signatures.

### Signed HTTPS delivery

Use a fresh directory per snapshot and a dedicated store prefix with one publisher. The digest layout needs a compatible client and a new signed revision. Review the entire manifest and policy for public disclosure. Every delivered layer needs explicit `offline`, `cache` and `redistribute` grants. Use this layout only for objects suitable for one year of public caching. Peer sharing has its own grant.

```bash
earth3d sign-release --dist dist/example --policy policy.json --key private/publisher.der --delivery-dir snapshot-example
earth3d publish-release --delivery-dir snapshot-example --trust keys/example.json --region example --r2-endpoint "$R2_ENDPOINT" --r2-bucket "$R2_BUCKET" --r2-prefix earth3d
```

The second command verifies the local snapshot and prints the planned keys offline. Add `--apply` to publish using `R2_ACCESS_KEY_ID` and `R2_SECRET_ACCESS_KEY` with list, read and write access. The publisher checks the current signed revision, uploads missing or changed objects, then replaces `earth3d/example/release.json`. Keep older objects available for clients finishing downloads. The command never deletes them. Serialize publishers externally because the version check and final write are separate operations.

Point library clients at the direct HTTPS prefix, such as `https://cdn.example.com/earth3d`. Configure the CDN to revalidate `release.json`, honor byte ranges and preserve archive bytes. The library rejects redirects. Keep one `Library` instance for the session to reuse connections and revalidate signed metadata with ETags. The client checks signatures, trust and expiry on reuse.

Add `--traffic` to `earth3d library` to write a JSON summary to stderr while keeping stdout available for data. Supply both `--usd-per-million-gets` and `--usd-per-gb` (decimal GB) to estimate delivery cost. Add `--flight-hours` for cost per hour. The CLI reports one command and `Library::delivery_traffic()` covers one library instance. Estimates use logical publisher GETs and body bytes read, including partial reads. Mirror traffic is reported separately. Headers, internal retries, unread bytes, storage, free tiers and origin charges are outside this estimate.

### Bundled Earth

Build a read-only visual base separately from regional subscriptions. Use the [NOAA ETOPO 2022 surface GeoTIFF, 60 arc seconds](https://www.ngdc.noaa.gov/mgg/global/relief/ETOPO2022/data/60s/60s_surface_elev_gtif/ETOPO_2022_v1_60s_N90W180_surface.tif) and [NASA Earth Observatory Blue Marble, June 2004 base JPEG](https://assets.science.nasa.gov/content/dam/science/esd/eo/images/bmng/bmng-base/june/world.200406.3x21600x10800.jpg). The builder checks their SHA-256 digests and uses local GDAL tools with the PROJ EGM2008 and EGM96 grids. The game needs only the signed installation and an independent trust file.

```bash
earth3d build-earth --etopo ETOPO_2022_v1_60s_N90W180_surface.tif --blue-marble world.200406.3x21600x10800.jpg --max-zoom 6 --out-dir dist/base-earth
```

For finer coastlines, lake contours and glaciers, add `--natural-earth <directory>` with the original [land](https://naturalearth.s3.amazonaws.com/10m_physical/ne_10m_land.zip), [lakes](https://naturalearth.s3.amazonaws.com/10m_physical/ne_10m_lakes.zip) and [glaciated areas](https://naturalearth.s3.amazonaws.com/10m_physical/ne_10m_glaciated_areas.zip) ZIPs. Keep their filenames intact. This option needs `ogr2ogr` at build time and a separate offline grant for `cover.pmtiles`. The z9 mask stores four 2-bit classes per grayscale PNG texel. Decode with `earth3d_core::ground::Cover::samples` before filtering.

For land materials, combine `--natural-earth` with `--modis <file>` using the [2021 T1 GeoTIFF from Rolf Simoes’s MODIS mosaic](https://zenodo.org/records/8367523/files/lc_mcd12q1v061.t1_c_500m_s_20210101_20211231_go_epsg.4326_v20230818.tif?download=1). Preserve the attribution and [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) terms for the reprojected `igbp.pmtiles` layer, with its own `offline` grant and `"share_alike": true`.

Follow the signing workflow above with region `base-earth`, reviewed grants for `terrain.pmtiles` and `imagery.pmtiles`, and `install-release --scope ground`. Keep the installed directory outside the writable library. Review [NOAA source terms and citation](https://www.ncei.noaa.gov/products/etopo-global-relief-model) and [NASA media guidance](https://www.nasa.gov/nasa-brand-center/images-and-media/) before distribution. Display the signed attribution. Offline use and redistribution are separate permissions.

Open the installation once with `OpenMap::bundled_blocking` or Simulate’s `BaseEarth::open_blocking`. Use `at_blocking` before a flight is selected and `flight_blocking` to fill gaps in regional ground under the same raster budget. The base covers Web Mercator up to about 85.05° latitude. It clamps negative heights to sea level. Keep runway, collision and navigation queries on independent simulator data.

### Shared offline library

Applications under one OS user can share a library. The CLI uses `~/Library/Application Support/earth3d` on macOS, `%LOCALAPPDATA%/earth3d` on Windows and `$XDG_DATA_HOME/earth3d` (default `~/.local/share/earth3d`) elsewhere. Override this with `library --root <directory>`. Supply independent region trust files in `keys/` under that root or pass `--trust-dir`. Keep private surveys, transient cache data and bundled assets outside the managed store. App names separate references. Access control relies on OS permissions.

```bash
earth3d library plan --app viewer --region example --scope compact --publisher dist
earth3d library subscribe --app viewer --region example --scope compact --publisher dist
earth3d library want --app simulator --region example --scope vector
earth3d library refresh --app simulator --offline
earth3d library interests --app simulator
earth3d library refresh --app viewer --publisher dist
earth3d library status
earth3d library status --app viewer
earth3d library remove --app viewer --region example
earth3d library purge
```

Use `want` to save a target without downloading. `interests` shows pending requests alongside the active tiers that `list` reports. Offline refresh selects the newest complete, locally available revision accepted by the calling app’s trust policy for each target. A local miss keeps the current selection and target. Use `subscribe --from-app <app>` to choose a specific donor.

The publisher base contains `<region>/release.json` and its archives. An admitted publisher transfer saves its requested tier before fetching missing payloads. To resume even a first install, repeat `refresh --app <app> --publisher <base> --transfer-bytes <n>`. The allowance covers all regions in the call. If a fresh allowance is below `next_bytes`, increase it to fit the next signed range or whole archive. Removal clears both the target and the active reference.

Use `library quota --bytes <n>` to limit archive bytes across applications. Allow room for staging updates. The limit excludes control files and filesystem overhead. Use `status --app <app>` to estimate which archive bytes would become eligible for purge. A region’s `exclusive_bytes` excludes files used by any other region or application. The app total counts each archive once across all its regions. `missing_objects` counts absent files only. Use `open` to verify integrity. Removal drops references. Explicit purge also discards paused transfers, and open readers may delay disk recovery.

Run the Simulate resource panel from the repository root. Choose a region, select a layer set and press **Use local copy** to verify and reuse available archives. A missing layer leaves a queued request. **Remove** asks for confirmation and leaves files in the shared store.

```bash
SIMULATE_EARTH3D_ROOT=/path/to/library SIMULATE_EARTH3D_TRUST=/path/to/keys \
  cargo run --manifest-path integrations/simulate/Cargo.toml --example world_resources
```

Set `SIMULATE_EARTH3D_INDEX` to a local directory of signed `<region>/release.json` files to list uninstalled regions. Pack sizes include reusable bytes. Set `SIMULATE_EARTH3D_PUBLISHER` to a publisher directory or HTTPS base to enable **Download**. Each manual download or automatic step permits up to `SIMULATE_EARTH3D_TRANSFER_BYTES` archive bytes (default 64 MiB) plus release metadata. Retry a paused manual download to continue. A defined `SIMULATE_OFFLINE_SCENERY` disables publisher access.

For a sustained limit, set `SIMULATE_EARTH3D_DOWNLOAD_BYTES_PER_SECOND` to a positive integer in the panel host. For example, `250000` allows 2 Mbps. The shared library paces reads of whole and partial HTTP archive bodies with up to 16 KiB of idle credit. Network buffers can read ahead. Signed metadata, local files and NAS traffic have separate controls.

In an embedded host, configure `Library::with_download_limit` before sharing the library with the worker. Keep one `FlightDownloads::new(&library, target_frame_duration)` for the flight. Call `after_frame(&scene, work_duration)` once per frame or stereo pair. Include GPU work and exclude presentation waits. The controller requests 0.5 Mbps under pressure and recovers to at most 5 Mbps within the user limit. Dropping it restores the user limit. It grants no download permission.

Choose **Keep updated** to download the selected region and layer set and allow repeated steps while the panel runs. Use an absolute publisher directory or HTTPS base. The panel checks on opening and every six hours, resuming incomplete transfers between checks. The byte allowance resets each step. **Stop auto updates** works offline and keeps installed data. A manual layer request replaces the region’s automatic preference. Changing the publisher requires opting in again.

For automatic downloads via a private NAS, build the panel with `--features lan`. Enroll both devices with `earth3d-mirror pair --listen` and `pair --connect`, checking that the codes match before approving on both. On the NAS use `layers` and `serve --help` to grant specific peers and layers for a bounded session. On the client, if the NAS was enrolled as `nas`, run `earth3d-mirror prefer --app simulate --peer nas --connect 192.168.1.10:8090 --allow-lan` with the actual **serve** address. The panel reads `~/.earth3d-mirror` by default. Set `SIMULATE_EARTH3D_MIRROR_STATE` to match a custom client `--state` directory.

This choice covers all Simulate regions with **Keep updated** enabled. The NAS sees the client IP and requested hashes for eligible layers. The client does not serve data. The publisher still provides signed metadata and missing blocks. Use `earth3d-mirror --offline direct --app simulate` to stop automatic NAS requests or `earth3d-mirror --offline forget --peer nas` to revoke the device.

Open **Coverage** to select a signed region outline, zoom in, then choose **Manage** to change layers. Supply a local GeoJSON LineString or Feature with `SIMULATE_EARTH3D_ROUTE` to check a flight. **Ground** and **Buildings** show separate centreline gaps. Cyan shows signed pack extents and amber marks gaps. Forecasts and buildings describe extents only.

For a bundled fallback in the panel, set `SIMULATE_BASE_EARTH` to the installation directory and `SIMULATE_BASE_TRUST` to its independent trust file. The base stays outside the shared storage quota.

When ground packs cover the route or a base is configured, choose **Check Tiles** to decode the flight’s selected terrain and imagery locally. The worker uses a 64 MiB raster budget by default and releases the temporary catalog when done. After a successful check, green marks regional coverage and amber labelled **Base** marks gaps filled by the bundle. Gray means the check failed. The check samples both layers at intervals up to 2 km on the centreline using the selected zooms. Reload after external changes.

**Offline** checks the installed archives. With a local index, **Show plan** estimates missing bytes and coverage within the disk quota. **Install route** requires publisher access. Repeat it to resume a paused transfer. The host can pass its EFB plan to `ResourcePanel::load_flight` directly. Waypoints stay local. Archive requests may reveal which regions were selected.

For native clients, create `earth3d_publish::library::Library::new(root, trust_dir)`. Call `open_blocking(app, region)` on an I/O worker once per map revision and share the returned `OpenMap`. Mount `documents()` at a local virtual origin, resolve exact archive paths with `archive_for_path`, and fill caller-owned buffers with `read_range_blocking(kind, offset, buffer)`. Display the attribution from `verified().manifest()`. Keep the snapshot for in-flight reads when switching revisions. The CLI equivalents `library open` and `library read` reopen and verify a selection per invocation.
