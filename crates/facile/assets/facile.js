// Facile in the browser: brings the islands of a page to life.
//
// An island is a component written in Rythme (`client/name.ry`). The server
// sent its first view as HTML; here the Rythme interpreter, compiled to
// WebAssembly, runs the same file: each event gives a message to `update`,
// `view` gives the new view, and only what changed is written in the page.

const WASM_URL = "/_facile/facile.wasm";
const LANGS = ["en", "fr", "es", "de", "pt", "zh"];
const SVG = "http://www.w3.org/2000/svg";

let wasm = null;
const loaded = new Map(); // component name -> Promise of its loading
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function langIndex() {
  const l = (document.documentElement.lang || navigator.language || "en").slice(0, 2).toLowerCase();
  const i = LANGS.indexOf(l);
  return i < 0 ? 0 : i;
}

let instantiating = null;

// One module for the whole page, whichever island asks first.
function instantiate() {
  if (!instantiating) instantiating = compile();
  return instantiating;
}

async function compile() {
  const imports = {
    env: {
      // The clock and the time zone, for `now()` and `today()` in components.
      rythme_now: () => Date.now(),
      rythme_offset: (ms) => -new Date(ms).getTimezoneOffset(),
    },
  };
  let result;
  try {
    result = await WebAssembly.instantiateStreaming(fetch(WASM_URL), imports);
  } catch (_) {
    // A server that does not say `application/wasm`.
    const bytes = await (await fetch(WASM_URL)).arrayBuffer();
    result = await WebAssembly.instantiate(bytes, imports);
  }
  wasm = result.instance.exports;
  return wasm;
}

// Writes a text in the module's memory: [pointer, length].
function put(text) {
  const bytes = encoder.encode(text);
  const ptr = wasm.facile_alloc(bytes.length);
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  return [ptr, bytes.length];
}

// The JSON answer of the last call.
function out() {
  const ptr = wasm.facile_out_ptr();
  const len = wasm.facile_out_len();
  const answer = JSON.parse(decoder.decode(new Uint8Array(wasm.memory.buffer, ptr, len)));
  if (answer.log) console.log(answer.log);
  if (answer.error) console.error("Facile:\n" + answer.error);
  return answer;
}

function load(name, src) {
  if (!loaded.has(name)) {
    loaded.set(
      name,
      (async () => {
        const [code, ok] = await Promise.all([fetch(src).then((r) => r.text()), instantiate()]);
        void ok;
        const [np, nl] = put(name);
        const [sp, sl] = put(code);
        wasm.facile_load(np, nl, sp, sl, langIndex());
        const answer = out();
        if (answer.error) throw new Error(answer.error);
      })(),
    );
  }
  return loaded.get(name);
}

// ----- the virtual DOM --------------------------------------------------

const PROPS = new Set(["value", "checked", "selected", "disabled"]);

function setAttr(el, k, v) {
  if (PROPS.has(k) && k in el) {
    el[k] = k === "value" ? v : v !== null;
    if (k !== "value") {
      if (v === null) el.removeAttribute(k);
      else el.setAttribute(k, "");
    }
    return;
  }
  if (v === null) el.removeAttribute(k);
  else el.setAttribute(k, v);
}

function create(v, island, svg) {
  if (typeof v === "string") return document.createTextNode(v);
  if (v.r !== undefined) {
    const span = document.createElement("span");
    span.style.display = "contents";
    span.innerHTML = v.r;
    return span;
  }
  const inSvg = svg || v.t === "svg";
  const el = inSvg ? document.createElementNS(SVG, v.t) : document.createElement(v.t);
  for (const [k, val] of Object.entries(v.a || {})) setAttr(el, k, val);
  bind(el, v.e || {}, island);
  if (v.s) new Stage(el, island, v);
  for (const c of v.c || []) el.appendChild(create(c, island, inSvg && v.t !== "foreignObject"));
  return el;
}

// Events: the element keeps the number of each handler; one listener per event name.
function bind(el, events, island) {
  const old = el.__facile || {};
  for (const name of Object.keys(old)) {
    if (!(name in events)) {
      el.removeEventListener(name, old[name].listener);
      delete old[name];
    }
  }
  for (const [name, handler] of Object.entries(events)) {
    if (old[name]) {
      old[name].handler = handler;
      continue;
    }
    const entry = { handler, listener: null };
    entry.listener = (e) => island.event(e, name, entry.handler);
    el.addEventListener(name, entry.listener);
    old[name] = entry;
  }
  el.__facile = old;
}

function same(a, b) {
  if (typeof a === "string" || typeof b === "string") return typeof a === typeof b;
  if ((a.r !== undefined) !== (b.r !== undefined)) return false;
  // A canvas that becomes a 3D scene (or stops being one) is another canvas.
  if (!a.s !== !b.s) return false;
  return a.t === b.t && (a.a || {}).key === (b.a || {}).key;
}

function patch(parent, node, old, now, island, svg) {
  if (!same(old, now)) {
    const fresh = create(now, island, svg);
    parent.replaceChild(fresh, node);
    return;
  }
  if (typeof now === "string") {
    if (old !== now) node.nodeValue = now;
    return;
  }
  if (now.r !== undefined) {
    if (old.r !== now.r) node.innerHTML = now.r;
    return;
  }
  const inSvg = svg || now.t === "svg";
  const oa = old.a || {};
  const na = now.a || {};
  for (const k of Object.keys(oa)) if (!(k in na)) setAttr(node, k, null);
  for (const [k, v] of Object.entries(na)) {
    if (oa[k] !== v || (PROPS.has(k) && k in node && String(node[k]) !== v)) setAttr(node, k, v);
  }
  bind(node, now.e || {}, island);
  if (now.s && node.__stage) node.__stage.update(now);
  patchChildren(node, old.c || [], now.c || [], island, inSvg && now.t !== "foreignObject");
}

function patchChildren(el, olds, nows, island, svg) {
  const nodes = Array.from(el.childNodes);
  const n = Math.min(olds.length, nows.length);
  for (let i = 0; i < n; i++) patch(el, nodes[i], olds[i], nows[i], island, svg);
  for (let i = olds.length; i < nows.length; i++) el.appendChild(create(nows[i], island, svg));
  for (let i = olds.length - 1; i >= nows.length; i--) el.removeChild(nodes[i]);
}

// ----- requests ----------------------------------------------------------

// A JSON request: `{ok: data}`, or `{err: message}` when it fails.
async function request(method, url, body) {
  try {
    const init = { method, headers: { accept: "application/json" } };
    if (body !== undefined) {
      init.body = JSON.stringify(body);
      init.headers["content-type"] = "application/json";
    }
    const r = await fetch(url, init);
    const text = await r.text();
    let data = null;
    try {
      data = text ? JSON.parse(text) : null;
    } catch (_) {
      data = text;
    }
    if (r.ok) return { ok: data };
    return { err: (data && data.error) || r.status + " " + r.statusText };
  } catch (err) {
    return { err: String(err.message || err) };
  }
}

// ----- shared data: `query`, `mutate`, `invalidate`, `set_query` -----------

// The data of the page, by key: one request and one value for all the
// islands that ask for the same key.
const queries = new Map(); // key -> { url, has, data, time, loading, again, subs }

function queryOf(key) {
  let q = queries.get(key);
  if (!q) {
    q = { url: null, has: false, data: null, time: 0, loading: false, again: false, subs: new Set() };
    queries.set(key, q);
  }
  return q;
}

// Tells the islands that show a key; those that left the page are forgotten.
function tell(subs, result) {
  for (const sub of [...subs]) {
    if (!sub.island.el.isConnected) subs.delete(sub);
    else sub.island.callback(sub.cb, result);
  }
}

// One request at a time for a key: the islands that ask meanwhile wait for it.
async function refetch(key) {
  const q = queries.get(key);
  if (!q || q.url === null) return;
  if (q.loading) {
    // The data changed while it was on its way: asked again when it is back.
    q.again = true;
    return;
  }
  q.loading = true;
  const result = await request("GET", q.url);
  q.loading = false;
  if (q.again) {
    q.again = false;
    refetch(key);
    return;
  }
  if ("ok" in result) {
    q.has = true;
    q.data = result.ok;
    q.time = Date.now();
  }
  tell(q.subs, result);
}

// The queries whose key starts with one of `prefixes` are stale: those that
// an island shows are fetched again now, the others the next time they are asked.
function invalidate(prefixes) {
  for (const [key, q] of queries) {
    if (!prefixes.some((p) => key.startsWith(p))) continue;
    q.time = 0;
    for (const sub of [...q.subs]) if (!sub.island.el.isConnected) q.subs.delete(sub);
    if (q.subs.size) refetch(key);
  }
}

// ----- a value followed: `watch` -------------------------------------------

const KEPT = "facile:"; // the keys of `save` in localStorage and sessionStorage
const watchers = new Map(); // "local key" or "session key" -> Set of { island, cb }

// `{storage: :session}` is the tab's sessionStorage; the site's localStorage otherwise.
function storageOf(name) {
  try {
    return name === "session" ? sessionStorage : localStorage;
  } catch (_) {
    return null; // storage refused (a sandboxed frame, some private modes)
  }
}

function keptValue(text) {
  if (text === null || text === undefined) return { none: true };
  try {
    return { some: JSON.parse(text) };
  } catch (_) {
    return { none: true };
  }
}

function readKept(storage, key) {
  try {
    return keptValue(storageOf(storage).getItem(KEPT + key));
  } catch (_) {
    return { none: true };
  }
}

function tellWatchers(key, result) {
  const subs = watchers.get(key);
  if (subs) tell(subs, result);
}

// Another tab saved a value of the site: the islands that follow it here are told.
window.addEventListener("storage", (e) => {
  let local = null;
  try {
    local = localStorage;
  } catch (_) {}
  if (e.key && e.key.startsWith(KEPT) && e.storageArea === local) tellWatchers("local " + e.key.slice(KEPT.length), keptValue(e.newValue));
});

// ----- the address: `location`, `navigate(url {reload: false})` -------------

const followers = new Set(); // { island, cb }: the islands that follow the address

function here() {
  const query = {};
  for (const [k, v] of new URLSearchParams(location.search)) query[k] = v;
  return { path: location.pathname, query, hash: location.hash, url: location.pathname + location.search + location.hash };
}

// The islands that follow the address get the new one.
function moved() {
  tell(followers, { value: here() });
}

// Changes the address without loading a page; `false` when it must be loaded
// (another site, or a browser without history).
function go(url, replace) {
  let to;
  try {
    to = new URL(url, location.href);
  } catch (_) {
    return false;
  }
  if (to.origin !== location.origin || !window.history || !history.pushState) return false;
  if (replace) history.replaceState(null, "", to.href);
  else history.pushState(null, "", to.href);
  moved();
  // Like a new page: at the top, or at the element of the `#fragment`.
  const target = to.hash && document.getElementById(decodeURIComponent(to.hash.slice(1)));
  if (target) target.scrollIntoView();
  else window.scrollTo(0, 0);
  return true;
}

window.addEventListener("popstate", moved);

// A link of an island that follows the address changes it without loading a
// page, unless it asks for something else: another window, a download, a
// page of the server (`rel="external"`), another site, an anchor of this
// page, a key held or another button.
document.addEventListener("click", (e) => {
  if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || !followers.size) return;
  const a = e.target && e.target.closest && e.target.closest("a[href]");
  if (!a) return;
  const owner = a.closest("facile-island");
  if (!owner || !owner.__island || ![...followers].some((f) => f.island === owner.__island)) return;
  const target = a.getAttribute("target");
  if ((target && target !== "_self") || a.hasAttribute("download") || /(^|\s)external(\s|$)/.test(a.getAttribute("rel") || "")) return;
  const to = new URL(a.href, location.href);
  if (to.origin !== location.origin) return;
  if (to.hash && to.pathname === location.pathname && to.search === location.search) return;
  if (go(to.href, false)) e.preventDefault();
});

// ----- records kept in the browser: `browser.save`, `browser.all`... ------

// One IndexedDB database for the site: the records of every collection,
// under `[collection, id]`, and the last id given in each collection.
const IDB = "facile";
let idb = null;

function openIdb() {
  if (!idb) {
    idb = new Promise((resolve, reject) => {
      if (typeof indexedDB === "undefined") return reject(new Error("this browser keeps no records (no IndexedDB)"));
      const r = indexedDB.open(IDB, 1);
      r.onupgradeneeded = () => {
        r.result.createObjectStore("records", { keyPath: ["c", "id"] });
        r.result.createObjectStore("ids");
      };
      r.onsuccess = () => resolve(r.result);
      r.onerror = () => reject(r.error);
      r.onblocked = () => reject(new Error("the records of the browser are held by an older page of the site: close it"));
    });
    idb.catch(() => {
      idb = null; // tried again at the next effect
    });
  }
  return idb;
}

// Runs `work(stores)` in a transaction; its value once the transaction is done.
async function transaction(mode, work) {
  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const t = db.transaction(["records", "ids"], mode);
    let result;
    t.oncomplete = () => resolve(result);
    t.onerror = () => reject(t.error);
    t.onabort = () => reject(t.error || new Error("aborted"));
    work(t.objectStore("records"), t.objectStore("ids"), (v) => {
      result = v;
    });
  });
}

// Every key of a collection: from `[c, -Infinity]`, below every id, to `[c, []]`, above every id.
const inCollection = (c) => IDBKeyRange.bound([c, -Infinity], [c, []]);

const sameValue = (a, b) => a === b || JSON.stringify(a) === JSON.stringify(b);

function compare(a, b) {
  if (a === b) return 0;
  if (a === undefined || a === null) return 1; // empty fields last
  if (b === undefined || b === null) return -1;
  if (typeof a === "number" && typeof b === "number") return a - b;
  return String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0;
}

// The records of `where`, sorted by `order_by`, cut by `offset` and `limit`.
function select(records, e) {
  let out = records;
  if (e.where) out = out.filter((r) => Object.entries(e.where).every(([k, v]) => sameValue(r[k], v)));
  if (e.order_by) {
    const k = e.order_by;
    out = out.slice().sort((x, y) => (e.desc ? -1 : 1) * compare(x[k], y[k]));
  }
  const from = e.offset || 0;
  return out.slice(from, e.limit === undefined || e.limit === null ? undefined : from + e.limit);
}

function allOf(e) {
  return transaction("readonly", (records, _, done) => {
    const r = records.getAll(inCollection(e.collection));
    r.onsuccess = () => done(select(r.result.map((x) => x.v), e));
  });
}

const browserWatchers = new Map(); // collection -> Set of { island, cb, effect }

// What a collection holds now, for the islands that watch it here.
async function tellCollection(collection) {
  const subs = browserWatchers.get(collection);
  if (!subs) return;
  for (const sub of [...subs]) {
    if (!sub.island.el.isConnected) {
      subs.delete(sub);
      continue;
    }
    let result;
    try {
      result = { ok: await allOf(sub.effect) };
    } catch (err) {
      result = { err: String(err.message || err) };
    }
    if (subs.has(sub)) sub.island.callback(sub.cb, result);
  }
}

// The other tabs of the site hear of each change.
const channel = typeof BroadcastChannel === "undefined" ? null : new BroadcastChannel("facile:records");
if (channel) channel.onmessage = (m) => m.data && tellCollection(m.data.collection);

function changed(collection) {
  tellCollection(collection);
  if (channel) channel.postMessage({ collection });
}

async function browserEffect(e) {
  const c = e.collection;
  switch (e.effect) {
    case "browser_save": {
      const saved = await transaction("readwrite", (records, ids, done) => {
        const record = Object.assign({}, e.record);
        const last = ids.get(c);
        last.onsuccess = () => {
          const n = Number(last.result) || 0;
          if (record.id === undefined || record.id === null) {
            record.id = n + 1;
            ids.put(record.id, c);
          } else if (typeof record.id === "number" && record.id > n) {
            ids.put(record.id, c); // the next ids come after the ones given
          }
          records.put({ c, id: record.id, v: record });
          done(record);
        };
      });
      changed(c);
      return { ok: saved };
    }
    case "browser_find": {
      const found = await transaction("readonly", (records, _, done) => {
        const r = records.get([c, e.id]);
        r.onsuccess = () => done(r.result);
      });
      return found ? { some: found.v } : { none: true };
    }
    case "browser_all":
      return { ok: await allOf(e) };
    case "browser_delete": {
      const there = await transaction("readwrite", (records, _, done) => {
        const r = records.getKey([c, e.id]);
        r.onsuccess = () => {
          done(r.result !== undefined);
          if (r.result !== undefined) records.delete([c, e.id]);
        };
      });
      if (there) changed(c);
      return { ok: there };
    }
    case "browser_clear": {
      const n = await transaction("readwrite", (records, _, done) => {
        const r = records.count(inCollection(c));
        r.onsuccess = () => {
          done(r.result);
          records.delete(inCollection(c));
        };
      });
      if (n) changed(c);
      return { ok: n };
    }
  }
}

// ----- 3D: `scene3d` -------------------------------------------------------

// The 3D module (Active's scene, renderer and physics, in a WebAssembly of
// its own) is loaded by the first scene of a page, and only then.
const SCENE_URL = "/_facile/scene.js";
let sceneModule = null;

function loadScene() {
  if (!sceneModule) {
    sceneModule = import(SCENE_URL).then(async (m) => {
      await m.default({ module_or_path: m.wasmUrl });
      return m;
    });
  }
  return sceneModule;
}

// The keys a scene keeps for itself when it listens to the keyboard: the page does not scroll.
const SCENE_KEYS = new Set(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", " "]);

// A canvas and its scene: gives the descriptions to the module as they
// come, draws before each repaint, and tells the island what happens.
class Stage {
  constructor(canvas, island, v) {
    this.canvas = canvas;
    this.island = island;
    this.description = JSON.stringify(v.s);
    this.events = v.se || {};
    this.every = Number(v.s.every) || 0;
    this.scene = null;
    this.last = 0; // the time of the last frame
    this.told = -Infinity; // the time of the last `on_frame`
    this.moved = null; // the last move of the pointer, told once per frame
    this.pushes = []; // the pushes asked before the module was there
    this.over = false;
    canvas.__stage = this;
    this.listen();
    loadScene()
      .then((m) => {
        if (this.over) return;
        this.scene = new m.Scene3d(canvas, this.description);
        for (const [id, x, y, z] of this.pushes.splice(0)) this.scene.push(id, x, y, z);
        canvas.dataset.scene3d = "live";
        requestAnimationFrame((t) => this.frame(t));
      })
      .catch((err) => {
        // No WebGL 2, or a module that did not load: the canvas stays empty.
        this.over = true;
        canvas.dataset.scene3d = "failed";
        console.error("Facile: scene3d:", err);
      });
  }

  // A new view: the module is told only when the description changed.
  update(v) {
    this.events = v.se || {};
    this.every = Number(v.s.every) || 0;
    const description = JSON.stringify(v.s);
    if (description === this.description) return;
    this.description = description;
    if (this.scene) this.scene.update(description);
  }

  frame(t) {
    if (this.over) return;
    if (!this.canvas.isConnected) return this.stop();
    const dt = this.last ? Math.min((t - this.last) / 1000, 0.1) : 0;
    this.last = t;
    const frame = "frame" in this.events && t - this.told >= this.every;
    const text = this.scene.frame(dt, frame || "collision" in this.events);
    requestAnimationFrame((next) => this.frame(next));
    if (this.moved) {
      const e = this.moved;
      this.moved = null;
      this.pointer("move", e);
    }
    if (!text) return;
    const info = JSON.parse(text);
    // The numbers of the handlers change with each view: read again each time.
    for (const hit of info.collisions) if ("collision" in this.events) this.tell("collision", hit);
    if (frame && "frame" in this.events) {
      this.told = t;
      this.tell("frame", { time: info.time, dt: info.dt, bodies: info.bodies });
    }
  }

  tell(name, value) {
    this.island.sceneEvent(this.events[name], value);
  }

  // Where the pointer is, from -1 to 1 (`y` up), and the mesh under it.
  pointer(type, e) {
    if (!this.scene || !("pointer" in this.events)) return;
    const box = this.canvas.getBoundingClientRect();
    const x = ((e.clientX - box.left) / Math.max(box.width, 1)) * 2 - 1;
    const y = 1 - ((e.clientY - box.top) / Math.max(box.height, 1)) * 2;
    const hit = this.scene.pick(x, y);
    this.tell("pointer", { type, x, y, button: e.button, pressed: e.buttons !== 0, hit: hit ? JSON.parse(hit) : null });
  }

  key(type, e) {
    if (!("key" in this.events)) return;
    if (SCENE_KEYS.has(e.key)) e.preventDefault();
    this.tell("key", { type, key: e.key, code: e.code, repeat: e.repeat });
  }

  listen() {
    const on = (name, f) => this.canvas.addEventListener(name, f);
    on("pointerdown", (e) => this.pointer("down", e));
    on("pointerup", (e) => this.pointer("up", e));
    on("pointermove", (e) => {
      this.moved = e;
    });
    on("keydown", (e) => this.key("down", e));
    on("keyup", (e) => this.key("up", e));
  }

  push(id, impulse) {
    const [x, y, z] = impulse.map(Number);
    if (this.scene) this.scene.push(id, x, y, z);
    else if (!this.over) this.pushes.push([id, x, y, z]);
  }

  // The canvas left the page: the module gives its memory and its WebGL context back.
  stop() {
    this.over = true;
    if (this.scene) this.scene.free();
    this.scene = null;
    this.canvas.__stage = null;
  }
}

// ----- islands ----------------------------------------------------------

function eventValue(e, name) {
  const t = e.target;
  if (name === "submit") {
    e.preventDefault();
    const data = {};
    for (const [k, v] of new FormData(t).entries()) data[k] = typeof v === "string" ? v : v.name;
    return [JSON.stringify(data), 1];
  }
  if (name.startsWith("key")) return [e.key, 0];
  if (t && t.type === "checkbox") return [String(t.checked), 0];
  if (t && "value" in t && t.value !== undefined && name !== "click") return [String(t.value), 0];
  return ["", 0];
}

// The address of a socket: `/chat/ada` is on this site, with `wss` when the page came by `https`.
function socketUrl(url) {
  const u = new URL(url, location.href);
  if (u.protocol === "http:") u.protocol = "ws:";
  else if (u.protocol === "https:") u.protocol = "wss:";
  return u.href;
}

// Messages sent while the socket is not open wait, up to this many.
const SOCKET_QUEUE = 256;

class Island {
  constructor(el) {
    this.el = el;
    this.name = el.dataset.component;
    this.id = -1;
    this.view = null;
    this.link = null; // its socket (`ws_open`)
    this.events = null; // its events (`sse_open`)
    el.__island = this;
  }

  // ----- the island's socket ---------------------------------------------

  socketOpen(url, cb) {
    this.socketDrop();
    this.link = { url, cb, ws: null, queue: [], tries: 0, timer: 0, over: false, down: false };
    this.socketConnect(this.link);
  }

  socketConnect(link) {
    let ws;
    try {
      ws = new WebSocket(socketUrl(link.url));
    } catch (err) {
      // An address that is not one, or one the page's policy refuses.
      link.over = true;
      this.callback(link.cb, { ws: { type: "close", code: 1006, reason: String(err.message || err) } });
      return;
    }
    link.ws = ws;
    ws.onopen = () => {
      link.tries = 0;
      link.down = false;
      for (const text of link.queue.splice(0)) ws.send(text);
      this.callback(link.cb, { ws: { type: "open" } });
    };
    ws.onmessage = (e) => {
      if (typeof e.data === "string") this.callback(link.cb, { ws: { type: "message", text: e.data } });
    };
    ws.onclose = (e) => {
      link.ws = null;
      // Told once: the tries that fail while it is down say nothing more.
      if (!link.down) {
        link.down = true;
        this.callback(link.cb, { ws: { type: "close", code: e.code, reason: e.reason } });
      }
      if (link.over) return;
      // Opened again, waiting longer each time: about 1 s, 2 s, 4 s... up to 30 s.
      const wait = Math.min(30000, 1000 * 2 ** link.tries) * (0.75 + Math.random() / 2);
      link.tries += 1;
      link.timer = setTimeout(() => this.socketConnect(link), wait);
    };
  }

  socketSend(text) {
    const link = this.link;
    if (!link || link.over) return;
    if (link.ws && link.ws.readyState === WebSocket.OPEN) link.ws.send(text);
    else if (link.queue.push(text) > SOCKET_QUEUE) link.queue.shift();
  }

  // `ws_close()`: closed for good; the island is told by the socket's last event.
  socketClose() {
    const link = this.link;
    if (!link || link.over) return;
    link.over = true;
    clearTimeout(link.timer);
    if (link.ws) link.ws.close(1000);
  }

  // ----- the island's events (`sse_open`) ----------------------------------

  eventsOpen(url, cb, names) {
    this.eventsDrop();
    let source;
    try {
      source = new EventSource(url);
    } catch (err) {
      this.callback(cb, { sse: { type: "error", data: String(err.message || err) } });
      return;
    }
    const link = { source, down: false };
    this.events = link;
    source.onopen = () => {
      link.down = false;
      this.callback(cb, { sse: { type: "open" } });
    };
    const got = (e) => this.callback(cb, { sse: { type: "message", event: e.type, data: e.data, id: e.lastEventId } });
    for (const name of names) source.addEventListener(name, got);
    // The browser connects again by itself: told once while it is down.
    source.onerror = () => {
      if (link.down) return;
      link.down = true;
      this.callback(cb, { sse: { type: "error" } });
    };
  }

  eventsDrop() {
    const link = this.events;
    if (!link) return;
    this.events = null;
    link.source.onopen = link.source.onerror = null;
    link.source.close();
  }

  // Another socket takes the place of this one: it ends without a word.
  socketDrop() {
    const link = this.link;
    if (!link) return;
    link.over = true;
    clearTimeout(link.timer);
    if (link.ws) {
      link.ws.onopen = link.ws.onmessage = link.ws.onclose = null;
      link.ws.close(1000);
    }
    this.link = null;
  }

  async start() {
    await load(this.name, this.el.dataset.src);
    const [np, nl] = put(this.name);
    const [pp, pl] = put(this.el.dataset.props || "{}");
    wasm.facile_mount(np, nl, pp, pl);
    this.apply(out(), true);
    this.el.dataset.live = "";
  }

  apply(answer, first) {
    if (answer.error) return;
    if (answer.id !== undefined) this.id = answer.id;
    const kids = answer.vdom && answer.vdom.t === "facile-fragment" ? answer.vdom.c || [] : [answer.vdom];
    if (first) {
      // The server's HTML is the same view: built again with its handlers.
      this.el.replaceChildren(...kids.map((k) => create(k, this, false)));
    } else {
      patchChildren(this.el, this.view, kids, this, false);
    }
    this.view = kids;
    for (const effect of answer.effects || []) this.run(effect);
  }

  event(e, name, handler) {
    const [value, kind] = eventValue(e, name);
    const [vp, vl] = put(value);
    wasm.facile_event(this.id, handler, vp, vl, kind);
    this.apply(out(), false);
  }

  callback(cb, result) {
    const [vp, vl] = put(JSON.stringify(result));
    wasm.facile_callback(this.id, cb, vp, vl);
    this.apply(out(), false);
  }

  // What happens in a 3D scene: a frame, the pointer, a key, a collision.
  sceneEvent(handler, value) {
    if (handler === undefined) return;
    const [vp, vl] = put(JSON.stringify(value));
    wasm.facile_event(this.id, handler, vp, vl, 2);
    this.apply(out(), false);
  }

  // `query`: this island shows the data of a key, now and each time it changes.
  query(effect) {
    const q = queryOf(effect.key);
    q.url = effect.url;
    for (const sub of [...q.subs]) if (sub.island === this) q.subs.delete(sub);
    q.subs.add({ island: this, cb: effect.cb });
    // From the cache first; fetched again behind unless it is fresh enough.
    if (q.has) this.callback(effect.cb, { ok: q.data });
    if (!q.has || Date.now() - q.time >= effect.stale * 1000) {
      if (!q.loading) refetch(effect.key);
    }
  }

  // `watch`: this island follows a value kept by `save`.
  watch(effect) {
    const key = effect.storage + " " + effect.key;
    let subs = watchers.get(key);
    if (!subs) watchers.set(key, (subs = new Set()));
    for (const sub of [...subs]) if (sub.island === this) subs.delete(sub);
    subs.add({ island: this, cb: effect.cb });
    this.callback(effect.cb, readKept(effect.storage, effect.key));
  }

  // `location`: this island follows the address of the page.
  location(effect) {
    for (const f of [...followers]) if (f.island === this) followers.delete(f);
    followers.add({ island: this, cb: effect.cb });
    this.callback(effect.cb, { value: here() });
  }

  // `browser.watch`: this island shows the records of a collection, now and at each change.
  browserWatch(effect) {
    let subs = browserWatchers.get(effect.collection);
    if (!subs) browserWatchers.set(effect.collection, (subs = new Set()));
    for (const sub of [...subs]) if (sub.island === this) subs.delete(sub);
    const sub = { island: this, cb: effect.cb, effect };
    subs.add(sub);
    allOf(effect).then(
      (list) => subs.has(sub) && this.callback(effect.cb, { ok: list }),
      (err) => subs.has(sub) && this.callback(effect.cb, { err: String(err.message || err) }),
    );
  }

  async run(effect) {
    switch (effect.effect) {
      case "fetch":
        this.callback(effect.cb, await request(effect.method, effect.url, effect.body));
        break;
      case "query":
        // After the view of this message is in the page, like every result.
        await null;
        this.query(effect);
        break;
      case "mutate": {
        const result = await request(effect.method, effect.url, effect.body);
        this.callback(effect.cb, result);
        if ("ok" in result) invalidate(effect.invalidates || []);
        break;
      }
      case "drop_query": {
        // This island no longer shows the key: it is not told, nor fetched for, any more.
        const q = queries.get(effect.key);
        if (q) for (const sub of [...q.subs]) if (sub.island === this) q.subs.delete(sub);
        break;
      }
      case "invalidate":
        invalidate(effect.keys || []);
        break;
      case "set_query": {
        await null;
        const q = queryOf(effect.key);
        q.has = true;
        q.data = effect.value;
        q.time = Date.now();
        // A request on its way would bring back what this replaces: asked again after it.
        if (q.loading) q.again = true;
        tell(q.subs, { ok: q.data });
        break;
      }
      case "after":
        setTimeout(() => this.callback(effect.cb, { tick: true }), effect.ms);
        break;
      case "save": {
        const text = JSON.stringify(effect.value);
        try {
          storageOf(effect.storage).setItem(KEPT + effect.key, text);
        } catch (err) {
          console.error("Facile: save:", err);
        }
        // The islands of this page that follow the key (the other tabs are told by the browser).
        await null;
        tellWatchers(effect.storage + " " + effect.key, keptValue(text));
        break;
      }
      case "load":
        this.callback(effect.cb, readKept(effect.storage, effect.key));
        break;
      case "location":
        await null;
        this.location(effect);
        break;
      case "browser_watch":
        await null;
        this.browserWatch(effect);
        break;
      case "browser_save":
      case "browser_find":
      case "browser_all":
      case "browser_delete":
      case "browser_clear": {
        let result;
        try {
          result = await browserEffect(effect);
        } catch (err) {
          result = { err: String(err.message || err) };
          // Told in the console when no message can tell it: a write without a function, a `find`.
          if (effect.cb === undefined || effect.effect === "browser_find") console.error("Facile: " + effect.effect.replace("_", ".") + ":", err);
        }
        if (effect.cb !== undefined) {
          if (effect.effect === "browser_find" && result.err !== undefined) result = { none: true };
          this.callback(effect.cb, result);
        }
        break;
      }
      case "watch":
        await null;
        this.watch(effect);
        break;
      case "push3d":
        for (const canvas of this.el.querySelectorAll("canvas[data-scene3d]")) {
          if (canvas.__stage) canvas.__stage.push(effect.id, effect.impulse);
        }
        break;
      case "navigate":
        await null;
        if (effect.reload === false && go(effect.url, effect.replace)) break;
        if (effect.replace) location.replace(effect.url);
        else location.assign(effect.url);
        break;
      case "focus": {
        const el = document.querySelector(effect.selector);
        if (el) el.focus();
        break;
      }
      case "ws_open":
        this.socketOpen(effect.url, effect.cb);
        break;
      case "ws_send":
        this.socketSend(effect.text);
        break;
      case "ws_close":
        this.socketClose();
        break;
      case "sse_open":
        this.eventsOpen(effect.url, effect.cb, effect.events || ["message"]);
        break;
      case "sse_close":
        this.eventsDrop();
        break;
    }
  }
}

function start(root) {
  const islands = root.querySelectorAll("facile-island:not([data-live])");
  if (!islands.length) return;
  const begin = (el) => new Island(el).start().catch((err) => console.error("Facile:", err));
  // Islands come to life when they are about to be seen. An island has no
  // box of its own (`display: contents`): its first element is watched.
  const owner = new Map();
  const seen = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (!e.isIntersecting) continue;
        seen.unobserve(e.target);
        begin(owner.get(e.target));
      }
    },
    { rootMargin: "200px" },
  );
  for (const el of islands) {
    const watched = el.firstElementChild;
    if (!watched || typeof IntersectionObserver === "undefined") {
      begin(el);
      continue;
    }
    owner.set(watched, el);
    seen.observe(watched);
  }
}

if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", () => start(document));
else start(document);

export { start };
