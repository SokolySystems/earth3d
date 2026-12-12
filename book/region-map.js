// Example module for the vendored map engine: engine/index.html?example=../region-map.js
// Shows one built region from data/catalog.json with its generated style and adds a region
// switcher listing every built region. Query: region=<id>, theme=facade|height|tier,
// buildings=mesh to draw the region's building meshes, which needs an engine build that
// decodes MapLibre Tiles; without it the footprints are extruded.

const SITE_ROOT = new URL("./", import.meta.url);
const params = new URLSearchParams(location.search);

// Building colourings; every expression reads attributes of the `buildings` vector layer.
const THEMES = {
  facade: { label: "Facade colour", wall: ["to-color", ["get", "facade_rgb"], "#9aa4b2"], roof: ["to-color", ["get", "roof_rgb"], "#8a9199"] },
  height: {
    label: "Height",
    wall: ["interpolate", ["linear"], ["coalesce", ["get", "height"], 0],
      0, "#1e3a5f", 30, "#2f6f9f", 90, "#3fb6a8", 180, "#f2c14e", 320, "#f08a4b", 500, "#d7263d"],
  },
  tier: {
    label: "Source tier",
    wall: ["match", ["get", "tier"], 0, "#f97316", 1, "#38bdf8", 2, "#22c55e", "#a78bfa"],
  },
};

const absolute = (url, base) => new URL(url, base).href;

// The engine fetches source URLs as given, so URLs relative to the style document are
// resolved here.
function resolveStyleUrls(style, styleUrl) {
  for (const source of Object.values(style.sources ?? {})) {
    if (typeof source.url === "string") {
      source.url = source.url.startsWith("pmtiles://")
        ? "pmtiles://" + absolute(source.url.slice("pmtiles://".length), styleUrl)
        : absolute(source.url, styleUrl);
    }
    if (Array.isArray(source.tiles)) {
      // Template braces must survive, so only relative templates are resolved.
      source.tiles = source.tiles.map((t) => (/^[a-z]+:\/\//i.test(t) ? t : decodeURI(absolute(t, styleUrl))));
    }
    if (typeof source.data === "string") source.data = absolute(source.data, styleUrl);
  }
  return style;
}

// Mesh tiles carry each building's own roof shape, which an extrusion flattens. Their
// features repeat the height and colours of the `buildings` layer but not the source tier,
// so that theme keeps the extrusions.
function meshLayer(base, theme) {
  return {
    id: "buildings-meshes",
    type: "mesh",
    source: "building-meshes",
    "source-layer": "landmarks",
    minzoom: base.minzoom ?? 0,
    paint: { "mesh-color": ["match", ["get", "part"], "roof", theme.roof ?? theme.wall, theme.wall] },
  };
}

// The engine shades walls and roofs as separate parts of an extrusion; the generated style
// carries one standard fill-extrusion layer, split here, or replaced by the region's meshes.
function applyTheme(style, themeId, meshUrl) {
  const theme = THEMES[themeId] ?? THEMES.facade;
  const at = style.layers.findIndex((layer) => layer.id === "buildings");
  if (at < 0) return style;
  const base = style.layers[at];
  if (meshUrl && theme !== THEMES.tier && params.get("buildings") === "mesh") {
    style.sources["building-meshes"] = { type: "vector", url: "pmtiles://" + meshUrl };
    style.layers.splice(at, 1, meshLayer(base, theme));
    return style;
  }
  const part = (id, name, colour) => ({
    ...base,
    id,
    paint: { ...base.paint, "fill-extrusion-part": name, "fill-extrusion-color": colour },
  });
  style.layers.splice(at, 1, part("buildings-walls", "walls", theme.wall), part("buildings-roofs", "roof", theme.roof ?? theme.wall));
  return style;
}

async function fetchJson(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${response.status} ${response.statusText} for ${url}`);
  return response.json();
}

let builtRegions = null;
async function loadBuiltRegions() {
  if (!builtRegions) {
    const catalog = await fetchJson(new URL("data/catalog.json", SITE_ROOT));
    builtRegions = (catalog.entries ?? []).filter((entry) => entry.state === "built" && entry.urls?.style);
  }
  return builtRegions;
}

async function loadRegionStyle(entry, themeId) {
  const styleUrl = absolute(entry.urls.style, SITE_ROOT);
  const meshUrl = entry.urls.mesh_pmtiles && absolute(entry.urls.mesh_pmtiles, SITE_ROOT);
  return applyTheme(resolveStyleUrls(await fetchJson(styleUrl), styleUrl), themeId, meshUrl);
}

const EMPTY_STYLE = {
  version: 8,
  sources: {},
  layers: [{ id: "background", type: "background", paint: { "background-color": "#1d2a3a" } }],
};

let current = { entry: null, theme: params.get("theme") ?? "facade" };

export default async function style() {
  const regions = await loadBuiltRegions();
  // Without ?region= the map opens on a region that also has a 3D tileset to link to.
  current.entry = regions.find((entry) => entry.id === params.get("region"))
    ?? regions.find((entry) => entry.urls.tileset_3d) ?? regions[0] ?? null;
  return current.entry ? loadRegionStyle(current.entry, current.theme) : EMPTY_STYLE;
}

const PANEL_CSS = `
  #region-panel { position: absolute; top: 10px; left: 10px; max-width: calc(100% - 90px); display: flex; flex-wrap: wrap;
    gap: 8px; align-items: center; padding: 8px 10px; border-radius: 8px; background: rgba(11, 14, 20, 0.86);
    color: #e2e8f0; font: 12px/1.3 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
  #region-panel select { background: #161b24; color: #e2e8f0; border: 1px solid rgba(148, 163, 184, 0.35);
    border-radius: 6px; padding: 4px 6px; font: inherit; }
  #region-panel a { color: #22d3ee; text-decoration: none; }
  #region-panel a:hover { text-decoration: underline; }
  #region-panel .facts { color: #94a3b8; }
  #region-credit { position: absolute; left: 0; right: 0; bottom: 0; padding: 2px 8px; background: rgba(11, 14, 20, 0.7);
    color: #cbd5e1; font: 10px/1.4 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
`;

function option(value, label, selected) {
  const el = document.createElement("option");
  el.value = value;
  el.textContent = label;
  el.selected = selected;
  return el;
}

function describe(entry) {
  const built = entry.built ?? {};
  const layers = (built.vector_layers ?? []).filter((id) => id !== "buildings");
  const count = (built.building_count ?? 0).toLocaleString("en-US");
  return `${count} buildings` + (layers.length ? ` · ${layers.join(", ").replaceAll("_", " ")}` : " · buildings only");
}

export async function run(map) {
  const regions = await loadBuiltRegions();
  const css = document.createElement("style");
  css.textContent = PANEL_CSS;
  document.head.append(css);

  const panel = document.createElement("div");
  panel.id = "region-panel";
  const credit = document.createElement("div");
  credit.id = "region-credit";
  document.body.append(panel, credit);
  if (!current.entry) {
    panel.textContent = "No built region in data/catalog.json.";
    return;
  }

  const regionSelect = document.createElement("select");
  regionSelect.title = "Built region";
  for (const entry of regions) regionSelect.append(option(entry.id, entry.name === entry.id ? entry.id : `${entry.name} (${entry.id})`, entry === current.entry));
  const themeSelect = document.createElement("select");
  themeSelect.title = "Building colour";
  for (const [id, theme] of Object.entries(THEMES)) themeSelect.append(option(id, theme.label, id === current.theme));
  const facts = document.createElement("span");
  facts.className = "facts";
  const viewer = document.createElement("a");
  viewer.target = "_blank";
  viewer.rel = "noopener";
  viewer.textContent = "Textured 3D Tiles viewer ↗";
  panel.append(regionSelect, themeSelect, facts, viewer);

  const describeCurrent = () => {
    const { entry } = current;
    facts.textContent = describe(entry);
    credit.textContent = entry.built?.attribution ?? "";
    credit.title = credit.textContent;
    const tileset = entry.urls?.tileset_3d;
    viewer.hidden = !tileset;
    if (tileset) {
      const href = new URL("photoreal-viewer.html", SITE_ROOT);
      href.searchParams.set("tileset", absolute(tileset, SITE_ROOT));
      viewer.href = href.href;
    }
    const here = new URL(location.href);
    here.searchParams.set("region", entry.id);
    here.searchParams.set("theme", current.theme);
    history.replaceState(null, "", here);
  };

  const show = async (moveCamera) => {
    const style = await loadRegionStyle(current.entry, current.theme);
    await map.setStyle(style);
    if (moveCamera) {
      await map.jumpTo({ center: style.center, zoom: style.zoom, pitch: style.pitch, bearing: style.bearing });
    }
    describeCurrent();
  };
  regionSelect.addEventListener("change", () => {
    current.entry = regions.find((entry) => entry.id === regionSelect.value) ?? current.entry;
    show(true).catch((error) => console.error("cannot show region", error));
  });
  themeSelect.addEventListener("change", () => {
    current.theme = themeSelect.value;
    show(false).catch((error) => console.error("cannot restyle region", error));
  });
  describeCurrent();
}
