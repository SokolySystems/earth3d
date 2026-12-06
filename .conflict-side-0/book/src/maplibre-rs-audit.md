# `maplibre-rs-experimental` Engineering Audit: Shadows, Textures & PBR

This engineering audit inspects [`luofang34/maplibre-rs-experimental`](https://github.com/luofang34/maplibre-rs-experimental) (`main`) to document how close the pure-Rust WebGPU/WebGL2 engine currently is to photorealistic rendering — specifically **sun-cast directional shadows**, **facade/roof textures**, and **3D mesh integration** — and the exact changes needed next.

---

## 1. Directional Sunlight & Shadows

### What Exists Today
- **`maplibre/src/engine/render/gpu/scene_lighting.rs`**: `SceneLighting` exposes `sun_direction: Option<Vector3<f64>>`, `twilight: [f32; 4]`, `moonlight: [f32; 4]`, and `atmosphere: bool`, feeding `daylight_uniform()`.
- **`maplibre/src/engine/render/gpu/shaders/daylight.wgsl.part`**: Computes analytic day/twilight shading (`smoothstep` on `dot(normal, sun)` plus moon/eclipse modulation) for terrain tiles and globe surface.
- **`maplibre/src/engine/render/gpu/shaders/fill_extrusion.vertex.wgsl`**: Computes **analytical single-surface lighting** (`shade_extrusion_color`) in the vertex shader using `dot(normal, light_position.xyz)`, vertical facade gradient attenuation (`pow(elev.roof / 150.0, 0.5)`), and light intensity.
- **`maplibre/src/engine/render/gpu/shaders/fill_extrusion.rs` (`ExtrusionPass::Depth`)**: Already implements an extrusion depth-only pass (`depth_flat` / `depth_globe`) to prevent overdraw transparency artifacts inside overlapping building extrusions.
- **`maplibre/src/engine/render/passes/graph.rs`**: Declares named render-graph passes (`MAIN_PASS`, `SCENE_3D_PASS`, `TRANSLUCENT_PASS`, `DEPTH_COPY`) with explicit topological ordering constraints. Notice the graph doc comments already anticipate a `SUN_DEPTH_COPY` / custom depth writer concept, though no sun shadow-map pass is wired into `main_pass` / `fill_extrusion` yet.

### What Is Missing for Real Cast Shadows
1. **No Directional Shadow-Map Pass**: Buildings do not cast shadows onto the ground/water terrain or onto neighboring towers, nor receive self-shadows from LoD2 setbacks or bridges.
2. **Vertex-Only Extrusion Lighting**: `fill_extrusion.fragment.wgsl` (`main`, `main_flat`) simply outputs `v_color` interpolated from vertex outputs without sampling a shadow map or computing per-pixel PBR Fresnel/specular terms.

### Implementation Path in `maplibre-rs-experimental`
1. **Add `SUN_SHADOW_PASS` before `MAIN_PASS` in `RenderGraph`**:
   - Orthographic (or 2-cascade CSM) directional light frustum aligned to `SceneLighting::sun_direction` (or MapLibre root `light.position`), snapped to shadow texel increments to eliminate shimmer.
   - Render `FillExtrusion` geometry with `ExtrusionPass::Depth` (plus any `SCENE_3D_PASS` meshes) into a `2048×2048` `Depth32Float` shadow texture (`CompareFunction::LessEqual`).
2. **Sample Shadow Map in Fragment Shaders**:
   - Bind the shadow texture + `light_view_proj` uniform to `terrain.fragment.wgsl` and `fill_extrusion.fragment.wgsl`.
   - Apply a 3×3 PCF kernel with slope-scaled normal bias so high-rises cast crisp skyline shadows across Battery Park, streets, piers, rivers, and neighboring rooftops.

---

## 2. Building Facade, Roof & Water Textures

### What Exists Today
- **`ExtrusionPass::PatternColor` (`pattern_main` in `fill_extrusion.fragment.wgsl`)**:
  - Supports a single tileable `pattern_texture` bound per layer (`@group(1) @binding(1)`), mapped in 2D tile-pixel space (`origin_upper` / `origin_lower` + `pattern_size.xy`).
  - `fill_extrusion.vertex.wgsl` switches pattern placement between horizontal roofs (`position`) and walls (`vec2(edge_distance, elev.z * height_factor)`), modulated by `lighting`.
- **Limitation of `PatternColor`**:
  - `fill-extrusion-pattern` expects a pre-registered host image via `addImage(...)` and applies **one pattern across a whole layer**, without per-building `style_id` atlas lookup or world-space aerial ortho projection onto roofs.
  - Water polygons in standard MapLibre styles are flat 2D fills without procedural wave normal perturbation, Fresnel sky reflection, or depth-based water masking.

### Implementation Path for Textured Photorealism in `maplibre-rs-experimental`
1. **Per-Feature PBR Facade Atlas + Roof Aerial Projection**:
   - Pass a feature attribute (`facade_style_id` already emitted by `earth3d` in `buildings.pmtiles`) + roof aerial imagery drape coordinates into `fill_extrusion.fragment.wgsl`.
   - Use **analytic `fwidth()` window/spandrel shaders** or a `texture_2d_array<f32>` PBR atlas (glass / limestone / brick / concrete) on walls (`kind >= 2u`), and sample the underlying high-res aerial raster tile on roofs (`kind == 0u`) — matching what `earth3d`'s WebGL2 PBR viewer currently executes in Three.js!
2. **Animated Water Shader Layer**:
   - Extend MapLibre's water `fill` shader (or terrain coastal mask) with two-octave animated wave normal perturbation, `Schlick` Fresnel sky reflection, and sun specular highlights.

---

## 3. Immediate Native Bridge Path Today: `SCENE_3D_PASS` + `CustomStyleLayer`

`maplibre-rs-experimental` **already provides** `CustomStyleLayer` (`maplibre/src/engine/custom_layer.rs`) executing inside `draw_graph::node::SCENE_3D_PASS` right after `MAIN_PASS` and sharing the depth buffer:

- `CustomLayerContext` hands the host full access to `&wgpu::Device`, `&UploadQueue`, `view_proj: [[f64; 4]; 4]` (reversed-Z `f64`), `ShaderProjectionData` (for seamless Mercator ↔ Globe placement), and physical viewport dimensions.
- **Next milestone for `earth3d`**: Implement an `Earth3dTilesLayer` (`impl CustomStyleLayer`) in Rust + `wgpu` that directly consumes `earth3d-pack`'s `.glb` / `.3tz` tilesets and `BridgeSpec` meshes inside `maplibre-rs-experimental` itself — unifying WebGPU native desktop/iOS/visionOS/WASM rendering with `earth3d`'s LoD2 PBR & shadow pipeline!
