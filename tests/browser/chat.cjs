(async () => {
// Two pages of crates/facile/tests/apps/chat talk to each other in Chromium: an island
// that lives on a WebSocket, under the Content-Security-Policy of the shield.
//   facile serve crates/facile/tests/apps/chat --port 3302
//   node tests/browser/chat.cjs http://localhost:3302
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3000";
const browser = await chromium.launch();
const errors = [];
// A page of its own for each person: its cookies, its socket.
const open = async (name) => {
  const context = await browser.newContext();
  // What the policy of the page refuses, told by the browser itself.
  await context.addInitScript(() => {
    window.refused = [];
    document.addEventListener("securitypolicyviolation", (e) => window.refused.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
  const page = await context.newPage();
  page.on("console", (m) => { if (m.type() === "error") errors.push(`${name}: ${m.text()}`); });
  page.on("pageerror", (e) => errors.push(`${name}: ${e}`));
  await page.goto(`${base}/?name=${name}`);
  await page.waitForSelector("facile-island[data-component=chat][data-live]", { state: "attached", timeout: 15000 });
  await page.waitForSelector(".chat .online", { timeout: 15000 });
  return page;
};
const lines = (page) => page.locator(".chat .log li").allTextContents();
const hears = (page, text) => page.waitForFunction((t) => [...document.querySelectorAll(".chat .log li")].some((li) => li.textContent === t), text, { timeout: 15000 });
const says = async (page, text) => {
  await page.fill(".chat input[name=message]", text);
  await page.click(".chat button");
};
const out = {};

const ada = await open("ada");
await hears(ada, "* ada joined");
const grace = await open("grace");
await hears(ada, "* grace joined");
await hears(grace, "* grace joined");

// Each one speaks: both hear it.
await says(ada, "hello grace");
await hears(grace, "ada: hello grace");
await hears(ada, "ada: hello grace");
await says(grace, "hello ada");
await hears(ada, "grace: hello ada");
out.field_emptied = (await ada.inputValue(".chat input[name=message]")) === "";

// An ordinary route publishes to the room: both pages get it.
const answer = await (await fetch(`${base}/announce`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ text: "lunch is ready" }) })).json();
out.reached = answer.reached;
await hears(ada, "notice: lunch is ready");
await hears(grace, "notice: lunch is ready");

// The server closes ada's socket: her island says so, opens another one, and is back in the room.
await says(ada, "/kick");
await ada.waitForSelector(".chat .offline", { timeout: 15000 });
await hears(grace, "* ada left");
await ada.waitForSelector(".chat .online", { timeout: 15000 });
await ada.waitForFunction(() => [...document.querySelectorAll(".chat .log li")].filter((li) => li.textContent === "* ada joined").length === 2, null, { timeout: 15000 });
await says(grace, "welcome back");
await hears(ada, "grace: welcome back");

// The policy of the shield let the pages open their sockets, and nothing else was refused.
out.policy = (await (await fetch(`${base}/`)).headers.get("content-security-policy")) || "";
out.refused = [...(await ada.evaluate(() => window.refused)), ...(await grace.evaluate(() => window.refused))];
// A socket to another site is refused by that policy.
out.elsewhere = await grace.evaluate(() => new Promise((done) => {
  document.addEventListener("securitypolicyviolation", (e) => done(`refused ${e.violatedDirective}`), { once: true });
  try {
    const ws = new WebSocket("wss://elsewhere.example/chat");
    ws.onerror = () => setTimeout(() => done("error"), 300);
  } catch (err) {
    done("refused " + err.name);
  }
}));
out.ada = await lines(ada);
out.grace = await lines(grace);
out.errors = errors.filter((e) => !e.includes("elsewhere.example"));
console.log(JSON.stringify(out, null, 1));
await browser.close();
const ok =
  out.field_emptied &&
  out.reached === 2 &&
  out.policy.includes("connect-src 'self'") &&
  out.refused.length === 0 &&
  out.elsewhere.startsWith("refused") &&
  out.errors.length === 0 &&
  out.grace.join("|") === ["* grace joined", "ada: hello grace", "grace: hello ada", "notice: lunch is ready", "* ada left", "* ada joined", "grace: welcome back"].join("|");
if (!ok) process.exit(1);
})().catch((e) => { console.error(e); process.exit(1); });
