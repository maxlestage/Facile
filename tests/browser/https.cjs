(async () => {
// Chromium opens crates/facile/tests/apps/https over the server's own HTTPS: the page and
// the requests of its script travel in HTTP/2, and its WebSocket opens (in HTTP/1.1, over TLS).
//   openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 30 \
//     -keyout /tmp/key.pem -out /tmp/cert.pem -subj /CN=localhost -addext subjectAltName=DNS:localhost
//   TLS_CERT=/tmp/cert.pem TLS_KEY=/tmp/key.pem facile serve crates/facile/tests/apps/https --port 3443
//   node tests/browser/https.cjs https://localhost:3443
const { chromium } = require("playwright");

const base = process.argv[2] || "https://localhost:3443";
// The certificate is signed by itself: the browser is told to take it.
const browser = await chromium.launch({ args: ["--no-proxy-server"] });
const context = await browser.newContext({ ignoreHTTPSErrors: true });
const page = await context.newPage();
const errors = [];
page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
page.on("pageerror", (e) => errors.push(String(e)));
await page.goto(`${base}/static/page.html`);
await page.waitForSelector("#out[data-done]", { timeout: 15000 });
const result = JSON.parse(await page.textContent("#out"));
const out = { ...result, errors };
console.log(JSON.stringify(out));
await browser.close();
const ok = result.page === "h2" && result.fetched === "h2" && result.socket === "echo: hello" && result.fetch === '{"received":{"a":1}}' && errors.length === 0;
process.exit(ok ? 0 : 1);
})();
