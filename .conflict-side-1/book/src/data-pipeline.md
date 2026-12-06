# Open Data & Geometry Pipeline

## 1. Overture Maps STAC + Block-Cached GeoParquet

`earth3d-ingest` resolves the latest release from `https://stac.overturemaps.org/catalog.json` and intersects `building` and `building_part` STAC items against the target `GeoBbox`.

- **Row-Group Pruning**: Inspects Parquet leaf column statistics (`bbox.xmin`, `bbox.xmax`, `bbox.ymin`, `bbox.ymax`) before downloading column chunks. For `nyc-midtown`, this prunes `256` row groups down to just `4` (`building`) and `2` (`building_part`).
- **Column Projection**: Reads only required columns via `ProjectionMask::roots`, skipping unrelated metadata.
- **256 KiB Aligned Block Range Stream**: `HttpRangeReader` serves `parquet::file::reader::ChunkReader` over disk-and-memory-cached 256 KiB HTTP `Range` blocks (`HttpRangeStream`), avoiding eager read-to-EOF downloads.

## 2. NYC Municipal Sources (`nyc-opendata` & `nyc-citygml`)

- **NYC Open Data Building Footprints (`5zhs-2jue`)**: Paginated Socrata GeoJSON (`within_box(the_geom, max_lat, min_lon, min_lat, max_lon)`), converting `height_roof` and `ground_elevation` from feet (`* 0.3048`) to meters.
- **NYC 3D Building Model (`DA_WISE_GML.zip`)**: Opt-in `--sources ...,nyc-citygml` streams `.gml` members directly from the official NYC CityGML archive and inverse-projects **EPSG:2263** (NAD83 / New York Long Island ftUS Lambert Conformal Conic) into WGS84 in pure Rust (`ny_long_island_ft_to_wgs84`).

## 3. Fusion, Runway Clearance & Enrichment

1. **Parent Suppression**: Any Overture `building` with `has_parts == true` whose ID is referenced by `building_part`s is suppressed so skyscrapers render with accurate stepped setbacks and spires.
2. **Spatial Grid Merge**: A `0.0004°` (~40 m) spatial grid matches Tier 3 Overture footprints to Tier 1 NYC Open Data footprints, upgrading heights and ground elevations without duplicating geometries.
3. **Airport Runway Clearance**: `i_overlay` boolean difference clips/removes encroaching geometries inside built-in NYC metro runway strips (`KLGA`, `KJFK`, `KEWR`, `KTEB`) or custom GeoJSON polygons.
4. **DEM Slope Skirts & Aerial Roof Sampling**:
   - `TerrariumDemSampler` samples elevation around footprint corners and adds a `3.0–10.0 m` subsurface skirt to prevent floating buildings on slopes.
   - `AerialRoofSampler` samples interior points from the region's registered imagery, most detailed layer first, to assign realistic `roof_rgb` values.
