# Coming from Paquets

Facile does what [Paquets](https://github.com/maxlestage/Paquets) does, with the application written in Rythme instead of Rust: a value built by functions (`app("Shop") |> on_get("/" home)`), where Paquets has methods on `App`. This page gives the names of one in the other, then the differences that remain, one line each.

## The names

| Paquets | Facile |
|---|---|
| `App::new()`, `app.run().await` | `app("Shop")`, the last line of `app.ry`; `facile serve` runs it |
| `app.get(path, handler)`, `.post`, `.put`, `.patch`, `.delete`, `.head`, `.options`, `.all`, `.route(method, ...)` | `on_get(app path handler)`, `on_post`, `on_put`, `on_patch`, `on_delete`, `on_head`, `on_options`, `on_any`, `route(app :get path handler)` |
| `Router::new()`, `app.mount(prefix, router)` | an application under a prefix: `mount(app "/admin" admin)` |
| `app.middleware(m)`; `handler.with(m)` for one route | `middleware(app m)`; `on_get(app path handler [m])` |
| `req.param("id")`, `req.param_as::<i64>("id")` | `req.params.id`, `parse_int(req.params.id)?` (`400` when it is not a number) |
| `req.query("q")`, `req.query_as::<T>()` | `get(req.query "q")`: a record of texts |
| `req.header(name)`, `req.cookie(name)` | `req.header(name)`, `req.cookie(name)`: `Some(text)` or `None` |
| `req.json::<T>()`, `req.form::<T>()`, `req.text()`, `req.bytes()` | `req.json()` (`Ok(value)` or `Err(message)`), `req.form()` (a record of texts), `req.body()`, `req.bytes()` (a list of bytes) |
| `req.multipart()` | `req.multipart()`: `Ok({fields files})`, each file with `save(path)`, `bytes()` and `body()` |
| `ClientIp`, `ClientIpSource::heroku()` | `req.ip()`, `settings(app {client_ip: :heroku})` |
| `req.state::<T>()`, `app.state(value)` | a value at the top of `app.ry` (it never changes), or the key-value store `kv` (shared by the workers) |
| `req.db()` | `db.all(query)`, `db.insert(model record)`... wherever the code runs |
| `res::status(s).json(v)`, `(StatusCode, body)` | `json(v s)`, `"text" \|> status(s)` |
| `Redirect::to(url)`, `see_other`, `temporary`, `permanent` | `redirect(url 302)`, `redirect(url)` (303), `redirect(url 307)`, `redirect(url 301)` |
| `res::file(path)`, `res::download(path, name)` | `send_file(path)`, `send_file(path {download: name})` |
| `.header(name, value)`, `.cookie(...)`, `.clear_cookie(name)` | `with_header(res name value)`, `with_cookie(res name value options)`, `with_cookie(res name "" {max_age: 0})` |
| `Error::not_found(msg)`, `Error::forbidden(msg)`, `Error::new(status, msg)` | `Err(:not_found)`, `Err(:forbidden)`, `problem(status msg)` |
| `app.on_error(\|err\| ...)` | `on_error(app fn(req status message))`: it also gets the request |
| `app.fallback(handler)` | `not_found(app handler)` |
| `app.static_dir(prefix, dir)` | `assets(app prefix folder)` |
| `Page::new(title).description(...).body(...)` | `page({title description} content)`: one record of settings |
| `.stylesheet(href)`, `.style(css)`, `.plain()` | `css: [href]`, `style: css`, `theme: false` (the default) and `base_css: false` |
| `Seo::new().canonical().image().og_type().site_name().title_template().base_url().locale().twitter()` | the settings of `page`: `url`, `image`, `type`, `site_name`, `title_template`, `base_url`, `locale`, `twitter`; for every page, `settings(app {...})` |
| `paquets::THEME` | `/_facile/theme.css`, or `theme: true` |
| `req.render(name, context)` | `template(name values)` |
| `island("counter", props, counter)` | `island(counter.component props)`, the component written in Rythme in `client/counter.ry` |
| `#[derive(Model)]`, `app.model::<T>()` | `tasks = model("tasks" {...})`, `app |> models([tasks])` |
| `app.api::<T>(path)` | `resource(app path model)` |
| `app.database(url)`, `app.nuage(...)` | `database(app url)`, `nuage(app "data")` |
| `app.migrate(...)`, `app.seed(...)`, `app.on_start(hook)` | `migrations(app [...])`, `seed(app function)`, `on_start(app function)` |
| `app.security(paquets::shield(...))` | `middleware(app mw.shield({...}))` |
| `middleware::timeout(d)`, `concurrency_limit(n)`, `compress()`, `decompress()` | `mw.timeout(seconds)`, `mw.concurrency(n)`, `mw.compress()` (Brotli or gzip), `mw.decompress()` |
| Vitesse's streaming bodies and Server-Sent Events | `stream(state step)`, `on_sse(app path handler)`, `sse.publish(room event)`, `sse.stream(state step)` |
| `app.port(n)`, `app.workers(n)`, `app.quiet()`, `app.body_limit(n)` | `settings(app {port: n workers: n quiet: true body_limit: n})` |
| `app.pwa(...)`, `app.health()`, `app.metrics()`, `app.api_docs(...)`, `.doc(Operation::new(...))` | `pwa(app {...})`, `health(app)`, `metrics(app)`, `api_docs(app title)`, `describe(app method path {...})` |
| `app.auth(Auth::new())`, `login_required`, `req.user()` | `auth.accounts(app {...})`, `auth.login_required`, `req.user()` |
| `app.admin(Admin::new())` | `admin_panel(app {...})` |
| `req.session()`, sessions in a store | `req.session()`, `with_session(res record)`; on the server with `settings(app {session: {store: :kv}})` |
| `app.ws(path, handler)` | `on_ws(app path handler)` |
| `app.test().await`, `client.get(uri).await` | `facile test`, and in `tests/*_test.ry`: `client.get(path)` |
| `paquets new`, `dev`, `routes`, `make:*`, `db:migrate`, `db:seed`, `nuage create` | `facile new` (one page; `--full` for more), `dev`, `routes`, `make:*` (or `add`), `db:migrate`, `db:seed`, `nuage create` (and `check`, `test`, `db:status`, `deploy`, `reference`) |

## What is not the same by default

- **The shield is not on by itself**: `middleware(app mw.shield())` turns it on (`facile new` writes it, in each application); without it, no security header is sent.
- **No request log** without `middleware(app mw.logger())`; `settings(app {quiet: true})` silences the startup line too.
- **No theme** without `theme: true` (or `settings(app {theme: true})`): a page gets Facile's base stylesheet.
- **`public/` is not served by itself**: `assets(app "/static" "public")` serves it (`facile new --full` writes it, at `/static`).
- **The largest body is 8 MiB** (Paquets: 2 MiB): `settings(app {body_limit: 2097152})`.
- **The shield's rate limit is 300 requests a minute per address** (Paquets: 20 a second, bursts of 100): `mw.shield({rate_limit: {per_second: 20 burst: 100}})` gives Paquets'.
- **`redirect(url)` is a `303`** (Paquets' `Redirect::to` is a `302`).
- **Cookies are `Secure` in production** (`facile serve`) and over the server's own HTTPS, not under `facile dev` in plain HTTP.
- **`DATABASE_URL` wins over `database(app ...)`** (in Paquets, the code wins); `NUAGE_URL` wins over both.
- **A new repository is on the branch `main`** (Paquets: `master`); its CI merges the green branches into the default branch.
- **The metrics are named `facile_...`** (`facile_requests_total`), not `paquets_...`.
- **Sessions are a signed cookie by default**, 3.8 kB at most, readable by the visitor; `settings(app {session: {store: :kv}})` keeps them on the server.
- **Language**: Facile's own texts are in English unless `settings(app {lang})`, `--lang` or the locale of the environment says otherwise (see [Routes](/en/docs/routes#the-language)).

## Status codes and formats

- **A field that breaks a rule is a `422`** with `fields` (Paquets: `400`).
- **A field the model does not have is refused with `422`** (Paquets ignores it).
- **An id that is not one, in a `resource`, is a `404`** (`GET /api/tasks/abc`; Paquets: `400`).
- **Attack robots and the paths they probe get `404`** (Paquets: `403`).
- **Refusals are `{"error": "..."}`** without `code` nor `request_id`; `mw.shield({error_format: :problem})` writes Paquets' problem+json.
- **A request head larger than 16 kB is a `431`** (Paquets: `400`).
- **A handler that fails answers `{"error":"internal error"}`** in production.

## What works otherwise

- **The policy of the shield allows inline styles** (`'unsafe-inline'`), sends `X-Frame-Options: SAMEORIGIN`, and HSTS in production only.
- **A view is not merged into the SEO of its page**: build the settings record in a layout function.
- **Forms and queries are records of texts**: no typed `400`, convert with `parse_int(...)?` or check with `db.validate`.
- **`with_header` replaces a header of the same name** (but `set-cookie`); Paquets also has `append_header`.
- **Files written in the application are read from its folder**, wherever `facile` was started (Paquets: the working directory).
- **The answers of `mw.idempotency` are kept in the memory of one server**; `{store: :kv}` shares them through the database.
- **WebSocket messages are 1 MiB at most by default** (Paquets: 16 MiB): `on_ws(app path handler {max_message: ...})`.
- **The islands share one WebAssembly runtime**, the Rythme interpreter, about 1.5 MB compressed with Brotli, loaded once (a counter of Paquets is about 37 kB: its islands are compiled from Rust).
- **Migrations are numbered** (`migrations/0001_add_slug.ry`; Paquets: the UTC time).
- **`facile doctor` checks the project** (the application, the database, `APP_KEY`, the certificate, the port), not the tools installed.
- **`facile dev` reloads the pages** by asking the server about every 0.7 s, not through Server-Sent Events.

## Bodies, files and limits

- **A form with files is read whole**, under the body limit (8 MiB), then `req.multipart()` gives its fields and files (Paquets reads one field at a time): raise `body_limit` for larger files; `req.multipart({max_file max_files max_parts max_field})` sets lower limits for one form.
- **One range per request**: `Range: bytes=0-9` gets a `206`, a request for several ranges gets the whole file (`200`).
- **`mw.timeout` stops a handler at its next call** to the database, the key-value store or the request (a computation without such calls, by a budget of calls), then answers `503`; a function of Rythme that waits (`sleep`, `http_get`) and the tasks of other cores are not interrupted.
- **`mw.concurrency` counts the requests that reach a handler**: static files, sockets, streams of events and what the shield refuses are not counted.

## What is a matter of build

- **There is no `facile build`**: an application is not compiled, `facile serve` runs its source files.
- **HTTP/3** needs a `facile` built with `--features http3`, **MongoDB** one built with `--features mongodb`; SQLite, PostgreSQL, MySQL, Nuage DB in a folder and templates are features of the default build, HTTPS and HTTP/2 come with them.
