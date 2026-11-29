(async () => {
// The islands of crates/facile/tests/apps/islands that share their data, in
// Chromium: one request for all the islands that ask the same key, data from
// the cache first, fresh data after a change, and a value kept in the browser
// that every island and every tab follows.
//   facile serve crates/facile/tests/apps/islands --port 3303
//   node tests/browser/shared.cjs http://localhost:3303
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3000";
const browser = await chromium.launch();
const errors = [];
const context = await browser.newContext({ viewport: { width: 900, height: 700 } });
const open = async (path) => {
  const page = await context.newPage();
  // The requests for the tasks, as the server sees them.
  page.asked = [];
  page.on("request", (r) => { if (new URL(r.url()).pathname === "/api/tasks") page.asked.push(r.method()); });
  // The browser itself tells of the two answers that are errors on purpose (503 and 422).
  page.on("console", (m) => { if (m.type() === "error" && !/status of (503|422)/.test(m.text())) errors.push(`${path}: ${m.text()}`); });
  page.on("pageerror", (e) => errors.push(`${path}: ${e}`));
  await page.goto(base + path);
  return page;
};
const gets = (page) => page.asked.filter((m) => m === "GET").length;
const text = (page, selector) => page.textContent(selector);
const loads = (page, selector) => page.getAttribute(selector, "data-loads").then(Number);
const titles = (page) => page.locator(".tasks li").allTextContents();
const shows = (page, selector, wanted) => page.waitForFunction(([s, w]) => document.querySelector(s).textContent === w, [selector, wanted], { timeout: 15000 });
const out = {};
// The tasks the server has now (two when it has just started).
const had = (await (await fetch(`${base}/api/tasks`)).json()).map((t) => t.title);
const n = had.length;

// ----- one request, one value, shown everywhere ----------------------------------
const home = await open("/");
await home.waitForSelector("facile-island[data-component=tasks][data-live]", { state: "attached", timeout: 15000 });
await shows(home, "body > facile-island .count", `${n}`);
await home.waitForFunction((n) => document.querySelectorAll(".tasks li").length === n, n);
await home.waitForTimeout(300);
out.first = { gets: gets(home), list: await titles(home), count_loads: await loads(home, "body > facile-island .count"), list_loads: await loads(home, ".tasks") };

// A request that fails tells the island why.
await shows(home, ".broken", "the kitchen is closed");
out.broken = await text(home, ".broken");

// A change: the server gets it, then both islands get the fresh list.
await home.fill(".tasks input[name=title]", "Ship it");
await home.click(".tasks button[type=submit]");
await shows(home, "body > facile-island .count", `${n + 1}`);
await home.waitForFunction((n) => document.querySelectorAll(".tasks li").length === n + 1, n);
out.added = { gets: gets(home), posts: home.asked.filter((m) => m === "POST").length, list: await titles(home) };

// A change the server refuses: the island is told, and nothing is fetched again.
await home.click(".tasks button[type=submit]");
await home.waitForFunction(() => document.querySelector(".tasks .error").textContent !== "");
await home.waitForTimeout(300);
out.refused = { gets: gets(home), error: await text(home, ".tasks .error"), count: await text(home, "body > facile-island .count") };

// Data put in place at once, in every island, without a request...
await home.click(".tasks .guess");
await shows(home, "body > facile-island .count", `${n + 2}`);
out.guessed = { gets: gets(home), list: await titles(home) };
// ...and fetched again when asked: what the server has comes back.
await home.click(".tasks .refresh");
await shows(home, "body > facile-island .count", `${n + 1}`);
await home.waitForFunction((n) => document.querySelectorAll(".tasks li").length === n + 1, n);
out.refreshed = { gets: gets(home), list: await titles(home) };

// An island that wakes up later shows the data of the page at once. Less
// than a minute old, it is good enough for this one: no request.
const before = gets(home);
await home.evaluate(() => document.querySelector(".late").scrollIntoView({ behavior: "instant" }));
await home.waitForSelector(".late facile-island[data-live]", { state: "attached", timeout: 15000 });
await shows(home, ".late .count", `${n + 1}`);
await home.waitForTimeout(400);
out.late = { more_gets: gets(home) - before, loads: await loads(home, ".late .count") };
// The next one wants fresh data: served from the cache first, then told again
// with what the server answers, like every island that shows that key.
await home.evaluate(() => document.querySelector(".later").scrollIntoView({ behavior: "instant" }));
await home.waitForSelector(".later facile-island[data-live]", { state: "attached", timeout: 15000 });
await home.waitForFunction(() => document.querySelector(".later .count").dataset.loads === "2", null, { timeout: 15000 });
out.later = { more_gets: gets(home) - before, count: await text(home, ".later .count"), late_loads: await loads(home, ".late .count") };

// An island that stops showing a key is no longer told: the others still are.
await home.evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));
const told = await loads(home, ".tasks");
await home.click(".tasks .stop");
await home.click(".tasks .guess");
await shows(home, "body > facile-island .count", `${n + 2}`);
await home.click(".tasks .refresh");
await shows(home, "body > facile-island .count", `${n + 1}`);
await home.waitForTimeout(300);
out.stopped = { more_gets: gets(home) - before, more_loads: (await loads(home, ".tasks")) - told, list: await titles(home) };

// ----- a value kept in the browser, followed by every island and tab ----------------
const cart = await open("/cart");
await cart.waitForSelector("facile-island[data-component=basket][data-live]", { state: "attached", timeout: 15000 });
await shows(cart, ".badge", "0");
await cart.click(".basket .add");
await shows(cart, ".badge", "1");
await cart.click(".basket .add");
await shows(cart, ".badge", "2");
out.cart = { items: await cart.locator(".basket li").allTextContents() };
// Kept: the page read again shows it.
await cart.reload();
await cart.waitForSelector("facile-island[data-component=badge][data-live]", { state: "attached", timeout: 15000 });
await shows(cart, ".badge", "2");
// Another tab fills the cart: this one follows.
const other = await open("/cart");
await other.waitForSelector("facile-island[data-component=basket][data-live]", { state: "attached", timeout: 15000 });
await shows(other, ".badge", "2");
await other.click(".basket .add");
await shows(other, ".badge", "3");
await shows(cart, ".badge", "3");
out.cart.followed = await cart.locator(".basket li").allTextContents();
await cart.click(".basket .empty");
await shows(cart, ".badge", "0");
await shows(other, ".badge", "0");
out.cart.emptied = (await other.locator(".basket li").count()) === 0;

out.errors = errors;
console.log(JSON.stringify(out, null, 1));
await browser.close();
const same = (a, b) => a.join("|") === b.join("|");
const ok =
  // Three islands asked for the tasks when the page opened... one request.
  out.first.gets === 1 && out.first.count_loads === 1 && out.first.list_loads === 1 &&
  n >= 2 && same(out.first.list, had) &&
  out.broken === "the kitchen is closed" &&
  out.added.posts === 1 && out.added.gets === 2 && same(out.added.list, [...had, "Ship it"]) &&
  out.refused.gets === 2 && out.refused.error === "title is required" && out.refused.count === `${n + 1}` &&
  out.guessed.gets === 2 && same(out.guessed.list, [...had, "Ship it", "(guessed)"]) &&
  out.refreshed.gets === 3 && same(out.refreshed.list, [...had, "Ship it"]) &&
  out.late.more_gets === 0 && out.late.loads === 1 &&
  out.later.more_gets === 1 && out.later.count === `${n + 1}` && out.later.late_loads === 2 &&
  out.stopped.more_gets === 2 && out.stopped.more_loads === 0 && same(out.stopped.list, [...had, "Ship it"]) &&
  same(out.cart.items, ["apple 1", "apple 2"]) && same(out.cart.followed, ["apple 1", "apple 2", "apple 3"]) && out.cart.emptied &&
  out.errors.length === 0;
if (!ok) process.exit(1);
})().catch((e) => { console.error(e); process.exit(1); });
