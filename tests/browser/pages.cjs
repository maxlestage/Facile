(async () => {
// Runs the pages of crates/facile/tests/apps/operations in Chromium: the theme, the
// Content-Security-Policy of what pages write inline, the next pages loaded before the
// click, the installable application offline, the API documentation.
//   facile serve crates/facile/tests/apps/operations --port 3301
//   node tests/browser/pages.cjs http://localhost:3301
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3000";
// Swagger UI comes from jsDelivr: through the proxy of the machine when it has one.
const proxy = process.env.HTTPS_PROXY || process.env.https_proxy;
const browser = await chromium.launch(proxy ? { proxy: { server: proxy, bypass: "localhost,127.0.0.1" } } : {});
const context = await browser.newContext({ ignoreHTTPSErrors: true });
// What the policy of a page refuses, told by the browser itself.
await context.addInitScript(() => {
  window.refused = [];
  document.addEventListener("securitypolicyviolation", (e) => window.refused.push(`${e.violatedDirective} ${e.blockedURI}`));
});
const page = await context.newPage();
const errors = [];
page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
page.on("pageerror", (e) => errors.push(String(e)));
const asked = [];
page.on("request", (r) => asked.push(`${r.resourceType()} ${new URL(r.url()).pathname}`));
const out = {};

// The home page: theme, transitions, prefetch, and the worker.
await page.goto(base + "/");
out.theme = await page.evaluate(() => {
  const button = getComputedStyle(document.querySelector(".button"));
  const root = getComputedStyle(document.documentElement);
  return { radius: button.borderRadius, accent: root.getPropertyValue("--accent").trim(), hero: getComputedStyle(document.querySelector(".hero")).textAlign };
});
out.rules = await page.evaluate(() => HTMLScriptElement.supports("speculationrules") && !!document.querySelector("script[type=speculationrules]"));
out.transitions = await page.evaluate(() => [...document.styleSheets].some((s) => { try { return [...s.cssRules].some((r) => r.cssText.includes("@view-transition")); } catch { return false; } }));
out.worker = await page.evaluate(async () => (await navigator.serviceWorker.ready).active.scriptURL);
// The pointer rests on the link: the browser loads the next page.
await page.hover("a.button");
await page.waitForTimeout(1500);
out.prefetched = asked.some((r) => r.endsWith(" /next") );
out.refused_home = await page.evaluate(() => window.refused);

// The page with a script of its own in its head.
await page.goto(base + "/inline");
out.inline = await page.evaluate(() => window.answer);
out.refused_inline = await page.evaluate(() => window.refused);

// A script that is not the page's is refused: the policy still protects.
out.injected = await page.evaluate(() => new Promise((done) => {
  document.addEventListener("securitypolicyviolation", () => done("refused"), { once: true });
  const s = document.createElement("script");
  s.textContent = "window.injected = true";
  document.head.appendChild(s);
  setTimeout(() => done(window.injected ? "ran" : "nothing"), 500);
}));

// Offline: a page already seen, then one never seen (the start page answers).
await page.goto(base + "/plain");
await page.evaluate(() => navigator.serviceWorker.ready);
await page.waitForFunction(() => navigator.serviceWorker.controller !== null);
await page.reload();
await page.waitForTimeout(500);
await context.setOffline(true);
await page.goto(base + "/plain");
out.offline_seen = await page.textContent("h1");
await page.goto(base + "/sepia");
out.offline_new = await page.textContent("h1");
out.offline_styled = await page.evaluate(() => getComputedStyle(document.querySelector(".button")).borderRadius);
await context.setOffline(false);

// The API documentation.
errors.length = 0;
await page.goto(base + "/docs");
out.refused_docs = await page.evaluate(() => window.refused);
try {
  await page.waitForSelector("#swagger-ui .opblock", { timeout: 20000 });
  out.docs = await page.locator("#swagger-ui .opblock").count();
  out.docs_title = await page.textContent("#swagger-ui .title");
} catch (e) {
  out.docs = "Swagger UI did not load (jsDelivr out of reach?): " + errors.join(" | ").slice(0, 300);
}
console.log(JSON.stringify(out, null, 1));
await browser.close();
const ok = out.theme.radius === "999px" && out.theme.accent !== "" && out.theme.hero === "center" && out.rules && out.transitions
  && out.worker.endsWith("/sw.js") && out.prefetched && out.refused_home.length === 0 && out.inline === 42 && out.refused_inline.length === 0
  && out.injected === "refused" && out.offline_seen === "Plain" && out.offline_new === "Tasks" && out.offline_styled === "999px"
  && out.refused_docs.length === 0;
process.exit(ok ? 0 : 1);
})();
