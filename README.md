<div align="center">

# Facile

**The full-stack web framework of the [Rythme](https://github.com/maxlestage/Rythme) language.**

A server as fast as Vitesse, middlewares, an ORM that talks to all your databases, and a WebAssembly front end: all written in Rythme, from the server to the browser.

**English** · [Français](README.fr.md)

</div>

---

```rythme
use client/compteur

tasks = model("tasks" {
  title: field(:text {required: true max: 120})
  done: field(:bool {default: false})
})

fn home(req) = page({title: "My tasks" lang: "en"} [
  h1("Hello 👋")
  island(compteur.component {depart: 0})
])

app("Tasks")
  |> models([tasks])
  |> resource("/api/tasks" tasks)      # GET, POST, PUT, PATCH, DELETE, validated
  |> on_get("/" home)
  |> middleware(mw.shield())            # WAF, CSP, CSRF, rate limit...
```

```sh
facile dev     # http://localhost:3000
```

That is a whole application: a page rendered by the server with its SEO, a REST API stored in a
database and checked by the rules of the fields, a component that lives in the browser thanks to
Rythme compiled to WebAssembly, and a security shield in front of every request.

## Why Facile

| | |
|---|---|
| ⚡ **As fast as Vitesse** | One thread per core, epoll, pipelining, no lock and no allocation on the way of a request. On Vitesse's own benchmark, Facile and Vitesse are neck and neck, far ahead of actix-web and axum (see below). |
| ♻️ **The cache of purity** | Rythme is purely functional: a response that only reads its path is kept and given again for ~70 ns of CPU, with nothing to configure. Facile watches what the handler reads (headers, database, clock, files) and only keeps what is safe. |
| 🧅 **Middlewares** | In Rythme (`fn(req next)`), or native in Rust with `mw`: WAF, robots, security headers and CSP, CSRF, CORS, rate limits, Basic/Bearer, idempotency keys, gzip, request ids, logs. For the whole application, a group (`mount`) or one route. |
| 🗄️ **An ORM that does it all** | Models, composable queries, validation, relations (`include`), aggregates, pages, transactions (savepoints), hand-written SQL, automatic and versioned migrations, seeds, a key-value store (`kv`), a REST API in one line. In memory (kept in a file if you wish), SQLite, PostgreSQL, MySQL/MariaDB, Redis, MongoDB or Nuage DB (a folder while you develop, a server in production): the database is a URL. |
| 🏝️ **A WebAssembly front end** | Components are written in Rythme (`init`, `update`, `view`, effects) and run in the browser. The server sends their first view as HTML; only what changes is written again. Islands share their data (`query`, `mutate`: one request and one value for every island that asks the same key) and a state kept in the browser (`save`, `watch`). |
| 🧊 **3D, with physics** | `scene3d({camera lights meshes})` in the view of an island: a scene described as data, drawn with WebGL 2 (lights, shadows, textures) and moved by rigid-body physics (masses, gravity, forces, collisions), with the engines of [Active](https://github.com/maxlestage/Active). Its module is loaded only by the pages that have a scene. |
| 🔌 **WebSocket** | `on_ws(app "/chat/:name" chat)`: the handler gets each event of a socket and returns what to do (`ws.send`, `ws.join`, `ws.broadcast`, `ws.close`). Rooms are shared by the workers, an ordinary route talks to them with `ws.publish`, and an island lives on a socket with `ws_open`. The handshake goes through the shield, and only your own pages may connect. |
| 🔒 **HTTPS, HTTP/2 and HTTP/3** | `settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem" redirect: 80}})`, or `TLS_CERT` and `TLS_KEY`: the server speaks HTTPS itself (TLS 1.2 and 1.3), HTTP/2 with the clients that ask for it and `wss://`, on one port, with the limits a server needs; `http3: true` adds HTTP/3 over QUIC on the UDP port of the same number (`--features http3`). Routes, middlewares and the cache stay the same; a renewed certificate is read again on `SIGHUP`. |
| 🔎 **Pages and SEO** | `page({...})` writes the whole `<head>`: title, description, canonical URL, Open Graph, Twitter, JSON-LD, hreflang. `markdown()` renders documentation, with Rythme code colored. |
| 📈 **Operations** | `health()`, `metrics()` (Prometheus) and `api_docs()` (OpenAPI 3.1 and Swagger UI, from your routes and models) are one line each; `pwa()` makes the application installable and usable offline; pages get a built-in theme, view transitions and prefetching, under a Content-Security-Policy that allows exactly what they write. |
| 🔑 **Sessions and accounts** | `req.session()` keeps a record in a signed cookie. `auth.accounts()` adds the pages to sign up, log in, reset a password and turn on two-factor codes, `req.user()`, `auth.login_required` and `auth.admin_required`: Argon2id, counted failures, signed single-use links, secrets encrypted at rest. |
| 🗂 **Admin panel** | `admin_panel({models: [tasks auth.users]})` gives the models a dashboard, lists with search, sorting, filters and pages, and forms checked by the rules of their fields. Administrators get in; fields named `password`, `secret` or `token` are never shown. |
| 🛡️ **Safe by default** | Parameterized SQL, escaped texts, checked headers, request smuggling refused, size and time limits, `HttpOnly`/`SameSite` cookies. |
| 🚀 **Ready to deploy** | `facile new` writes a Dockerfile, `heroku.yml`, `app.json` and a GitHub Actions CI. |

## Getting started

```sh
cargo install --git https://github.com/maxlestage/Facile facile --locked
facile new my-app
cd my-app && facile dev
```

| Command | Effect |
|---|---|
| `facile new NAME` | a whole application, with its tests, ready to deploy (`--minimal`: one page) |
| `facile dev` | serves with live reload and detailed errors |
| `facile serve` | serves for production (`PORT`, `WEB_CONCURRENCY`, `DATABASE_URL` or `NUAGE_URL`) |
| `facile check` | checks the whole application, without running it |
| `facile test` | runs the tests written in Rythme against the application, in memory (`client.get`, `client.post`, `client.login`) |
| `facile make:model`, `make:api`, `make:page`, `make:migration`, `make:test`, `make:auth`, `make:admin` | generators: they write the code and add it to `app.ry` |
| `facile routes` | lists the routes, with what each one does |
| `facile doctor` | checks what the project needs: the application, the database, `APP_KEY`, the port |
| `facile db:migrate`, `db:status`, `db:seed` | runs the migrations that have not run yet, lists them, runs the seeds |
| `facile nuage create` | makes the application's database on a Nuage DB server |
| `facile reference` | every function of Facile, as Markdown |

The whole documentation is in [`site/docs/en`](site/docs/en) (and on the site, served by Facile itself, also exported to [GitHub Pages](https://maxlestage.github.io/Facile/)): [getting started](site/docs/en/start.md), [routes](site/docs/en/routes.md), [requests and responses](site/docs/en/requests.md), [middlewares](site/docs/en/middlewares.md), [ORM](site/docs/en/orm.md), [Nuage DB](site/docs/en/nuage.md), [views and SEO](site/docs/en/views.md), [WebAssembly islands](site/docs/en/islands.md), [3D in an island](site/docs/en/3d.md), [WebSocket](site/docs/en/websocket.md), [authentication](site/docs/en/authentication.md), [admin panel](site/docs/en/admin.md), [security](site/docs/en/security.md), [operations](site/docs/en/operations.md), [deploying](site/docs/en/deploy.md), [the command](site/docs/en/cli.md), [generators](site/docs/en/generators.md), [testing](site/docs/en/testing.md), [reference](site/docs/en/reference.md).

## Performance

Vitesse's benchmark, its routes written in Rythme (`bench/app.ry`), Facile and Vitesse measured in turn (`bench/ab.sh`, median of 7 runs, 128 connections, server on 2 cores):

| Scenario | Facile | Vitesse | Difference |
|---|--:|--:|--:|
| `GET /` (text) | 182,211 | 176,846 | +3.0% |
| `GET /json` | 185,985 | 184,331 | +0.9% |
| `GET /json`, 12 browser headers | 165,742 | 172,452 | −3.9% |
| `GET /users/:id` (parameter + JSON) | 193,260 | 184,753 | **+4.6%** |
| `POST /echo` (JSON read and sent back) | 151,567 | 179,761 | −15.7% |
| `GET /` pipelined ×16 | 1,834,231 | 1,817,494 | +0.9% |

Requests per second. Facile and Vitesse are neck and neck: since November 2026 Vitesse has an engine per thread like Facile's, and the differences on four scenarios are within the noise of the machine (5%). Facile leads on `/users/:id` thanks to its cache of pure responses (the response is kept, the handler does not run again); Vitesse leads with a browser's request, and clearly on the JSON echo, where each request really goes through the Rythme interpreter (reading the JSON into values, calling the handler, writing the JSON).

Against actix-web and axum the gap is clear: +3% to +26% over actix-web, +71% to +101% over axum, and pipelined twice actix-web and 11 times axum. Every measure, with and without the cache, and the method: [`site/docs/en/performance.md`](site/docs/en/performance.md).


## How it is made

| Folder | Content |
|---|---|
| [`crates/facile`](crates/facile) | the server and the `facile` command: the engine ([`server`](crates/facile/src/server/mod.rs), with [WebSocket](crates/facile/src/server/ws.rs), [HTTPS](crates/facile/src/server/tls.rs), [HTTP/2](crates/facile/src/server/h2.rs) and [HTTP/3](crates/facile/src/server/h3.rs)), the runtime that runs Rythme applications, the functions added to Rythme ([`host`](crates/facile/src/host)), the native middlewares, the ORM ([`orm`](crates/facile/src/orm)) |
| [`crates/facile-client`](crates/facile-client) | the browser side: the Rythme interpreter and the components' runtime, compiled to WebAssembly ([`facile.js`](crates/facile/assets/facile.js) applies the views to the DOM) |
| [`crates/facile-core`](crates/facile-core) | what both share: views, JSON, Markdown, components, effects, the description of a 3D scene |
| [`crates/facile-scene`](crates/facile-scene) | the 3D of the islands: a scene and its physics (those of [Active](https://github.com/maxlestage/Active)) kept in step with a description, compiled to a WebAssembly module of its own, loaded only by the pages that have a `scene3d`. A workspace apart: building or installing `facile` does not need it |
| [`site`](site) | the site of Facile, written in Rythme: 3D animations in hand-written WebGL, a `scene3d` with physics, documentation in Markdown |
| [`examples/taches`](examples/taches) | a task list: ORM, REST API, two islands |
| [`bench`](bench) | the benchmark, the routes of Vitesse's written in Rythme |

Each worker loads its own copy of the application (Rythme values belong to the thread that made
them): no request waits for another thread. The WebAssembly is built by
[`scripts/build-wasm.sh`](scripts/build-wasm.sh) and embedded in the binary (the 3D module
needs `wasm-bindgen-cli` at the version of `Cargo.lock`: `cargo install wasm-bindgen-cli --version 0.2.130 --locked`).

## Working on Facile

```sh
cargo test                                   # engine, ORM (memory, SQLite, Nuage DB in a folder), test applications
FACILE_TEST_POSTGRES=postgres://... cargo test --test orm    # on PostgreSQL too
FACILE_TEST_MYSQL=mysql://... FACILE_TEST_REDIS=redis://localhost/5 cargo test --test orm   # MySQL or MariaDB, Redis
FACILE_TEST_MONGODB=mongodb://localhost/facile_test cargo test --features mongodb --test orm --test store --test accounts --test admin
FACILE_TEST_NUAGE=http://localhost:8080 NUAGE_TOKEN=dev-token cargo test --test orm --test store   # a Nuage DB server
cargo test --manifest-path crates/facile-scene/Cargo.toml    # the 3D of the islands: its scene and its physics, without a browser
cargo test --features http3 --test http3 --test http3_stop   # HTTP/3, only compiled when asked
scripts/build-wasm.sh                        # after a change on the browser side
node tests/browser/islands.cjs http://localhost:3300         # the islands in Chromium (Playwright)
node tests/browser/chat.cjs http://localhost:3302            # two pages chatting over a WebSocket (crates/facile/tests/apps/chat)
node tests/browser/shared.cjs http://localhost:3303          # islands sharing their data (crates/facile/tests/apps/islands, just started)
node tests/browser/scene.cjs http://localhost:3303           # 3D scenes: the pixels of the canvas, a body that falls (same application)
node tests/browser/https.cjs https://localhost:3443          # HTTP/2 and wss:// in Chromium, over the server's own HTTPS (crates/facile/tests/apps/https)
facile dev site                              # the site, http://localhost:3000
```

## License

MIT.
