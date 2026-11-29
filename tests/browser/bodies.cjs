(async () => {
// Sends a file from a form of crates/facile/tests/apps/bodies in Chromium, behind the
// shield: the browser's multipart body is read, the file saved and sent back as it was.
// Then an island listens to Server-Sent Events: what a request publishes reaches it.
//   facile serve crates/facile/tests/apps/bodies --port 3318
//   node tests/browser/bodies.cjs http://localhost:3318
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3318";
const browser = await chromium.launch();
const page = await browser.newPage();
const errors = [];
page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
const out = {};

// Every byte from 0 to 255, twice: what is not text must come back as it left.
const bytes = Buffer.from([...Array(512).keys()].map((i) => i % 256));

await page.goto(base + "/photos/new");
await page.fill("input[name=caption]", "Vacances à Brest");
await page.setInputFiles("input[name=photo]", { name: "plage été.png", mimeType: "image/png", buffer: bytes });
const [response] = await Promise.all([page.waitForResponse((r) => r.url().endsWith("/photos")), page.click("#send")]);
out.status = response.status();
out.type = response.headers()["content-type"];
out.caption = response.headers()["x-caption"];
out.filename = response.headers()["x-filename"];
const back = await response.body();
out.same = Buffer.compare(back, bytes) === 0;
// Server-Sent Events, in an island, under the policy of the shield.
await page.goto(base + "/");
await page.waitForSelector(".news .live", { timeout: 15000 });
await page.waitForFunction(() => [...document.querySelectorAll(".news li")].some((li) => li.textContent === "message: welcome"), null, { timeout: 15000 });
out.reached = await page.evaluate(async () => (await (await fetch("/tell", { method: "POST", body: "order 42" })).json()).reached);
await page.waitForFunction(() => [...document.querySelectorAll(".news li")].some((li) => li.textContent === "paid: order 42"), null, { timeout: 15000 });
out.items = await page.locator(".news li").allTextContents();
out.console = errors;

await browser.close();
console.log(JSON.stringify(out, null, 2));
const ok = out.status === 200 && out.type === "image/png" && out.caption === "Vacances à Brest"
  && out.filename === "plage été.png" && out.same && out.console.length === 0
  && out.reached >= 1 && out.items.join("|") === "message: welcome|paid: order 42";
if (!ok) { console.error("FAILED"); process.exit(1); }
console.log("OK");
})().catch((e) => { console.error(e); process.exit(1); });
