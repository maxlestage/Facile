(async () => {
// The 3D scenes of crates/facile/tests/apps/islands in Chromium, under the
// Content-Security-Policy of the shield: the canvas really draws (its pixels
// are read), a body falls, lands, is pushed, and the island is told.
//   facile serve crates/facile/tests/apps/islands --port 3303
//   node tests/browser/scene.cjs http://localhost:3303
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3000";
// WebGL without a graphics card: drawn by the processor.
const browser = await chromium.launch({ args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
const errors = [];
const open = async (path) => {
  const context = await browser.newContext({ viewport: { width: 900, height: 700 }, deviceScaleFactor: 1 });
  await context.addInitScript(() => {
    window.refused = [];
    document.addEventListener("securitypolicyviolation", (e) => window.refused.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
  const page = await context.newPage();
  page.asked = [];
  page.on("request", (r) => page.asked.push(new URL(r.url()).pathname));
  page.on("console", (m) => { if (m.type() === "error") errors.push(`${path}: ${m.text()}`); });
  page.on("pageerror", (e) => errors.push(`${path}: ${e}`));
  await page.goto(base + path);
  return page;
};

// What the canvas shows, read right after the scene drew its frame: the
// color of a corner, and where the red and the blue pixels are.
const look = (page) => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => {
  const gl = document.querySelector("canvas[data-scene3d]");
  const copy = document.createElement("canvas");
  copy.width = gl.width;
  copy.height = gl.height;
  const ctx = copy.getContext("2d", { willReadFrequently: true });
  ctx.drawImage(gl, 0, 0);
  const { data } = ctx.getImageData(0, 0, copy.width, copy.height);
  const sums = { red: [0, 0, 0], blue: [0, 0, 0], green: [0, 0, 0] };
  const colors = new Set();
  for (let y = 0; y < copy.height; y++) {
    for (let x = 0; x < copy.width; x++) {
      const i = (y * copy.width + x) * 4;
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      if ((x + y) % 7 === 0) colors.add((r >> 4) + "," + (g >> 4) + "," + (b >> 4));
      const which = r > 120 && r > g * 1.6 && r > b * 1.6 ? "red" : b > 120 && b > r * 1.6 && b > g * 1.15 ? "blue" : g > 120 && g > r * 2 && g > b * 2 ? "green" : null;
      if (!which) continue;
      sums[which][0] += x;
      sums[which][1] += y;
      sums[which][2] += 1;
    }
  }
  const middle = ([x, y, n]) => (n ? { x: x / n, y: y / n, n } : { x: 0, y: 0, n: 0 });
  const box = gl.getBoundingClientRect();
  done({
    width: copy.width,
    height: copy.height,
    corner: [data[0], data[1], data[2], data[3]],
    colors: colors.size,
    red: middle(sums.red),
    blue: middle(sums.blue),
    green: middle(sums.green),
    // From the pixels of the drawing to the pixels of the page.
    left: box.left,
    top: box.top,
    scale: box.width / copy.width,
  });
})));
const number = async (page, selector) => parseFloat(await page.textContent(selector));
// Waits until the number shown by an element is above a value, or near one.
const until = (page, selector, test, arg) => page.waitForFunction(
  ([selector, test, arg]) => {
    const v = parseFloat(document.querySelector(selector).textContent);
    return test === "above" ? v > arg : Math.abs(v - arg) < 0.03;
  },
  [selector, test, arg],
  { timeout: 20000 },
);
const out = {};

// ----- a ball that falls ---------------------------------------------------------
const fall = await open("/fall");
await fall.waitForSelector("canvas[data-scene3d=live]", { timeout: 30000 });
await until(fall, ".fall .frames", "above", 1);
const first = await look(fall);
out.size = [first.width, first.height];
out.corner = first.corner;
out.colors = first.colors;
out.first = { y: await number(fall, ".fall .y"), red: first.red };
// A little later, the ball is lower: in the state of the island, and on the canvas.
await fall.waitForTimeout(350);
const later = await look(fall);
out.later = { y: await number(fall, ".fall .y"), red: later.red };
// It lands on the floor: its center half a meter above it, and the island heard the collision.
await until(fall, ".fall .hits", "above", 0);
await until(fall, ".fall .y", "near", 0.5);
await fall.waitForTimeout(1500);
const rest = await look(fall);
out.rest = { y: await number(fall, ".fall .y"), red: rest.red, hits: await number(fall, ".fall .hits") };

// The pointer: the ball, the floor under it, and nothing in the sky.
const at = (seen, dx, dy) => ({ position: { x: (seen.red.x + dx) * seen.scale, y: (seen.red.y + dy) * seen.scale } });
await fall.click("canvas[data-scene3d]", at(rest, 0, 0));
await fall.waitForFunction(() => document.querySelector(".fall .picked").textContent !== "");
out.on_ball = await fall.textContent(".fall .picked");
await fall.click("canvas[data-scene3d]", { position: { x: 20, y: 12 } });
await fall.waitForFunction(() => document.querySelector(".fall .picked").textContent !== "ball");
out.on_sky = await fall.textContent(".fall .picked");
await fall.click("canvas[data-scene3d]", at(rest, 0, 60));
await fall.waitForFunction(() => document.querySelector(".fall .picked").textContent !== "nothing");
out.on_floor = await fall.textContent(".fall .picked");

// The keyboard, once the canvas has the focus (the click gave it).
await fall.keyboard.press("ArrowUp");
await fall.waitForFunction(() => document.querySelector(".fall .key").textContent !== "");
out.key = await fall.textContent(".fall .key");

// Another color in the description: the same ball, where it was, painted.
await fall.click(".fall .paint");
await fall.waitForTimeout(300);
const painted = await look(fall);
out.painted = { y: await number(fall, ".fall .y"), red: painted.red.n, blue: painted.blue };

// A push: it jumps, then comes back.
await fall.click(".fall .push");
await until(fall, ".fall .y", "above", 1.2);
out.pushed = await number(fall, ".fall .y");
await until(fall, ".fall .y", "near", 0.5);

// Another place in the description: the ball is put there, and falls again.
await fall.click(".fall .again");
await until(fall, ".fall .y", "above", 2);
out.again = await number(fall, ".fall .y");
await until(fall, ".fall .y", "near", 0.5);
await fall.waitForTimeout(300);
const moved = await look(fall);
out.moved = moved.blue;

// Paused: the time of the scene stops, and starts again.
await fall.click(".fall .pause");
await fall.waitForTimeout(300);
const stopped = await number(fall, ".fall .time");
await fall.waitForTimeout(400);
out.paused = (await number(fall, ".fall .time")) - stopped;
await fall.click(".fall .pause");
await until(fall, ".fall .time", "above", stopped + 0.2);

out.refused = await fall.evaluate(() => window.refused);
out.policy = (await (await fetch(`${base}/fall`)).headers.get("content-security-policy")) || "";
out.modules = fall.asked.filter((p) => p.startsWith("/_facile/scene"));

// ----- a scene turned with the pointer -------------------------------------------
const orbit = await open("/orbit");
await orbit.waitForSelector("canvas[data-scene3d=live]", { timeout: 30000 });
await orbit.waitForTimeout(300);
// The image of a material comes after the first frames: the mesh takes its color then.
for (let i = 0; i < 40 && (await look(orbit)).green.n < 200; i++) await orbit.waitForTimeout(100);
const before = await look(orbit);
const box = await orbit.locator("canvas[data-scene3d]").boundingBox();
await orbit.mouse.move(box.x + 60, box.y + 250);
await orbit.mouse.down();
await orbit.mouse.move(box.x + 180, box.y + 250, { steps: 8 });
await orbit.mouse.up();
await orbit.waitForTimeout(400);
const after = await look(orbit);
out.orbit = { size: [before.width, before.height], before: before.red, after: after.red, blue: after.blue.n, image: before.green.n };
out.image_asked = orbit.asked.includes("/static/green.png");
out.orbit_refused = await orbit.evaluate(() => window.refused);

// ----- a browser without WebGL 2: the canvas stays empty, the island lives --------
const plain = await browser.newContext({ viewport: { width: 900, height: 700 } });
await plain.addInitScript(() => {
  const real = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (kind, ...rest) {
    return kind === "webgl2" ? null : real.call(this, kind, ...rest);
  };
});
const without = await plain.newPage();
const said = [];
without.on("console", (m) => { if (m.type() === "error") said.push(m.text()); });
await without.goto(base + "/fall");
await without.waitForSelector("canvas[data-scene3d=failed]", { timeout: 30000 });
await without.click(".fall .pause");
await without.click(".fall .push");
out.without_webgl = { said: said.join(" "), frames: await number(without, ".fall .frames"), live: await without.getAttribute("facile-island", "data-live") };

// ----- a page without a scene does not load the 3D module ------------------------
const cart = await open("/cart");
await cart.waitForSelector("facile-island[data-component=badge][data-live]", { state: "attached", timeout: 15000 });
await cart.waitForTimeout(300);
out.without_scene = cart.asked.filter((p) => p.startsWith("/_facile/"));

out.errors = errors;
console.log(JSON.stringify(out, null, 1));
await browser.close();
const near = (a, b, by) => Math.abs(a - b) <= by;
const ok =
  out.size[0] > 300 && out.size[1] > 200 &&
  // The background of the description ("#101820"), and a lit scene: many colors.
  near(out.corner[0], 16, 3) && near(out.corner[1], 24, 3) && near(out.corner[2], 32, 3) && out.corner[3] === 255 &&
  out.colors > 20 &&
  // The ball is drawn, and it falls: lower in the state and lower on the canvas (y grows downwards).
  out.first.red.n > 300 && out.first.y < 3.01 &&
  out.later.y < out.first.y - 0.1 && out.later.red.y > out.first.red.y + 5 &&
  near(out.rest.y, 0.5, 0.03) && out.rest.red.y > out.first.red.y + 40 && out.rest.hits >= 1 &&
  out.on_ball === "ball" && out.on_sky === "nothing" && out.on_floor === "floor" &&
  out.key === "ArrowUp" &&
  out.painted.red === 0 && out.painted.blue.n > 300 && near(out.painted.y, 0.5, 0.03) &&
  near(out.painted.blue.y, out.rest.red.y, 3) &&
  out.pushed > 1.2 && out.again > 2 &&
  out.moved.x > out.painted.blue.x + 20 &&
  near(out.paused, 0, 0.001) &&
  out.refused.length === 0 && out.orbit_refused.length === 0 &&
  out.policy.includes("script-src 'self' 'wasm-unsafe-eval'") && !out.policy.includes("unsafe-eval' 'unsafe") &&
  out.modules.includes("/_facile/scene.js") && out.modules.some((p) => /^\/_facile\/scene\.[0-9a-f]+\.wasm$/.test(p)) &&
  // Dragged to the right, the camera turns around the post: the box is seen elsewhere.
  out.orbit.before.n > 100 && out.orbit.after.n > 100 && out.orbit.blue > 20 &&
  Math.abs(out.orbit.after.x - out.orbit.before.x) > 15 &&
  // The image of the sign was fetched and covers it.
  out.image_asked && out.orbit.image > 200 &&
  out.without_webgl.said.includes("WebGL 2 is not available") && out.without_webgl.frames === 0 && out.without_webgl.live === "" &&
  !out.without_scene.some((p) => p.startsWith("/_facile/scene")) && out.without_scene.includes("/_facile/facile.wasm") &&
  out.errors.length === 0;
if (!ok) process.exit(1);
})().catch((e) => { console.error(e); process.exit(1); });
