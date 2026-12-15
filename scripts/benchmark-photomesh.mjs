// Exercise the viewer with adjacent City of Helsinki 3D mesh 2024 tiles (CC BY 4.0).
// npm install --prefix target/survey --ignore-scripts playwright-core three@0.172.0 3d-tiles-renderer@0.5.4
// target/release/earth3d build-region --bbox=24.945,60.165,24.960,60.173 --slug helsinki-port \
//   --sources overture,city-model,water,dem --out-dir target/survey/data/helsinki-port
// node scripts/benchmark-photomesh.mjs target/survey --prepare [--detail]
// --prepare fetches missing samples. Omit it to repeat without network requests.
import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";

const site = resolve(process.argv[2] || "target/survey");
const { chromium } = createRequire(join(site, "package.json"))("playwright-core");
const root = join(site, "data/helsinki-port");
const manifest = JSON.parse(readFileSync(join(root, "manifest.json")));
const source = manifest.viewer.city_model.find((l) => l.role === "mesh");
assert(source.generated_fallback && source.source === "helsinki-3d-mesh-2024");
const index = JSON.parse(readFileSync(join(root, source.tileset)));
const samples = new Map();
const detailed = process.argv.includes("--detail");
const prepare = process.argv.includes("--prepare");
const meshBase = "https://kartta.hel.fi/3d/mesh/Helsinki_2024/2/";
const demBase = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/14/";
function local(file, url) {
  const dest = join(site, file);
  if (prepare && !existsSync(dest)) {
    mkdirSync(dirname(dest), { recursive: true });
    const body = execFileSync("curl", ["--fail", "--silent", "--show-error", "--retry", "2", "--max-time", "40", url],
      { maxBuffer: 8 * 1024 * 1024 });
    writeFileSync(dest, body);
  }
  return readFileSync(dest);
}
const elevation = new Map();
for (const x of [9327, 9328]) for (const y of [4741, 4742, 4743]) {
  const url = demBase + x + "/" + y + ".png";
  elevation.set(url, local("dem/" + x + "-" + y + ".png", url));
}
const terrainReads = new Set();
function retain(node, group, depth) {
  assert(!node.transform, "sample requires earth-centred nodes");
  const [w, s, e, n] = node.boundingVolume.region.map((v) => v * 180 / Math.PI);
  const [west, south, east, north] = manifest.bounds;
  if (w >= east || e <= west || n <= south || s >= north) return [];
  const uri = node.content?.uri;
  const coarse = uri?.match(/\/2\/mesh_(56[56])\.b3dm$/)?.[1];
  if (group ? depth === 3 : coarse) {
    if (group) assert.match(uri, /^mesh_\d+\.b3dm$/);
    const file = group ? group + "/" + uri : coarse + ".b3dm";
    const url = group ? meshBase + file : meshBase + "mesh_" + file;
    samples.set(url, local(file, url));
    return [{ ...node, content: { uri: url }, geometricError: 0, children: [] }];
  }
  return (node.children || []).flatMap((child) => retain(child, group, depth + 1));
}
// Exclude coarser ancestors so a missing sibling genuinely exposes the generated ground.
index.root.children = detailed ? [133, 135].flatMap((group) => {
  const doc = JSON.parse(local(group + ".json", meshBase + group + "/tileset.json"));
  return retain(doc.root, group, 0);
}) : retain(index.root, null, 0);
assert.equal(samples.size, detailed ? 16 : 2);
const eastern = (url) => url.includes("/133/") || url.endsWith("_565.b3dm");
const output = join(site, detailed ? "detail" : "coarse");
mkdirSync(output, { recursive: true });
const origin = "http://localhost";
const pngs = {};
const report = { detailed, meshBytes: [...samples.values()].reduce((n,b) => n + b.length, 0), rootRequests: 0, attribution: manifest.attribution, stages: {}, requests: [] };
const errors = [];
let outage = "root";
async function serve(route) {
  const url = new URL(route.request().url());
  const headers = { "Access-Control-Allow-Origin": "*" };
  const send = (body, contentType = "application/octet-stream") => route.fulfill({ body, headers, contentType });
  if (elevation.has(url.href)) {
    terrainReads.add(url.href);
    return send(elevation.get(url.href), "image/png");
  }
  if (samples.has(url.href)) {
    const fail = outage === "east" && eastern(url.pathname);
    report.requests.push([url.pathname, fail ? 503 : 200]);
    if (fail) return route.fulfill({ status: 503, headers });
    return send(samples.get(url.href));
  }
  if (url.origin === "https://cdn.jsdelivr.net") {
    const match = url.pathname.match(/^\/npm\/(three|3d-tiles-renderer)@[\d.]+\/(.+)$/);
    assert(match && !match[2].includes(".."), url.href);
    return send(readFileSync(join(site, "node_modules", match[1], match[2])),
      url.pathname.endsWith(".wasm") ? "application/wasm" : "text/javascript");
  }
  if (url.origin !== origin) return route.abort();
  if (url.pathname === "/") return send(readFileSync("book/photoreal-viewer.html"), "text/html");
  if (url.pathname === "/data/helsinki-port/manifest.json") {
    // Keep the baseline independent of external imagery availability.
    return route.fulfill({ json: { ...manifest, viewer: { ...manifest.viewer, imagery: [] } } });
  }
  if (url.pathname === "/data/helsinki-port/" + source.tileset) {
    report.rootRequests++;
    if (outage === "root") return route.fulfill({ status: 503 });
    return route.fulfill({ json: index });
  }
  if (/^\/data\/helsinki-port\/3dtiles\/[\w./-]+$/.test(url.pathname) && !url.pathname.includes("..")) {
    return send(readFileSync(join(site, url.pathname)));
  }
  return route.fulfill({ status: 404 });
}

// Only the viewer's animation callback is timed. Drain queries outside the
// measured frames, and reject disjoint GPU clocks instead of reporting zeros.
function installFrameTimer() {
  let capture;
  const schedule = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (fn) => schedule((stamp) => {
    if (!capture || fn.name !== "animate") return fn(stamp);
    const { gl, ext, queries } = capture;
    const query = gl.createQuery();
    gl.beginQuery(ext.TIME_ELAPSED_EXT, query);
    try {
      return fn(stamp);
    } finally {
      gl.endQuery(ext.TIME_ELAPSED_EXT);
      queries.push(query);
    }
  });
  window.measureCity = async () => {
    const gl = document.querySelector("#app canvas").getContext("webgl2");
    const ext = gl.getExtension("EXT_disjoint_timer_query_webgl2");
    const queries = [];
    const stamps = [];
    if (ext) {
      gl.getParameter(ext.GPU_DISJOINT_EXT);
      capture = { gl, ext, queries };
    }
    for (let n = 0; n <= 60; n++) stamps.push(await new Promise(schedule));
    capture = null;
    const dt = stamps.slice(1).map((t,i) => t - stamps[i]).sort((a,b) => a-b);
    const report = { frame_p50_ms: dt[29], frame_p95_ms: dt[56], gpu: null };
    if (!ext) return report;
    try {
      if (!queries.length) throw new Error("No viewer frames sampled");
      const ready = () => gl.getQueryParameter(queries.at(-1), gl.QUERY_RESULT_AVAILABLE);
      for (let i = 0; i < 60 && !ready(); i++) await new Promise(schedule);
      if (ready() && !gl.getParameter(ext.GPU_DISJOINT_EXT)) {
        const ms = queries.map((q) => gl.getQueryParameter(q, gl.QUERY_RESULT) / 1e6).sort((a,b) => a-b);
        const percentile = (q) => ms[Math.ceil(ms.length * q) - 1];
        if (ms[0] > 0) report.gpu = { frames: ms.length, p50_ms: percentile(0.5), p95_ms: percentile(0.95) };
      }
    } finally {
      for (const query of queries) gl.deleteQuery(query);
    }
    return report;
  };
}

const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage({ viewport: { width: 960, height: 540 } });
  page.on("pageerror", (e) => { errors.push(e.message); console.error(e.message); });
  page.on("console", (m) => {
    if (/Shader Error|GL_INVALID|INVALID_OPERATION/.test(m.text())) {
      errors.push(m.text());
      console.error(m.text().slice(0, 450));
    }
  });
  await page.route("**/*", serve);
  await page.addInitScript(installFrameTimer);
  await page.goto(origin + "/?tileset=/data/helsinki-port/3dtiles/tileset.json&mesh=off");
  const stats = page.locator("#stats-text");
  async function stage(name, text) {
    await page.waitForFunction((s) => {
      const status = document.querySelector("#stats-text").textContent;
      return status.startsWith("Ready") && /Building tiles: [1-9]/.test(status) && status.includes(s);
    }, text, { timeout: 30000 });
    const timing = await page.evaluate(() => window.measureCity());
    const status = await stats.textContent();
    console.log(name, status);
    report.stages[name] = { status, ...timing };
    pngs[name] = (await page.screenshot({ path: join(output, name + ".png") })).toString("base64");
  }
  await stage("disabled", "generated fallback");
  assert.equal(report.rootRequests, 0);
  await page.getByRole("button", { name: "Photomesh" }).click();
  await stage("missing", "1 failed");
  outage = "east";
  await page.getByRole("button", { name: "Retry mesh" }).click();
  await stage("partial", detailed ? "12 tiles" : "1 tile");
  outage = "none";
  await page.getByRole("button", { name: "Retry mesh" }).click();
  await stage("full", detailed ? "16 tiles" : "2 tiles");
  await page.getByRole("button", { name: "Photomesh" }).click();
  await stage("off", "generated fallback");
  await page.getByRole("button", { name: "Photomesh" }).click();
  await stage("restore", detailed ? "16 tiles" : "2 tiles");
  assert.deepEqual(errors, []);
  assert.equal(report.rootRequests, 2);
  assert.equal(terrainReads.size, elevation.size);
  report.terrainBytes = [...elevation.values()].reduce((n, b) => n + b.length, 0);
  for (const url of samples.keys()) {
    const attempts = report.requests.filter(([path]) => url.endsWith(path));
    assert.deepEqual(attempts.map(([, status]) => status), eastern(url) ? [503, 200] : [200]);
  }
  // The HUD and animated water must not count as evidence of building replacement.
  report.pixels = await page.evaluate(async (pngs) => {
    const ctx = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    ctx.canvas.width = 960;
    ctx.canvas.height = 540;
    const frames = {};
    for (const [name, png] of Object.entries(pngs)) {
      const bitmap = await createImageBitmap(await (await fetch("data:image/png;base64," + png)).blob());
      ctx.drawImage(bitmap, 0, 0);
      frames[name] = ctx.getImageData(0, 0, 960, 540).data;
      bitmap.close();
    }
    const count = (a, b, x, y, w, h) => {
      let changed = 0;
      for (let j = y; j < y + h; j++) {
        for (let i = x; i < x + w; i++) {
          const offset = 4 * (j * 960 + i);
          if ([0, 1, 2].some((c) => Math.abs(frames[a][offset+c] - frames[b][offset+c]) > 24)) changed++;
        }
      }
      return changed;
    };
    const west = [230, 280, 265, 145], east = [505, 155, 93, 46];
    return Object.fromEntries(Object.entries({ west, east }).map(([key, box]) => [key, {
      area: box[2] * box[3],
      first: count("partial", "missing", ...box),
      retry: count("full", "partial", ...box),
      boot: count("disabled", "missing", ...box),
      drift: count("missing", "off", ...box),
      restored: count("full", "restore", ...box),
    }]));
  }, pngs);
  console.log(report.pixels);
  console.log("Full coverage GPU timing (ms)", report.stages.full.gpu);
  const { west, east } = report.pixels;
  for (const region of [west, east]) {
    assert(region.boot < 0.02 * region.area);
    assert(region.drift < 0.02 * region.area);
    assert(region.restored < 0.02 * region.area);
  }
  assert(west.first > 0.5 * west.area && west.retry < 0.02 * west.area);
  assert(east.first < 0.2 * east.area && east.retry > 0.5 * east.area);

  writeFileSync(join(output, "survey.json"), JSON.stringify(report, null, 2));
} finally {
  await browser.close();
}
