(async () => {
// The application `facile new` writes, in Chromium: its page and its
// island say nothing in the console, not an error, not a warning, not a
// line of the interpreter (`warning[W003]`...).
//   facile new /tmp/fresh --full && cd /tmp/fresh && facile serve . --port 3316
//   node tests/browser/new.cjs http://localhost:3316
const { chromium } = require("playwright");

const base = process.argv[2] || "http://localhost:3000";
const browser = await chromium.launch();
const page = await browser.newPage();
const said = [];
page.on("console", (m) => said.push(`${m.type()}: ${m.text()}`));
page.on("pageerror", (e) => said.push(`pageerror: ${e}`));
await page.goto(base + "/");
await page.waitForSelector("facile-island[data-live]", { state: "attached", timeout: 15000 });
// The island answers a click, and the page loads again without a word either.
const island = await page.innerHTML("facile-island[data-live]");
const button = page.locator("facile-island[data-live] button").first();
if (await button.count()) await button.click();
await page.waitForTimeout(500);
await page.reload();
await page.waitForSelector("facile-island[data-live]", { state: "attached", timeout: 15000 });
await page.waitForTimeout(500);
console.log(JSON.stringify({ said, island: island.slice(0, 200) }));
await browser.close();
if (said.length) process.exit(1);
})();
