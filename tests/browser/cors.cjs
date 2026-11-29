(async () => {
// Calls the API of crates/facile/tests/apps/cors from the pages of another origin, in
// Chromium: the preflight requests of a JSON POST and of a request with Authorization,
// the origins that are not allowed, and what the console says of the shield's headers.
//   FRONT=http://127.0.0.1:3305 facile serve crates/facile/tests/apps/cors --port 3304
//   facile serve crates/facile/tests/apps/cors --port 3305
//   node tests/browser/cors.cjs http://localhost:3304 http://127.0.0.1:3305
// The API is asked by its name (localhost) and the pages by their address (127.0.0.1):
// two sites for the browser, which says so itself (Sec-Fetch-Site: cross-site).
const { chromium } = require("playwright");

const api = process.argv[2] || "http://localhost:3304";
const front = process.argv[3] || "http://127.0.0.1:3305";
// The same pages from an origin the API does not know: by their name, on their port.
const stranger = front.replace("127.0.0.1", "localhost");
const browser = await chromium.launch();
const context = await browser.newContext();
const page = await context.newPage();
const errors = [];
page.on("console", (m) => { if (m.type() === "error" || m.type() === "warning") errors.push(m.text()); });
page.on("pageerror", (e) => errors.push(String(e)));
// The requests the browser sends by itself before the real ones, as its network layer reports them.
const preflights = [];
const asked = new Map();
const network = await context.newCDPSession(page);
await network.send("Network.enable");
network.on("Network.requestWillBeSent", (e) => { if (e.request.method === "OPTIONS") asked.set(e.requestId, new URL(e.request.url).pathname); });
network.on("Network.responseReceived", (e) => { if (asked.has(e.requestId)) preflights.push(`${e.response.status} ${asked.get(e.requestId)}`); });
const out = {};

const call = (url, options) => page.evaluate(async ([url, options]) => {
  try {
    const r = await fetch(url, options);
    return { status: r.status, body: await r.json() };
  } catch (e) {
    return { failed: String(e) };
  }
}, [url, options]);

await page.goto(front + "/");
out.heading = await page.textContent("h1");
// Nothing in the console about the headers of the shield (an unknown feature of Permissions-Policy, say).
out.console_on_load = [...errors];

// A JSON POST: not a "simple" request, so a preflight first.
out.post = await call(api + "/write", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ n: 1 }) });
out.put = await call(api + "/write", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ n: 2 }) });
// A request with Authorization: a preflight too.
out.authorized = await call(api + "/secret", { headers: { authorization: "Bearer un-jeton-de-test" } });
// A simple request: no preflight.
out.simple = await call(api + "/secret", {});
out.preflights = [...preflights];
out.console_after_calls = [...errors];

// From an origin that is not allowed, the browser gives nothing to the page.
errors.length = 0;
preflights.length = 0;
await page.goto(stranger + "/");
out.stranger_post = await call(api + "/write", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" });
out.stranger_read = await call(api + "/secret", {});
out.stranger_console = errors.some((e) => e.includes("CORS"));

await browser.close();
console.log(JSON.stringify(out, null, 2));
const ok = out.heading === "Front"
  && out.console_on_load.length === 0
  && out.post.status === 200 && out.post.body.received.n === 1 && out.post.body.method === ":post"
  && out.put.status === 200 && out.put.body.received.n === 2
  && out.authorized.status === 200 && out.authorized.body.authorization === "Bearer un-jeton-de-test"
  && out.simple.status === 200 && out.simple.body.authorization === "none"
  // One preflight for `/write`: its answer names PUT too, and the browser keeps it.
  && out.preflights.includes("204 /write") && out.preflights.includes("204 /secret")
  && out.console_after_calls.length === 0
  && typeof out.stranger_post.failed === "string" && typeof out.stranger_read.failed === "string" && out.stranger_console;
if (!ok) { console.error("FAILED"); process.exit(1); }
console.log("OK");
})().catch((e) => { console.error(e); process.exit(1); });
