// Run after scripts/build-harbour-wheel.mjs. Uses a local Chrome installation.
// npm install --prefix target/wheel --ignore-scripts playwright-core three@0.172.0 gltf-validator 3d-tiles-renderer@0.5.4
// node scripts/benchmark-landmark.mjs target/wheel [target/survey]
// Optional second argument points to the prepared Helsinki site from benchmark-photomesh.mjs.
import { installFrameTimer } from "./measure-viewer.mjs";
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { gzipSync } from "node:zlib";

const root = resolve(process.argv[2] || "target/wheel");
const require = createRequire(join(root, "package.json"));
const { chromium } = require("playwright-core");
const { validateBytes } = require("gltf-validator");
const viewer = readFileSync("book/photoreal-viewer.html", "utf8");
const origin = "http://localhost";
const report = { assets: {}, frames: {} };
const files = new Map();
for (const lod of ["fine", "coarse"]) {
  for (const profile of ["sources", "tiles", "baked"]) {
    const name = profile + "/" + lod + ".glb";
    const bytes = readFileSync(join(root, name));
    files.set("/" + name, bytes);
    const { issues } = await validateBytes(bytes);
    assert.equal(issues.numErrors + issues.numWarnings, 0, JSON.stringify(issues.messages.slice(0, 4)));
    report.assets[name] = { bytes: bytes.length, gzip: gzipSync(bytes).length };
  }
}

async function render() {
  const T = await import("three");
  const { GLTFLoader } = await import("three/addons/loaders/GLTFLoader.js");
  const loader = new GLTFLoader();
  const renderer = new T.WebGLRenderer({ alpha: true, antialias: true, preserveDrawingBuffer: true });
  const width = 800, height = 600;
  renderer.setSize(width, height);
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  const camera = new T.PerspectiveCamera(44, width / height, 1, 1000);
  const light = new T.DirectionalLight(0xffedcf, 2.3);
  light.position.set(-60, 44, 58);
  const scene = new T.Scene();
  scene.add(light, new T.HemisphereLight(0xe0f1ff, 0x667988, 1.5));
  const frames = {};
  const shots = {};
  function difference(ref, data) {
    let union = 0, intersection = 0, delta = 0;
    for (let i = 0; i < data.length; i += 4) {
      const a = ref[i + 3] >= 128, b = data[i + 3] >= 128;
      if (!a && !b) continue;
      union++;
      if (a && b) intersection++;
      for (let j = i; j < i + 3; j++) delta += Math.abs(ref[j] - data[j]);
    }
    if (union < 300) throw new Error("Missing landmark");
    return { silhouetteIoU: intersection / union, rgbMae: delta / (union * 3) };
  }
  const assets = {};
  for (const lod of ["fine", "coarse"]) {
    for (const profile of ["sources", "tiles", "baked"]) {
      const key = profile + "/" + lod;
      assets[key] = (await loader.loadAsync("/" + key + ".glb")).scene;
    }
  }
  for (const [view, x, y, z, lod] of [
    ["near", 26, 28, 56, "fine"], ["reverse", -38, 14, -52, "fine"], ["far", 165, 72, 510, "coarse"],
  ]) {
    camera.position.set(x, y, z);
    camera.lookAt(0, 20, 0);
    let reference;
    const models = ["sources/" + lod, "tiles/" + lod, "baked/" + lod];
    if (view === "far") models.push("tiles/fine");
    for (const key of models) {
      const model = assets[key];
      scene.add(model);
      renderer.render(scene, camera);
      const { calls, triangles } = renderer.info.render;
      ctx.clearRect(0, 0, width, height);
      ctx.drawImage(renderer.domElement, 0, 0);
      const pixels = ctx.getImageData(0, 0, width, height).data;
      reference ??= pixels;
      const id = view + "-" + key.replace("/", "-");
      frames[id] = { calls, triangles, ...difference(reference, pixels) };
      ctx.globalCompositeOperation = "destination-over";
      ctx.fillStyle = "#293e52";
      ctx.fillRect(0, 0, width, height);
      ctx.globalCompositeOperation = "source-over";
      shots[id] = canvas.toDataURL().split(",")[1];
      scene.remove(model);
    }
  }
  renderer.dispose();
  return { frames, shots };
}

async function city(page, site) {
  const region = "/data/helsinki-port/";
  const manifest = JSON.parse(readFileSync(join(site, region, "manifest.json")));
  manifest.viewer.imagery = [];
  const base = manifest.viewer.city_model;
  const requests = [];
  let unlit = false;
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (url.origin === "https://s3.amazonaws.com" && /^\/elevation-tiles-prod\/terrarium\/14\/932[78]\/474[123]\.png$/.test(path)) {
      return route.fulfill({ path: join(site, "dem", path.split("/").slice(-2).join("-")),
        headers: { "Access-Control-Allow-Origin": "*" } });
    }
    if (url.origin !== origin) return route.fallback();
    if (path === "/") return route.fulfill({ body: viewer, contentType: "text/html" });
    if (path === region + "manifest.json") return route.fulfill({ json: manifest });
    if (/^\/(tiles|baked)\/tileset\.json$/.test(path)) {
      const doc = JSON.parse(readFileSync(join(root, path)));
      if (unlit) delete doc.root.extras;
      return route.fulfill({ json: doc });
    }
    if (/^\/(tiles|baked)\//.test(path)) requests.push(path);
    if (path.startsWith(region + "3dtiles/") && !path.includes("..")) {
      return route.fulfill({ path: join(site, path) });
    }
    return route.fallback();
  });
  await page.addInitScript(installFrameTimer);
  report.city = {};
  const near = "24.96015,60.16643,60";
  for (const [name, profile, camera] of [
    ["coarse", "tiles", "24.947,60.165,105"], ["baseline", null, near],
    ["unlit", "tiles", near], ["fine", "tiles", near], ["baked", "baked", near],
  ]) {
    const prefix = "/" + profile + "/";
    const hint = { role: "landmark", tileset: prefix + "tileset.json", error_scale: 4 };
    unlit = name === "unlit";
    manifest.viewer.city_model = profile ? [...base, hint] : base;
    const shown = profile ? "City model: 1 tile " : "City model: 0 tiles ";
    requests.length = 0;
    await page.goto(origin + "/?tileset=" + region + "3dtiles/tileset.json&mesh=off&camera=" +
      camera + "&target=24.95920,60.16715,40");
    await page.waitForFunction((shown) => {
      const text = document.querySelector("#stats-text").textContent;
      return text.startsWith("Ready") && /Building tiles: [1-9]/.test(text)
        && text.includes(shown) && !text.includes("failed");
    }, shown);
    // Discard terrain seating and shader initialization before the timed pass.
    await page.evaluate(() => window.measureCity());
    const timing = await page.evaluate(() => window.measureCity());
    if (name === "coarse") assert.deepEqual(requests, [prefix + "coarse.glb"]);
    else if (profile) assert(requests.includes(prefix + "fine.glb"), requests.join(","));
    else assert.deepEqual(requests, []);
    const status = await page.locator("#stats-text").textContent();
    assert(status.includes(shown), status);
    assert(!status.includes("failed"));
    report.city[name] = { requests: requests.slice(), ...timing };
    await page.screenshot({ path: join(root, "city-" + name + ".png") });
    await page.getByRole("combobox", { name: "Lighting" }).selectOption("night");
    report.city[name].night = await page.evaluate(() => window.measureCity());
    assert.deepEqual(requests, report.city[name].requests);
    assert((await page.locator("#stats-text").textContent()).includes(shown));
    await page.screenshot({ path: join(root, "night-" + name + ".png") });
  }
  await page.goto("about:blank");
  // Crop to the wheel in the near view, excluding the HUD and moving water.
  const shots = ["city-unlit", "city-fine", "night-unlit", "night-fine", "night-baked"];
  const images = Object.fromEntries(shots.map((name) => [name, readFileSync(join(root, name + ".png"), "base64")]));
  report.emission = await page.evaluate(async (images) => {
    const canvas = document.createElement("canvas");
    canvas.width = 400;
    canvas.height = 380;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    async function sample(name) {
      const image = new Image();
      image.src = "data:image/png;base64," + images[name];
      await image.decode();
      ctx.drawImage(image, -550, -215);
      return ctx.getImageData(0, 0, 400, 380).data;
    }
    async function changed(first, second) {
      const a = await sample(first), b = await sample(second);
      let n = 0;
      for (let i = 0; i < a.length; i += 4) {
        if (Math.abs(a[i] - b[i]) > 32 || Math.abs(a[i+1] - b[i+1]) > 32 || Math.abs(a[i+2] - b[i+2]) > 32) n++;
      }
      return n;
    }
    return {
      day: await changed("city-unlit", "city-fine"),
      night: await changed("night-unlit", "night-fine"),
      baked: await changed("night-baked", "night-fine"),
    };
  }, images);
  console.log("Landmark lighting", report.emission);
  assert(report.emission.day < 500);
  assert(report.emission.night > 5000);
  assert(report.emission.baked < report.emission.night / 10);
}

const browser = await chromium.launch({ channel: "chrome" });
try {
  const page = await browser.newPage({ viewport: { width: 1200, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (/Shader Error|GL_INVALID|INVALID_OPERATION/i.test(m.text())) errors.push(m.text());
  });
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    if (url.origin === "https://cdn.jsdelivr.net") {
      const match = url.pathname.match(/^\/npm\/(three|3d-tiles-renderer)@[\d.]+\/(.+)$/);
      assert(match && !match[2].includes(".."), url.href);
      return route.fulfill({ path: join(root, "node_modules", match[1], match[2]),
        headers: { "Access-Control-Allow-Origin": "*" }, contentType: "text/javascript" });
    }
    if (url.origin !== origin) return route.abort();
    if (url.pathname === "/") return route.fulfill({
      body: viewer.match(/<script type="importmap">[\s\S]*?<\/script>/)[0], contentType: "text/html",
    });
    const body = files.get(url.pathname);
    return body ? route.fulfill({ body }) : route.fulfill({ status: 404 });
  });
  await page.goto(origin);
  const { frames, shots } = await page.evaluate(render);
  report.frames = frames;
  for (const [id, png] of Object.entries(shots)) writeFileSync(join(root, id + ".png"), Buffer.from(png, "base64"));
  console.table(frames);
  for (const [id, frame] of Object.entries(frames)) {
    if (id === "far-tiles-fine") continue;
    const baseline = frames[id.replace(/tiles|baked/, "sources")];
    assert.equal(frame.triangles, baseline.triangles);
    assert(frame.silhouetteIoU > 0.98 && frame.rgbMae < 3, id);
    if (id.includes("tiles")) assert(frame.calls <= 5);
    if (id.includes("baked")) assert.equal(frame.calls, 1);
  }
  // Compare both LODs at the same far viewpoint as well as against their authoring GLBs.
  assert(frames["far-tiles-fine"].silhouetteIoU > 0.9 && frames["far-tiles-fine"].rgbMae < 25);
  assert(frames["far-tiles-coarse"].triangles < frames["near-tiles-fine"].triangles / 2);
  assert(report.assets["tiles/fine.glb"].gzip < report.assets["sources/fine.glb"].gzip);
  if (process.argv[3]) await city(page, resolve(process.argv[3]));
  assert.deepEqual(errors, []);
  await page.context().close();
  writeFileSync(join(root, "measurements.json"), JSON.stringify(report, null, 2));
} finally {
  await browser.close();
}
