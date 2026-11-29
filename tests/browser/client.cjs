(async () => {
// The browser side of crates/facile/tests/apps/browser, in Chromium: an
// island that changes screens without loading a page (links, `navigate`,
// back and forward), notes kept in IndexedDB and watched by two islands and
// two tabs, still there offline, and a draft kept in the tab's sessionStorage.
//   facile serve crates/facile/tests/apps/browser --port 3305
//   node tests/browser/client.cjs http://localhost:3305
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3000";
const browser = await chromium.launch();
const context = await browser.newContext();
const errors = [];
const failures = [];
const check = (what, ok, seen) => {
  if (!ok) failures.push(`${what}: ${JSON.stringify(seen)}`);
};
const open = async (path) => {
  const page = await context.newPage();
  // Chromium's own warning about the `modulepreload` of facile.js on a page the
  // service worker serves is not one of the islands': it is left aside.
  page.on("console", (m) => {
    if ((m.type() === "error" || m.type() === "warning") && !/cross-world service worker/.test(m.text())) errors.push(`${path}: ${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => errors.push(`${path}: ${e}`));
  await page.goto(base + path);
  return page;
};
const live = (page, name) => page.waitForSelector(`facile-island[data-component=${name}][data-live]`, { state: "attached", timeout: 15000 });
const text = (page, selector) => page.textContent(selector);
const shows = (page, selector, wanted) =>
  page.waitForFunction(([s, w]) => document.querySelector(s) && document.querySelector(s).textContent === w, [selector, wanted], { timeout: 10000 });
const path = (page) => page.evaluate(() => location.pathname + location.search);
// A mark on the window: still there after a change of screen, gone after a page load.
const mark = (page) => page.evaluate(() => { window.__mark = "here"; });
const marked = (page) => page.evaluate(() => window.__mark === "here");

// ----- three screens in one island, without loading a page ------------------
const app = await open("/app");
await live(app, "screens");
await shows(app, ".moves", "1"); // the address at the start
check("home first", (await app.locator("section.home").count()) === 1, await app.innerHTML("facile-island"));
await mark(app);
await app.click(".to-settings");
await app.waitForSelector("section.settings");
check("settings", (await path(app)) === "/app/settings" && (await marked(app)), await path(app));
await app.click(".to-about");
await app.waitForSelector("section.about");
await app.click(".team");
await shows(app, ".tab", "team");
check("navigate without reloading", (await path(app)) === "/app/about?tab=team" && (await marked(app)), await path(app));
await app.goBack();
await shows(app, ".tab", "");
check("back to about", (await path(app)) === "/app/about" && (await marked(app)), await path(app));
await app.goBack();
await app.waitForSelector("section.settings");
await app.goBack();
await app.waitForSelector("section.home");
check("back home", (await path(app)) === "/app" && (await marked(app)), await path(app));
await app.goForward();
await app.waitForSelector("section.settings");
check("forward", (await path(app)) === "/app/settings" && (await marked(app)), await path(app));
// Each change of address was one message: the start, 3 clicks, 3 backs, 1 forward.
check("messages", (await text(app, ".moves")) === "8", await text(app, ".moves"));
// A link marked `rel="external"` loads its page.
await app.click(".out");
await app.waitForSelector("text=A page of the server");
check("external link loads", (await path(app)) === "/elsewhere" && !(await marked(app)), await path(app));
// A screen asked by its address is computed by the server.
await app.goto(base + "/app/about?tab=history");
check("first view from the server", (await text(app, "section.about .tab")) === "history", await app.innerHTML("facile-island"));
await app.close();

// ----- records kept in the browser ------------------------------------------
const notes = await open("/notes");
await live(notes, "notes");
await live(notes, "pending");
for (const t of ["Milk", "Bread", "Apples"]) {
  await notes.fill(".notes input[name=text]", t);
  await notes.click(".notes .add");
  await shows(notes, ".said", `saved ${["Milk", "Bread", "Apples"].indexOf(t) + 1}`);
}
await notes.waitForFunction(() => document.querySelectorAll(".notes li").length === 3);
check("newest first", JSON.stringify(await notes.locator(".notes li .text").allTextContents()) === '["Apples","Bread","Milk"]',
  await notes.locator(".notes li .text").allTextContents());
await shows(notes, ".pending", "3");
await notes.click(".notes li:nth-child(2) .toggle");
await shows(notes, ".pending", "2");
check("crossed out", (await notes.getAttribute(".notes li:nth-child(2)", "class")) === "done", await notes.innerHTML(".notes ul"));
await notes.click(".first");
await shows(notes, ".said", "first: Milk");
await notes.click(".top");
await shows(notes, ".top-two", "Apples, Bread");

// Another tab sees them, and what it changes comes back here.
const other = await open("/notes");
await live(other, "notes");
await other.waitForFunction(() => document.querySelectorAll(".notes li").length === 3);
await other.click(".notes li:nth-child(1) .remove");
await shows(other, ".said", "deleted");
await notes.waitForFunction(() => document.querySelectorAll(".notes li").length === 2);
await shows(notes, ".pending", "1");
await other.close();

// Offline, from the cache of the installed application, the notes are still there.
await notes.evaluate(async () => {
  await navigator.serviceWorker.ready;
});
await notes.reload();
await live(notes, "notes");
await notes.waitForFunction(() => navigator.serviceWorker.controller !== null);
await context.setOffline(true);
await notes.reload();
await live(notes, "notes");
await notes.waitForFunction(() => document.querySelectorAll(".notes li").length === 2);
check("offline", JSON.stringify(await notes.locator(".notes li .text").allTextContents()) === '["Bread","Milk"]',
  await notes.locator(".notes li .text").allTextContents());
await notes.fill(".notes input[name=text]", "Eggs");
await notes.click(".notes .add");
await shows(notes, ".said", "saved 4");
await context.setOffline(false);
await notes.click(".clear");
await shows(notes, ".said", "cleared 3");
await notes.waitForFunction(() => document.querySelectorAll(".notes li").length === 0);
await shows(notes, ".pending", "0");
await notes.close();

// ----- a draft kept in the tab ------------------------------------------------
const draft = await open("/draft");
await live(draft, "draft");
await draft.fill(".draft input", "Dear Ada");
await shows(draft, ".echo", "Dear Ada");
await draft.reload();
await live(draft, "draft");
await shows(draft, ".echo", "Dear Ada");
check("not in localStorage", (await draft.evaluate(() => localStorage.getItem("facile:draft"))) === null, "localStorage");
const fresh = await open("/draft");
await live(fresh, "draft");
await fresh.waitForTimeout(300);
check("another tab starts empty", (await text(fresh, ".echo")) === "", await text(fresh, ".echo"));

console.log(JSON.stringify({ failures, errors }, null, 1));
await browser.close();
if (failures.length || errors.length) process.exit(1);
})();
