// Optional authoring example. Usage from the checkout root, with Vork on PATH
// node scripts/build-harbour-wheel.mjs target/wheel
// The coordinates and design illustrate a harbour scene, without survey accuracy.
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(process.argv[2] || "target/wheel");
const sources = join(root, "sources");
mkdirSync(root, { recursive: true });
mkdirSync(sources);
const white = [0.87, 0.91, 0.95], silver = [0.46, 0.57, 0.67];
const blue = [0.02, 0.29, 0.57], glazing = [0.02, 0.09, 0.17];
function wheel(fine) {
  const nodes = [];
  const box = (translation, size, color, angle = 0) => nodes.push({
    name: "part" + nodes.length, type: "mesh", translation,
    rotation: [0, 0, Math.sin(angle / 2), Math.cos(angle / 2)],
    scale: size, geometry: { std: "box", size: [1, 1, 1] },
    materials: [{ inputs: { base_color: color, specular_roughness: 0.65 } }],
  });
  function beam([x, y], [u, v], z, width, depth, color) {
    box([(x + u) / 2, (y + v) / 2, z], [Math.hypot(u - x, v - y), width, depth],
      color, Math.atan2(v - y, u - x));
  }
  const hub = [0, 21];
  const point = (i, r = 17.6) => [r * Math.sin(i * Math.PI / 15), 21 + r * Math.cos(i * Math.PI / 15)];
  box([0, 0.5, 0], [19, 1, 9], silver);
  box([0, 1.1, 0], [19.2, 0.2, 9.2], white);
  for (const z of [-2.3, 2.3]) {
    for (const x of [-7, 7]) {
      beam([x, 1], hub, z, 0.75, 0.7, white);
      if (fine) box([x, 1.8, z], [1.6, 1.2, 1.6], blue);
    }
    if (fine) beam([-5, 7], [5, 7], z, 0.25, 0.3, silver);
  }
  box([...hub, 0], [2.5, 2.5, 6], blue, Math.PI / 4);
  for (let i = 0; i < 30; i++) {
    for (const z of [-1.1, 1.1]) {
      beam(point(i), point(i + 1), z, 0.26, 0.26, white);
      beam(point(i, 16.65), point(i + 1, 16.65), z, 0.12, 0.12, silver);
      if (fine) {
        beam(point(i, 16.65), point(i + 1), z, 0.08, 0.08, white);
      }
      beam(hub, point(i), z, 0.085, 0.1, white);
    }
    const [x, y] = point(i);
    if (fine) {
      box([x, y, 0], [0.19, 0.19, 2.6], silver);
      box([x, y - 0.55, 0], [2.05, 1.45, 1.84], glazing);
      box([x, y - 1.37, 0], [2.15, 0.4, 1.92], blue);
      box([x, y + 0.25, 0], [2.18, 0.23, 1.94], white);
      for (const dx of [-0.96, 0, 0.96]) {
        box([x + dx, y - 0.52, 0], [0.095, 1.45, 1.89], white);
      }
    } else {
      box([x, y - 0.6, 0], [2.1, 1.95, 1.9], [0.1, 0.26, 0.42]);
    }
  }
  return { version: 2, render: { resolution: [640, 480], fps: 24, duration: 1 }, nodes };
}
function author(name) {
  const input = join(sources, name + ".json"), output = join(sources, name + ".glb");
  writeFileSync(input, JSON.stringify(wheel(name === "fine")));
  // Scene lighting comes from the simulator's time of day.
  execFileSync("vork", ["export", input, "--out", output, "--allow-loss", "environment_lighting"],
    { stdio: "inherit" });
  return output;
}
const nightPalette = [
  [[222, 232, 242], [32, 104, 204]],
  [[5, 74, 145], [5, 62, 230]],
  [[5, 23, 43], [247, 146, 38]],
  [[26, 66, 107], [247, 146, 38]],
];
const args = ["pack-landmark", "--night-palette", JSON.stringify(nightPalette), "--origin", "24.95945,60.16715,19",
  "--error-m", "2", "--coarse", author("coarse"), "--fine", author("fine")];
for (const [dir, flags] of [["tiles", ["--instances"]], ["baked", []]]) {
  execFileSync("target/release/earth3d", [...args, ...flags, "--out-dir", join(root, dir)], { stdio: "inherit" });
}
