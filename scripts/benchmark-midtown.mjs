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

const [site, engine] = process.argv.slice(2);
assert(site && engine, "usage: node scripts/benchmark-midtown.mjs <site> <engine>");
const { chromium } = createRequire(resolve(site, "package.json"))("playwright-core");
const region = "nyc-midtown";
const catalog = JSON.parse(readFileSync(join(site, "data/catalog.json")));
const entry = catalog.entries.find((e) => e.id === region);
assert(entry?.urls?.mesh_pmtiles && entry.urls.pmtiles, "build nyc-midtown with --building-meshes");
const stylePath = "/styles/nyc-midtown.json";
const style = JSON.parse(readFileSync(join(site, stylePath)));
// Terrain and remote imagery could make a frame look populated even with a broken mesh decoder.
delete style.terrain;
style.sources = { earth3d: style.sources.earth3d };
style.layers = style.layers.filter((l) => ["background", "buildings"].includes(l.id));
const archives = new Map(["buildings.pmtiles", "landmarks.pmtiles"].map((name) => {
  const path = "/data/" + region + "/" + name;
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
      example: "../region-map.js", region, buildings: mode === "mvt" ? "vector" : "mesh",
      lon: "-73.9875", lat: "40.755", pitch: "60", bearing: "29.8", zoom,
    });
    await page.goto(origin + "/engine/index.html?" + params);
    await page.locator("#region-panel .facts").waitFor({ timeout: 15000 });
    await page.waitForLoadState("networkidle");
    const fraction = await coverage(page);
    assert.deepEqual(failures, []);
    const mesh = reads.some((r) => r.path.endsWith("landmarks.pmtiles"));
    assert.equal(mesh, mode === "mlt", mode + " selected the wrong archive");
    assert(reads.length > 0 && fraction > 0.1, mode + " has no visible Midtown geometry at z" + zoom);
    console.log(JSON.stringify({
      mode, zoom, requests: reads.length,
      distinctRanges: new Set(reads.map((r) => [r.path, r.start, r.end].join("/"))).size,
      bodyBytes: reads.reduce((sum, r) => sum + r.bytes, 0),
      nonDominantPixelFraction: Number(fraction.toFixed(3)),
    }));
    await page.close();
  } finally {
    server.close();
  }
}

const browser = await chromium.launch({ channel: "chrome" });
try {
  for (const zoom of [15.2, 13.5]) {
    for (const mode of ["mvt", "mlt"]) await measure(browser, mode, zoom);
  }
  await measure(browser, "fallback", 15.2);
} finally {
  await browser.close();
}
