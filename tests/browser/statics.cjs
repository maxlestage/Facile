(async () => {
// Opens the static HTML file of crates/facile/tests/apps/statics in Chromium: behind the
// shield, the scripts the file writes itself run (the policy names them by their hash),
// nothing else inline does, and hidden files are not served.
//   facile serve crates/facile/tests/apps/statics --port 3316
//   node tests/browser/statics.cjs http://localhost:3316
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3316";
const browser = await chromium.launch();
const context = await browser.newContext();
await context.addInitScript(() => {
  window.refused = [];
  document.addEventListener("securitypolicyviolation", (e) => window.refused.push(`${e.violatedDirective} ${e.blockedURI}`));
});
const page = await context.newPage();
const errors = [];
page.on("console", (m) => { if (m.type() === "error" || m.type() === "warning") errors.push(m.text()); });
page.on("pageerror", (e) => errors.push(String(e)));
const out = {};

const response = await page.goto(base + "/static/page.html");
out.policy = response.headers()["content-security-policy"];
out.inline = await page.evaluate(() => window.answer);
out.external = await page.evaluate(() => window.loaded);
out.refused = await page.evaluate(() => window.refused);
out.console = [...errors];
// A script that is not the file's is refused: the policy still protects.
out.injected = await page.evaluate(() => new Promise((done) => {
  document.addEventListener("securitypolicyviolation", () => done("refused"), { once: true });
  const s = document.createElement("script");
  s.textContent = "window.injected = true";
  document.head.appendChild(s);
  setTimeout(() => done(window.injected ? "ran" : "nothing"), 500);
}));
// Hidden files, and the one folder with a dot that is served.
const status = async (path) => (await context.request.get(base + path)).status();
out.env = await status("/static/.env");
out.htpasswd = await status("/static/docs/.htpasswd");
out.well_known = await status("/static/.well-known/security.txt");

await browser.close();
console.log(JSON.stringify(out, null, 2));
const ok = /script-src 'self' 'wasm-unsafe-eval' 'sha256-[A-Za-z0-9+/=]+'/.test(out.policy)
  && out.inline === 42 && out.external === true && out.refused.length === 0 && out.console.length === 0
  && out.injected === "refused" && out.env === 404 && out.htpasswd === 404 && out.well_known === 200;
if (!ok) { console.error("FAILED"); process.exit(1); }
console.log("OK");
})().catch((e) => { console.error(e); process.exit(1); });
