// Cold WebGPU views in Chrome, with only local building geometry. From the repo root:
//   npm install --prefix target/midtown --ignore-scripts playwright-core
//   scripts/fetch-map-engine.sh target/midtown/engine
//   target/release/earth3d build-region --region nyc-midtown --building-meshes \
//     --sources overture,nyc-opendata,nyc-citygml,dem,imagery --out-dir target/midtown/data/nyc-midtown
//   target/release/earth3d export-catalog --dist target/midtown/data --out-dir target/midtown
//   node scripts/benchmark-midtown.mjs target/midtown target/midtown/engine
import assert from "node:assert/strict";
import { once } from "node:events";
import { createReadStream, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { pipeline } from "node:stream/promises";

const [site, engine, option] = process.argv.slice(2);
const offline = option === "--offline";
assert(site && engine && (!option || offline), "usage: node scripts/benchmark-midtown.mjs <site> <engine> [--offline]");
const { chromium } = createRequire(resolve(site, "package.json"))("playwright-core");
const region = "nyc-midtown";
const catalog = JSON.parse(readFileSync(join(site, "data/catalog.json")));
const entry = catalog.entries.find((e) => e.id === region);
assert(entry?.urls?.pmtiles && (offline || entry.urls.mesh_pmtiles), "build nyc-midtown with --building-meshes");
const stylePath = "/styles/nyc-midtown.json";
const style = JSON.parse(readFileSync(join(site, stylePath)));
if (offline) {
  // Exercise exactly what export-catalog wrote, including any accidental network sources.
  assert.deepEqual(Object.keys(style.sources), ["earth3d"]);
  assert(!style.terrain);
} else {
  // Remote imagery could make a frame look populated even with a broken mesh decoder.
  delete style.terrain;
  style.sources = { earth3d: style.sources.earth3d };
  style.layers = style.layers.filter((l) => ["background", "buildings"].includes(l.id));
}

function localArchive(url) {
  const parsed = new URL(url, "http://localhost/");
  assert.equal(parsed.origin, "http://localhost");
  assert.match(parsed.pathname, /^\/data\/nyc-midtown\/[\w.-]+\.pmtiles$/);
  return parsed.pathname;
}
const vectorPath = localArchive(entry.urls.pmtiles);
const meshPath = entry.urls.mesh_pmtiles && localArchive(entry.urls.mesh_pmtiles);
assert.notEqual(vectorPath, meshPath);
const archives = new Map([vectorPath, meshPath].filter(Boolean).map((path) => {
  const file = join(site, path);
  return [path, { file, size: statSync(file).size }];
}));

async function serve(req, res, reads, fallback) {
  const path = new URL(req.url, "http://localhost").pathname;
  res.setHeader("Cache-Control", "no-store");
  res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
  res.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  if (path === "/favicon.ico") return res.writeHead(204).end();
  if (path === "/data/catalog.json" || path === stylePath) {
    const selected = structuredClone(entry);
    if (fallback) delete selected.urls.mesh_pmtiles;
    const value = path === stylePath ? style : { ...catalog, entries: [selected] };
    return res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify(value));
  }
  if (path === "/benchmark.js") {
    res.setHeader("Content-Type", "text/javascript");
    return res.end(`
      import style, { run } from "./region-map.js";
      export default style;
      export async function runBenchmark(map) {
        await run(map);
        globalThis.benchmarkMap = map;
      }
      export { runBenchmark as run };
    `);
  }
  if (path === "/region-map.js") {
    res.setHeader("Content-Type", "text/javascript");
    return res.end(readFileSync(new URL("../book/region-map.js", import.meta.url)));
  }
  if (/^\/engine\/(index\.html|index\.js|maplibre[\w-]+\.wasm)$/.test(path)) {
    const type = path.endsWith(".html") ? "text/html"
      : path.endsWith(".wasm") ? "application/wasm" : "text/javascript";
    res.setHeader("Content-Type", type);
    return pipeline(createReadStream(join(engine, path.slice(8))), res);
  }
  const archive = archives.get(path);
  assert(archive, "unexpected resource " + path);
  const match = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range);
  assert(match, "expected Range for " + path);
  const start = Number(match[1]);
  const end = Math.min(Number(match[2] || archive.size - 1), archive.size - 1);
  assert(start <= end, "invalid Range");
  const bytes = end - start + 1;
  reads.push({ path, start, end, bytes });
  res.writeHead(206, {
    "Accept-Ranges": "bytes", "Content-Type": "application/vnd.pmtiles",
    "Content-Length": bytes, "Content-Range": "bytes " + start + "-" + end + "/" + archive.size,
  });
  await pipeline(createReadStream(archive.file, { start, end }), res);
}

// Inspect the composited surface. The worker owns the WebGPU canvas, and a successful
// 206 response alone says nothing about whether a worker can decode MLT v2.
async function coverage(page) {
  const png = await page.screenshot({ clip: { x: 320, y: 200, width: 640, height: 400 } });
  return page.evaluate(async (data) => {
    const image = await createImageBitmap(new Blob([data], { type: "image/png" }));
    const ctx = new OffscreenCanvas(image.width, image.height).getContext("2d");
    ctx.drawImage(image, 0, 0);
    image.close();
    const pixels = ctx.getImageData(0, 0, ctx.canvas.width, ctx.canvas.height).data;
    const histogram = new Uint32Array(4096);
    let largest = 0;
    for (let i = 0; i < pixels.length; i += 4) {
      const bin = ((pixels[i] >> 4) << 8) | ((pixels[i + 1] >> 4) << 4) | (pixels[i + 2] >> 4);
      largest = Math.max(largest, ++histogram[bin]);
    }
    return 1 - largest / (pixels.length / 4);
  }, new Uint8Array(png));
}

function report(mode, zoom, phase, samples, fraction) {
  const bytesFor = (path) => samples.filter((r) => r.path === path).reduce((sum, r) => sum + r.bytes, 0);
  const vectorBytes = bytesFor(vectorPath);
  const meshBytes = bytesFor(meshPath);
  assert(fraction > 0.1, mode + " has no visible Midtown geometry at z" + zoom + " " + phase);
  if (phase === "cold") {
    assert(samples.length > 0);
    assert.equal(meshBytes > 0, mode === "mlt", mode + " selected the wrong archive");
  }
  console.log(JSON.stringify({
    mode, zoom, phase, requests: samples.length,
    distinctRanges: new Set(samples.map((r) => [r.path, r.start, r.end].join("/"))).size,
    bodyBytes: vectorBytes + meshBytes, vectorBytes, meshBytes,
    nonDominantPixelFraction: Number(fraction.toFixed(3)),
  }));
}

// Revisit the original camera in the same map. HTTP caching is disabled, so any
// avoided Range traffic comes from the live renderer rather than Chrome's disk cache.
async function turnAndReturn(page, mode, zoom, reads) {
  const start = await page.evaluate(() => globalThis.benchmarkMap.getCamera());
  assert(Math.abs(start.zoom - zoom) < 0.01, "engine did not apply the requested zoom");
  const turn = { ...start, center: [-73.978, 40.761], bearing: 164 };
  for (const [phase, camera] of [["turn", turn], ["return", start]]) {
    const offset = reads.length;
    await page.evaluate((pose) => globalThis.benchmarkMap.jumpTo(pose), camera);
    await page.waitForFunction(async (pose) => {
      const view = await globalThis.benchmarkMap.getCamera();
      return Math.abs(view.bearing - pose.bearing) < 0.1
        && view.center.every((c, i) => Math.abs(c - pose.center[i]) < 0.0001);
    }, camera, { timeout: 5000 });
    await page.waitForLoadState("networkidle");
    const fraction = await coverage(page);
    report(mode, zoom, phase, reads.slice(offset), fraction);
  }
}

async function measure(browser, mode, zoom) {
  const reads = [];
  const failures = [];
  const server = createServer((req, res) => {
    serve(req, res, reads, mode === "fallback").catch((error) => {
      failures.push(String(error));
      res.destroy();
    });
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const origin = "http://127.0.0.1:" + server.address().port;
  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
    page.on("pageerror", (error) => failures.push(String(error)));
    await page.context().route("**/*", (route) => {
      const url = new URL(route.request().url());
      if (url.origin === origin) return route.continue();
      failures.push("external request " + url.origin);
      return route.abort();
    });
    const params = new URLSearchParams({
      example: "../benchmark.js", region, buildings: mode === "mvt" ? "vector" : "mesh",
      lon: "-73.9875", lat: "40.755", pitch: "60", bearing: "29.8", zoom,
    });
    await page.goto(origin + "/engine/index.html?" + params);
    await page.locator("#region-panel .facts").waitFor({ timeout: 15000 });
    await page.waitForLoadState("networkidle");
    report(mode, zoom, "cold", reads, await coverage(page));
    if (zoom === 15.2 && mode !== "fallback") await turnAndReturn(page, mode, zoom, reads);
    assert.deepEqual(failures, []);
    await page.close();
  } finally {
    server.close();
  }
}

const browser = await chromium.launch({ channel: "chrome" });
try {
  for (const zoom of [15.2, 13.5]) {
    for (const mode of meshPath ? ["mvt", "mlt"] : ["mvt"]) await measure(browser, mode, zoom);
  }
  await measure(browser, "fallback", 15.2);
} finally {
  await browser.close();
}
