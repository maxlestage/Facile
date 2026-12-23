<div align="center">

# Facile

**The full-stack web framework of the [Rythme](https://github.com/maxlestage/Rythme) language.**

A server as fast as Vitesse that speaks HTTPS, HTTP/2 and HTTP/3 itself, middlewares, an ORM that talks to all your databases, accounts, an admin panel, WebSockets, and a WebAssembly front end: all written in Rythme, from the server to the browser.

**English** · [Français](README.fr.md)

</div>

---

## Start

```sh
curl -fsSL https://pub-557c67d3ac8344c8a14acaf22f106562.r2.dev/install.sh | sh   # 1. Rythme
rythme install facile          # 2. Facile (Linux, macOS; on Windows, in WSL)
facile new my-app              # 3. an application: app.ry, its tests, a README
cd my-app
facile dev                     # 4. http://localhost:3000, reloaded at each change
```

Then edit `app.ry`, the whole application; the page reloads by itself:

```rythme
fn home(req) = page({title: "my-app" theme: true} main([
  h1("my-app")
  p("Edit app.ry: this page reloads by itself.")
  p(a({href: "/hello/Ada"} "Say hello to Ada"))
]))

fn hello(req) = page({title: "Hello" theme: true} main([
  h1("Hello, {req.params.name}!")
  p(a({href: "/"} "Back home"))
]))

app("my-app")
  |> on_get("/" home)
  |> on_get("/hello/:name" hello)
  |> middleware(mw.shield())  # security headers, CSRF checks, a rate limit
```

Add what you need, one command each, and deploy:

```sh
facile add page about               # a page at /about, with its test
facile add api Post title:string    # a table of the database and its REST API
facile add island counter           # a component that lives in the browser
facile test                         # the tests, in memory
facile deploy docker                # Dockerfile, .dockerignore, .env.example; then `docker build`
```

`facile help` lists these commands, `facile help all` every one. The [guide](site/docs/en/start.md)
goes step by step; the rest of this page is the tour of everything Facile does.

## A whole application

`facile new my-app --full` starts with more: a page, a model with its REST API, an island, and
the files of a deployment. Its heart looks like this:

```rythme
# app.ry
use client/counter

tasks = model("tasks" {
  title: field(:text {required: true max: 120})
  done: field(:bool {default: false})
})

fn home(req) = page({title: "My tasks" lang: "en" theme: true} [
  h1("Hello 👋")
  ul(db.all(tasks).map(fn(t) = li(t.title)))
  island(counter.component {start: 0})
])

app("Tasks")
  |> models([tasks])
  |> resource("/api/tasks" tasks)  # GET, POST, PUT, PATCH, DELETE, validated
  |> on_get("/" home)
  |> middleware(mw.shield())  # WAF, CSP, CSRF, rate limit...
```

```rythme
# client/counter.ry
fn init(props) = {n: props.start}

fn update(state message) = match message
  :plus -> {..state n: state.n + 1}
  :minus -> {..state n: state.n - 1}
end

fn view(state) = div([
  button({on_click: :minus} "−")
  strong([state.n])
  button({on_click: :plus} "+")
])

component = {name: "counter" init update view}
```

```sh
facile dev     # http://localhost:3000
```

That is a whole application: a page rendered by the server with its SEO, a REST API stored in a
database and checked by the rules of the fields, a component that lives in the browser thanks to
Rythme compiled to WebAssembly, and a security shield in front of every request.

## The commands

| Command | Effect |
|---|---|
| `facile new NAME` | an application: one page, its tests, a README (`--full`: a page, a model and its REST API, an island, the files of a deployment) |
| `facile dev` | serves with live reload and detailed errors |
| `facile serve` | serves for production (`PORT`, `WEB_CONCURRENCY`, `DATABASE_URL` or `NUAGE_URL`, `TLS_CERT` and `TLS_KEY`) |
| `facile check` | checks the whole application, without running it |
| `facile fix` | applies the safe fixes `facile check` finds (rewrites code written before Rythme 3.0) |
| `facile test` | runs the tests written in Rythme against the application, in memory (`--filter NAME`, `--sqlite`) |
| `facile add page about`, `add model`, `add api`, `add island`, `add auth`, `add admin`, `add migration`, `add test` | generators: they write the code and add it to `app.ry` (`facile make:page about` says the same) |
| `facile deploy docker`, `deploy github` | writes the files of a deployment: a `Dockerfile` for any Docker host, a GitHub Actions workflow that tests each push and merges the green branches |
| `facile routes` | lists the routes, with what each one does |
| `facile doctor` | checks what the project needs: the application, the database, `APP_KEY`, the certificate of HTTPS, the port |
| `facile db:migrate`, `db:status`, `db:seed` | runs the migrations that have not run yet, lists them, runs the seeds |
| `facile nuage create`, `nuage list` | makes the application's database on a Nuage DB server, lists the applications of the server |
| `facile reference` | every function of Facile, as Markdown |
| `facile version` | the versions of Facile and Rythme |

There is no `facile build`: an application is not compiled, `facile serve` runs it from its source
files. A `.env` file next to `app.ry` gives the settings while you develop; the environment wins
over it.

## What Facile does

An application is a value: `app("name")` makes an empty one, and every function below takes an
application and returns a new one. Each part has its page in the [documentation](#documentation).

### Routes, requests and responses

```rythme
fn show(req) = match parse_int(req.params.id)
  Ok(id) -> {id: id name: "Lamp" tab: unwrap_or(get(req.query "tab") "details")}
  Err(_) -> problem(404 "no such product")
end

fn add(req) = match req.json()
  Ok(item) -> json(item 201) |> with_cookie("seen" "yes" {max_age: 86400})
  Err(e) -> problem(400 e)
end

fn upload(req)
  photo = req.multipart()?.files[0]
  {name: photo.filename size: photo.size saved: photo.save("uploads/{uuid()}.png")}
end

fn only_admins(req next) = match req.cookie("role")
  Some("admin") -> next(req)
  _ -> problem(403 "admins only")
end

back_office = app("Back office")
  |> on_get("/" fn(req) = "orders, stock, invoices")
  |> middleware(mw.basic_auth("admin" unwrap_or(env("ADMIN_PASSWORD") "secret")))

app("Shop")
  |> on_get("/" fn(req) = "Hello, web!")
  |> on_get("/products/:id" show)
  |> on_post("/cart" add [mw.rate_limit(30)])  # middlewares for one route
  |> on_post("/photos" upload)
  |> on_get("/stats" fn(req) = {visits: 3} [only_admins])
  |> mount("/office" back_office)  # a group, with its own middlewares
  |> assets("/static" "public")    # files: Brotli, ETag, Range, cache headers
  |> not_found(fn(req) = page({title: "Not found" status: 404} h1("Nothing here")))
  |> settings({port: 8080 client_ip: :cloudflare})
```

- **Routes**: `on_get`, `on_post`, `on_put`, `on_patch`, `on_delete`, `on_head`, `on_options`, `on_any`, or `route(app :get path handler)`; parameters (`:id`) and wildcards (`*path`); `mount` for a group under a prefix; `assets` for static files (large ones read from the disk as they are sent, `Range`, `Last-Modified`); `not_found`, `on_error` (one format for every error response) and `on_start`; `settings` for the port, the workers, the limits, the language, the client's address behind a proxy.
- **The request** is a record (`req.method`, `req.path`, `req.params`, `req.query`), with `req.header(name)`, `req.cookie(name)`, `req.body()`, `req.bytes()` (the body as it came), `req.json()`, `req.form()`, `req.multipart()` (a form with files, each with `save`) and `req.ip()`.
- **A handler returns** a text, a view, a `page(...)`, a record or a list (sent as JSON), `None` (404), `Err(:not_found)` or `Err({status: 422 ...})`; or builds a response: `html`, `json`, `binary` (bytes), `status`, `redirect` (303, 301, 302, 307, 308), `send_file` (a download too), `stream` (a body made over time), `no_content`, `problem`, `with_header`, `with_cookie`.
- **At the same time**: an `async fn` runs on another core, and `await_all` waits for several of them.

**The cache of purity.** A Rythme function changes nothing outside of it: a response to a `GET` that read nothing but
its path and its query is kept and given again for ~70 ns of CPU, with nothing to configure. Facile
watches what the handler reads (headers, cookies, the session, the database, the key-value store,
the clock, files) and only keeps what is safe.

### Middlewares and the shield

```rythme
fn signature(req next) = next(req) |> with_header("x-served-by" "Facile")

app("API")
  |> middleware(mw.shield({preset: :api rate_limit: 600}))
  |> middleware(mw.cors(["https://my-front.com"]))
  |> middleware(mw.logger())
  |> middleware(signature)
  |> on_post("/payments" fn(req) = {paid: true} [mw.idempotency()])
  |> on_get("/report" fn(req) = {rows: 0} [mw.timeout(10) mw.concurrency(2)])
```

A middleware is a function `fn(req next)` written in Rythme, or one of `mw`, written in Rust and
run in the engine before the cache. Both go around the whole application (its routes, its static
files, its `404`), a group (`mount`) or one route.

- **`mw.shield()`** is all the protections at once: a web application firewall (`mw.waf`), attack robots refused (`mw.block_bots`), security headers and a Content-Security-Policy (`mw.security_headers`), CSRF checks (`mw.csrf`), 300 requests a minute per address (`mw.rate_limit`), Brotli or gzip (`mw.compress`) and request ids (`mw.request_id`). `{preset: :strict}` adds HTTPS, automatic bans and tighter limits, `{preset: :api}` is for JSON APIs; `without`, `rate_limit`, `body_limit`, `csp`, `csrf` (trusted origins, exempt paths), `error_format` (problem+json), `log`, `on_event` and `monitor` (watch without refusing) change it.
- **The others**: `mw.cors`, `mw.basic_auth`, `mw.bearer` and `mw.api_key` (compared in constant time), `mw.ip_filter` and `mw.host_filter` (who gets in), `mw.signature` (signed webhooks), `mw.maintenance`, `mw.body_limit`, `mw.decompress` (bodies sent compressed), `mw.timeout` and `mw.concurrency` (time and concurrency limits, `503`), `mw.idempotency` (a `POST` sent twice with the same `Idempotency-Key` runs once), `mw.etag`, `mw.timing`, `mw.logger`, `mw.https`, `mw.headers`, `mw.cache_control`.
- **Safe by default**, with or without the shield: parameterized SQL, escaped texts, checked headers, request smuggling refused, size and time limits, `HttpOnly`/`SameSite` cookies, a client address taken from the connection unless you name your proxy. Rate limits are counted by all the workers together.

### Models, queries and databases

```rythme
projects = model("projects" {
  name: field(:text {required: true unique: true max: 80})
  tasks: has_many("tasks" :project)
})

tasks = model("tasks" {
  title: field(:text {required: true min: 2 max: 120})
  done: field(:bool {default: false})
  priority: field(:int {default: 1 min: 1 max: 5})
  due: :date
  views: field(:int {default: 0})
  project: belongs_to("projects" {on_delete: :cascade})  # a foreign key, kept true
})

fn urgent(req) = tasks
  |> where(:done false)
  |> where(:priority ">=" 4)
  |> order_by(:due)
  |> include(:project)
  |> limit(20)
  |> db.all

fn close(req) = db.transaction(fn()
  task = db.update(tasks req.params.id {done: true})?
  kv.incr("closed:today" 1 {ttl: 86400})
  Ok(task)
end)

fn seen(req) = db.update(tasks req.params.id {views: db.increment()})

fn figures(req) = {
  open: db.count(tasks |> where(:done false))
  by_priority: db.count_by(tasks :priority)
  projects: kv.remember("stats:projects" 60 fn() = db.count(projects))
}

app("Projects")
  |> database("sqlite://app.db")  # or DATABASE_URL: the database is a URL
  |> models([projects tasks])
  |> resource("/api/tasks" tasks)  # a REST API in one line
  |> on_get("/urgent" urgent)
  |> on_post("/tasks/:id/close" close)
  |> on_post("/tasks/:id/seen" seen)
  |> on_get("/stats" figures)
  |> migrations([migration(1 "index_due" [tasks {sqlite: "CREATE INDEX tasks_due ON tasks (due)"}])])
  |> seed(fn() = db.insert(projects {name: "Home"}))
```

- **Models** with rules (`required`, `unique`, `min`, `max`, `email`, `one_of`, `default`, `index`, and `unique` or `index` over several fields), ids that are numbers, texts or uuids, the kinds `:uuid`, `:binary` and `:time` beside the others, and relations (`belongs_to`, a foreign key kept true on every database, with `on_delete`; `has_many`, also across a model that links them: many to many); their tables are made, and completed, when the server starts, which a new field the rows cannot fill stops.
- **Queries are values**: `where` (comparisons, `:contains`, `:like`, `:in`, `:between`, `:is_null`, `:matches` for whole words...), `where_not`, `where_any`, `search`, `order_by`, `limit`, `offset`, `include`, `pick`; `db.to_sql` shows their SQL.
- **`db`** reads (`all`, `first`, `find`, `count`, `exists`, `sum`, `avg`, `min`, `max`, `count_by`, `paginate`) and writes (`insert`, `insert_all`, `update`, `save`, `upsert`, `update_where`, `delete`, `delete_where`, with `db.increment` and `db.decrement` counted by the database), each write checked by the rules of the fields (`validate` checks without writing); `db.transaction` (savepoints, run again on a conflict), `db.sql` for SQL written by hand, and `db.open` and `db.on` for a second database.
- **`resource`** gives a model its REST API: lists that filter, search, sort and page, `201`, `404`, `409` for a `unique` value already taken, `422` with a message per field.
- **Versioned migrations** (`migrations`, `migration`: SQL, a model, a function, a step per database; a list or one file each) next to the automatic ones, and **seeds** (`seed`, run by `facile db:seed`).
- **A key-value store**, `kv`: `get`, `set` (with a `ttl`, or `if_absent` for a lock), `delete`, `exists`, `incr`, `expire`, `persist`, `ttl`, `keys`, `clear`, `remember` (a cache in one call).

| URL | Database |
|---|---|
| `memory://` (the default) | in memory, shared by the workers |
| `memory://data/app.facile` | in memory, kept in a file (encrypted with `MEMORY_ENCRYPTION_KEY`) |
| `sqlite://app.db` | SQLite, compiled in |
| `postgres://...` | PostgreSQL, over TLS |
| `mysql://...`, `mariadb://...` | MySQL and MariaDB |
| `redis://...`, `rediss://...` | Redis |
| `mongodb://...` | MongoDB, in a `facile` built with `--features mongodb` |
| `nuage(app "data")`, `NUAGE_URL` | [Nuage DB](https://github.com/maxlestage/Nuage): a folder of the project while you develop, a server in production, with the same code |

### Pages, SEO and the built-in theme

```rythme
guide = unwrap_or(read("docs/guide.md") "# Guide")

fn home(req) = page({
  title: "Shop — home"
  description: "Handmade products."
  lang: "en"
  url: "https://shop.example.com/"
  json_ld: {"@context": "https://schema.org" "@type": "Store" name: "Shop"}
  theme: true        # a light and dark theme, with nothing to write
  transitions: true  # the next page fades in
  prefetch: :hover   # and is loaded before the click
} [
  section({class: "hero"} [h1("Furniture, made simple") a({class: "button" href: "/guide"} "Read the guide")])
  div({class: "grid"} ["Chairs" "Tables" "Lamps"].map(fn(name) = div({class: "card"} h3(name))))
])

app("Shop")
  |> on_get("/" home)
  |> on_get("/guide" fn(req) = page({title: "Guide" theme: true} markdown(guide)))
  |> pwa({name: "Shop" theme_color: "#6d4aff"})  # installable, usable offline
  |> middleware(mw.shield())
```

- **Views** are functions named after the HTML elements (`div`, `h1`, `a`, `form`, `table`..., `h("any-tag")`), with `fragment`, `raw`, `render`, `stylesheet`, `script` and `meta`; texts are always escaped.
- **`page`** writes the whole `<head>`: title, description, canonical URL, Open Graph, Twitter, JSON-LD, hreflang, icon; `title_template`, `base_url`, `locale`, `twitter` and `site_name` are given once for every page by `settings`, `style` is CSS written in the page. A setting `page` does not know is said by `facile check`. `theme: true` gives a built-in theme, `transitions`, `prefetch` and `prerender` make page changes feel like an application.
- **`markdown`** renders documentation, with Rythme code colored (`highlight`) and a table of contents (`toc`).
- **`template(name values)`** renders a file of `templates/` in Jinja's language (minijinja: inheritance, includes, macros, loops, filters, values escaped).
- **`pwa`** serves a web app manifest and a service worker: the application installs, and works offline.
- **The Content-Security-Policy** of the shield allows exactly what a page writes, by its hash; `with_csp` adds a source for one response.

### Islands: Rythme in the browser

A component is a file of `client/` with `init`, `update` and `view`, like `client/counter.ry`
above. `island(component props)` computes its first view on the server; the Rythme interpreter,
compiled to WebAssembly, then brings it to life in the browser, and only what changes is written
again. The rest of the page sends no code.

```rythme
# client/tasks.ry
type Message = Loaded(result) | Typed(text) | Add | Added(result)

fn init(props) = with_effects({tasks: [] draft: ""} [query("tasks" "/api/tasks" Loaded)])

fn update(state message) = match message
  Loaded(Ok(tasks)) -> {..state tasks: tasks}
  Loaded(Err(_)) -> state
  Typed(text) -> {..state draft: text}
  Add -> with_effects({..state draft: ""} [mutate(:post "/api/tasks" {title: state.draft} Added {invalidates: ["tasks"]})])
  Added(_) -> state
end

fn view(state) = section([
  form({on_submit: Add} [h("input" {name: "title" value: state.draft on_input: Typed}) button("Add")])
  ul(state.tasks.map(fn(task) = li(task.title)))
])

component = {name: "tasks" init update view}
```

- **Effects**: `with_effects(state [...])` asks the browser for `fetch_json`, `send_json`, `after`, `save` and `load` (`localStorage`, or the tab's `sessionStorage` with `{storage: :session}`), `navigate`, `focus`; their results come back to `update` as messages. `evaluate` runs a Rythme program apart.
- **Records kept in the browser**: `browser.save`, `browser.find`, `browser.all` (`where`, `order_by`, `limit`), `browser.watch`, `browser.delete`, `browser.clear`, in IndexedDB, there offline too.
- **Screens without loading a page**: `location(Moved)` gives the address now and at each change, `navigate(url {reload: false})` changes it, and so do the links of the island and the back button.
- **Shared data**: every island that asks `query` for the same key shows the same data, fetched once; `mutate` sends a change and fetches again the queries it names, `invalidate`, `set_query` (an optimistic update) and `drop_query` do the rest. `watch` follows a value kept by `save`, in every island and every tab: a cart and its badge.
- **A socket and a feed**: `ws_open`, `ws_send`, `ws_close`, and `sse_open` for Server-Sent Events; a connection that drops is opened again.
- **3D, with physics**: `scene3d({camera lights meshes})` in a view is a scene described as data, drawn with WebGL 2 (lights, shadows, textures) and moved by rigid-body physics (masses, gravity, forces, collisions; `push3d` gives a push), with the engines of [Active](https://github.com/maxlestage/Active). Its module is loaded only by the pages that have a scene.

### WebSocket and Server-Sent Events

```rythme
fn chat(event)
  name = event.req.params.name
  match event.type
    :open -> [ws.join("chat") ws.broadcast("chat" "* {name} joined")]
    :message -> [ws.broadcast("chat" "{name}: {event.text}")]
    :close -> [ws.broadcast("chat" "* {name} left")]
  end
end

fn announce(req) = {sent_to: ws.publish("chat" "the shop closes in ten minutes")}

app("Chat")
  |> on_ws("/chat/:name" chat)
  |> on_post("/announce" announce)
```

The handler of a socket gets each event (`:open`, `:message`, `:close`; `event.json()` reads a
message) and returns the list of what to do: `ws.send`, `ws.send_json`, `ws.send_binary`,
`ws.join`, `ws.leave`, `ws.broadcast`, `ws.close`. Rooms are shared by the workers; an ordinary
route talks to them with `ws.publish` and counts them with `ws.count`. The handshake goes through
the shield and the middlewares, only your own pages may connect (`origins`), messages have a
largest size and silent sockets are pinged, then closed.

```rythme
fn orders(req) = [sse.join("orders") sse.send("connected")]

fn paid(req) = {reached: sse.publish("orders" {event: "paid" data: req.json()?})}

fn upto(n) = if n < 3 then Some(["line {n}\n" n + 1]) else None

app("Shop")
  |> on_sse("/orders/events" orders)  # EventSource in the browser
  |> on_post("/orders/paid" paid)
  |> on_get("/export" fn(req) = stream(0 upto))
```

`on_sse` keeps a connection open for Server-Sent Events: its handler joins rooms and sends the
first events, `sse.publish` reaches every client of a room from any handler of any worker, and
keep-alive comments are sent for it. `stream(state step)` and `sse.stream` make a body step by
step, as the client takes it: chunked over HTTP/1.1, frames over HTTP/2 and HTTP/3.

### Sessions, accounts and the admin panel

```rythme
tasks = model("tasks" {title: field(:text {required: true}) done: field(:bool {default: false})})

fn dashboard(req)
  user = unwrap(req.user())
  visits = unwrap_or(get(req.session() "visits") 0) + 1
  page({title: "Dashboard" theme: true} h1("Hello {user.name}, visit number {visits}"))
    |> with_session({..req.session() visits: visits})
end

app("Tasks")
  |> settings({lang: "en"})
  |> auth.accounts({name: "My tasks" admins: ["me@example.com"]})
  |> on_get("/dashboard" dashboard [auth.login_required])
  |> admin_panel({models: [tasks auth.users]})
```

- **Sessions**: `req.session()` is a record kept in a signed cookie, `with_session` writes it, `clear_session` ends it. The key is `APP_KEY`. `settings(app {session: {store: :kv}})` keeps it on the server instead, in the key-value store: the cookie holds a signed id, the logins are kept there too, and `auth.logout_everywhere(user)` ends them all.
- **Accounts**: `auth.accounts` adds the pages to sign up, log in, log out, reset a password and turn on two-factor codes, `req.user()`, the middlewares `auth.login_required` and `auth.admin_required`, the model `auth.users`, `auth.create_user` and `auth.set_password`. Passwords are hashed with Argon2id, failures are counted (by every instance together), reset links are signed and work once, two-factor secrets are encrypted in the database.
- **The admin panel**: `admin_panel` gives the models a dashboard, lists with search, sorting, filters and pages, and forms checked by the rules of their fields. Administrators get in; fields named `password`, `secret` or `token` are never shown.

### Operations

```rythme
tasks = model("tasks" {title: field(:text {required: true max: 120})})

app("Tasks")
  |> resource("/api/tasks" tasks)
  |> on_get("/stats" fn(req) = {tasks: db.count(tasks)})
  |> describe(:get "/stats" {summary: "Statistics" tags: ["stats"]})
  |> health()               # GET /health: 200, or 503 when the database does not answer
  |> metrics()              # GET /metrics, for Prometheus
  |> api_docs("Tasks API")  # GET /openapi.json (OpenAPI 3.1) and GET /docs (Swagger UI)
```

`health`, `metrics` and `api_docs` are one line each; the API documentation is built from the
routes and the models, and `describe` documents a hand-written route. `facile routes` shows the
same descriptions.

### HTTPS, HTTP/2, HTTP/3 and deploying

```rythme
app("Shop")
  |> on_get("/" fn(req) = "Hello, over HTTPS")
  |> settings({port: 443 tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" redirect: 80}})
```

Given a certificate (the setting above, or `TLS_CERT` and `TLS_KEY`), the server speaks HTTPS
itself (TLS 1.2 and 1.3), HTTP/2 with the clients that ask for it and `wss://`, on one port, with
the limits a server needs; `http3: true` adds HTTP/3 over QUIC on the UDP port of the same number,
in a `facile` built with `--features http3`. Routes, middlewares and the cache stay the same; a
renewed certificate is read again on `SIGHUP`, and `facile doctor` reads the files as the server
would. Behind a proxy or a CDN, leave `tls` out and say where the visitor's
address is: `settings(app {client_ip: :forwarded})`.

`facile serve` is the production server: one worker per core, a clean stop on `SIGTERM` (what is
being answered gets 10 seconds), a refusal to start on a port already taken, on two routes for one
path, or on an `on_start` that returns `Err`. The `Dockerfile` (a user that is not root) written by
`facile deploy docker` (or `facile new --full`) runs the application as it is on any Docker host,
and the workflow of `facile deploy github` merges the branches whose tests pass.

### Tests

```rythme
# tests/app_test.ry
test "a task is created, then listed"
  created = client.post("/api/tasks" {json: {title: "Milk"}})
  assert_eq(created.status 201)
  assert_eq(created.json.title "Milk")
  assert_eq(len(client.get("/api/tasks").json) 1)
end

test "a task without a title is refused, and the page lists the others"
  assert_eq(client.post("/api/tasks" {json: {done: true}}).status 422)
  client.post("/api/tasks" {json: {title: "Bread"}})
  assert(client.get("/").body.contains("<li>Bread</li>") "the task is on the page")
end
```

```sh
facile test
```

These are the tests of the application at the top of this page. `facile test` runs the tests
written in Rythme against the application, without a port: each one starts on an empty database
in memory, where the application started. `client.get`, `client.post`, `client.put`,
`client.patch`, `client.delete` and `client.request` send requests (JSON, forms, bytes, forms with
files) and keep the cookies;
`client.login` logs a user in without the login page (`client.logout`, `client.forget`,
`client.cookies`).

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

Against actix-web and axum the gap is clear: +3% to +26% over actix-web, +71% to +101% over axum, and pipelined twice actix-web and 11 times axum. One thread per core, epoll, pipelining, no lock and no allocation on the way of a request. Every measure, with and without the cache, over HTTPS and HTTP/2, and the method: [`site/docs/en/performance.md`](site/docs/en/performance.md).

## Documentation

The whole documentation is in [`site/docs/en`](site/docs/en) (and on the site, served by Facile itself, also exported to [GitHub Pages](https://maxlestage.github.io/Facile/)):

| | |
|---|---|
| Start | [getting started](site/docs/en/start.md), [coming from Paquets](site/docs/en/paquets.md) |
| The server | [routes](site/docs/en/routes.md), [requests and responses](site/docs/en/requests.md), [middlewares](site/docs/en/middlewares.md), [WebSocket](site/docs/en/websocket.md), [streams and Server-Sent Events](site/docs/en/streaming.md) |
| Data | [ORM and databases](site/docs/en/orm.md), [Nuage DB](site/docs/en/nuage.md) |
| Pages and the browser | [views and SEO](site/docs/en/views.md), [WebAssembly islands](site/docs/en/islands.md), [3D in an island](site/docs/en/3d.md) |
| Users | [authentication](site/docs/en/authentication.md), [admin panel](site/docs/en/admin.md) |
| Production | [security](site/docs/en/security.md), [operations](site/docs/en/operations.md), [deploying](site/docs/en/deploy.md), [performance](site/docs/en/performance.md) |
| Tools | [the command](site/docs/en/cli.md), [generators](site/docs/en/generators.md), [testing](site/docs/en/testing.md) |
| Everything | [reference](site/docs/en/reference.md): every function, written by `facile reference`; [changelog](CHANGELOG.md) |

## How it is made

| Folder | Content |
|---|---|
| [`crates/facile`](crates/facile) | the server and the `facile` command: the engine ([`server`](crates/facile/src/server/mod.rs), with [WebSocket](crates/facile/src/server/ws.rs), [HTTPS](crates/facile/src/server/tls.rs), [HTTP/2](crates/facile/src/server/h2.rs) and [HTTP/3](crates/facile/src/server/h3.rs)), the runtime that runs Rythme applications, the functions added to Rythme ([`host`](crates/facile/src/host)), the native middlewares, the ORM ([`orm`](crates/facile/src/orm)) |
| [`crates/facile-client`](crates/facile-client) | the browser side: the Rythme interpreter and the components' runtime, compiled to WebAssembly ([`facile.js`](crates/facile/assets/facile.js) applies the views to the DOM) |
| [`crates/facile-core`](crates/facile-core) | what both share: views, JSON, Markdown, components, effects, the description of a 3D scene |
| [`crates/facile-scene`](crates/facile-scene) | the 3D of the islands: a scene and its physics (those of [Active](https://github.com/maxlestage/Active)) kept in step with a description, compiled to a WebAssembly module of its own, loaded only by the pages that have a `scene3d`. A workspace apart: building or installing `facile` does not need it |
| [`site`](site) | the site of Facile, written in Rythme: 3D animations in hand-written WebGL, a `scene3d` with physics, documentation in Markdown |
| [`examples/taches`](examples/taches) | a task list: ORM, REST API, two islands, tests |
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
facile dev site                              # the site, http://localhost:3000
```

The browser tests run in Chromium with Playwright, each against the application its first lines name:

```sh
node tests/browser/site.cjs http://localhost:3000            # the site: screenshots at desktop and phone widths, its islands at work
node tests/browser/pages.cjs http://localhost:3301           # the theme, transitions, prefetching, the PWA (crates/facile/tests/apps/operations)
node tests/browser/islands.cjs http://localhost:3300         # the islands (examples/taches)
node tests/browser/chat.cjs http://localhost:3302            # two pages chatting over a WebSocket (crates/facile/tests/apps/chat)
node tests/browser/shared.cjs http://localhost:3303          # islands sharing their data (crates/facile/tests/apps/islands, just started)
node tests/browser/scene.cjs http://localhost:3303           # 3D scenes: the pixels of the canvas, a body that falls (same application)
node tests/browser/https.cjs https://localhost:3443          # HTTP/2 and wss:// over the server's own HTTPS (crates/facile/tests/apps/https)
node tests/browser/cors.cjs http://localhost:3304 http://127.0.0.1:3305   # an API called from another origin: preflights, trusted origins (crates/facile/tests/apps/cors, twice)
node tests/browser/statics.cjs http://localhost:3316         # a static HTML file behind the shield, hidden files (crates/facile/tests/apps/statics)
node tests/browser/bodies.cjs http://localhost:3318          # a file sent from a form, Server-Sent Events in an island (crates/facile/tests/apps/bodies)
node tests/browser/client.cjs http://localhost:3305          # screens without loading a page, IndexedDB, sessionStorage (crates/facile/tests/apps/browser)
node tests/browser/new.cjs http://localhost:3316             # the application of `facile new --full`: nothing in the console
```

## License

Facile is proprietary: © 2026 Maxime Nathan Lestage, all rights reserved. Using
the official versions is free, and the applications you write are yours. Copying,
modifying or redistributing Facile needs a written permission: see the
[license](LICENSE).

Designed and developed by Maxime Nathan Lestage.
