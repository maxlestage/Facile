(async () => {
// Chromium opens crates/facile/tests/apps/https over the server's own HTTPS: the page and
// the requests of its script travel in HTTP/2, and its WebSocket opens (in HTTP/1.1, over TLS).
//   openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 30 \
//     -keyout /tmp/key.pem -out /tmp/cert.pem -subj /CN=localhost -addext subjectAltName=DNS:localhost
//   TLS_CERT=/tmp/cert.pem TLS_KEY=/tmp/key.pem facile serve crates/facile/tests/apps/https --port 3443
//   node tests/browser/https.cjs https://localhost:3443
const { chromium } = require("playwright");

//
// With HTTP/3 (a `facile` built with `--features http3`, and `{tls: {... http3: true}}`), the page
// and its requests travel over QUIC. A browser learns that a site speaks HTTP/3 from its responses
// (`Alt-Svc`) and only believes a certificate it trusts: here it is told both, with the fingerprint
// of the certificate's key.
//   SPKI=$(openssl x509 -pubkey -noout -in /tmp/cert.pem | openssl pkey -pubin -outform der | openssl dgst -sha256 -binary | base64)
//   node tests/browser/https.cjs https://127.0.0.1:3443 h3 $SPKI     # (the server listens on IPv4)
const base = process.argv[2] || "https://localhost:3443";
const expected = process.argv[3] || "h2";
const args = ["--no-proxy-server"];
if (expected === "h3") {
  args.push(`--origin-to-force-quic-on=${new URL(base).host}`, `--ignore-certificate-errors-spki-list=${process.argv[4]}`);
}
// The certificate is signed by itself: the browser is told to take it.
const browser = await chromium.launch({ args });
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
const ok = result.page === expected && result.fetched === expected && result.socket === "echo: hello" && result.fetch === '{"received":{"a":1}}' && errors.length === 0;
process.exit(ok ? 0 : 1);
})();
