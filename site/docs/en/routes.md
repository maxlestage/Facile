# Routes and pages

A route ties an **HTTP method** and a **path** to a handler. Routes are added to the application, in any order.

## Declaring routes

```rythme
app("Shop")
  |> on_get("/" home)
  |> on_get("/products/:id" product)
  |> on_post("/cart" add)
  |> on_put("/cart/:id" replace)
  |> on_patch("/cart/:id" change)
  |> on_delete("/cart/:id" remove)
  |> on_head("/cart" weight)
  |> on_options("/cart" methods)
  |> on_any("/probe" probe)
```

| Function | Answers |
|---|---|
| `on_get(app path handler)` | `GET`, and `HEAD` too (the same response, without its body) |
| `on_post`, `on_put`, `on_patch`, `on_delete` | `POST`, `PUT`, `PATCH`, `DELETE` |
| `on_head` | `HEAD`, with its own handler |
| `on_options` | `OPTIONS` |
| `on_any` | every method |
| `route(app method path handler)` | the method given: `:get`, `:post`, `:put`, `:patch`, `:delete`, `:head`, `:options`, `:any` |

`on_get(app path handler)` is `route(app :get path handler)`. Without a route of its own, an `OPTIONS` request on a known path is answered `204` with the `Allow` header: the methods the path takes.

A path can also open a WebSocket: `on_ws(app "/chat/:name" chat)`, whose handler gets the events of each socket (see [WebSocket](/en/docs/websocket)).

**One route per method and path.** Two routes for the same method and the same path stop the application from loading, with both places: `facile check`, `facile dev` and `facile serve` say `two routes answer GET /users/:name: one is written at app.ry:6, the other at app.ry:8`. The names of the parameters do not count (`/users/:id` is `/users/:name`), nor a trailing slash; the routes of `resource`, of `mount`, of `auth.accounts` and of `admin_panel` count like the others. `on_any` beside `on_get`, and `on_head` beside `on_get`, are other routes: the route of the method asked answers first.

The application is a value like any other: since Rythme 4.0 a name can receive it, then receive a new one, so routes can also be added step by step, or in a loop. The last line of `app.ry` gives the application.

```rythme
site = app("Shop") |> on_get("/" home)
for name in ["about" "contact" "terms"] do
  site = site |> on_get("/{name}" fn(req) = static_page(name))
end
if env("PREVIEW") == Some("1") then site = site |> on_get("/drafts" drafts)
site
```

## Path parameters

```rythme
fn product(req) = "Product number {req.params.id}"

fn file(req) = "Path asked: {req.params.path}"

app("Example")
  |> on_get("/products/:id" product)
  |> on_get("/files/*path" file)
```

- `:name` captures one segment; its value is a text (`parse_int(req.params.id)` for a number);
- `*name` captures the rest of the path, slashes included, and may be empty: `/files`, `/files/` and `/files/a/b.txt` all answer, with `""`, `""` and `"a/b.txt"`;
- `/a/b/` and `/a/b` are the same route.

Paths without parameters are found in a hash table; the others are compared segment by segment, in the order they were declared.

## Groups: `mount`

An application can hold another one under a prefix, with its own middlewares:

```rythme
admin = app("Admin")
  |> on_get("/" dashboard)
  |> on_get("/orders" orders)
  |> middleware(mw.basic_auth("admin" unwrap_or(env("ADMIN_PASSWORD") "secret")))

app("Shop")
  |> on_get("/" home)
  |> mount("/admin" admin)
```

The routes of `admin` become `/admin` and `/admin/orders`, and only they go through its authentication: its middlewares guard `/admin` and everything below it (`/admin/...`), not `/administrators`. This is how a whole section of a site is put behind a password or a token.

## Middlewares for one route

Every `on_*` function, and `route`, takes a last argument: the middlewares of that route only. They are functions `fn(req next)` written in Rythme, or middlewares of `mw`, in a list (or one alone):

```rythme
fn only_admins(req next) = match req.cookie("role")
  Some("admin") -> next(req)
  _ -> problem(403 "admins only")
end

app("Shop")
  |> on_get("/" home)
  |> on_get("/stats" stats [only_admins])
  |> on_post("/api/orders" create [mw.bearer(token) mw.rate_limit(30)])
  |> on_post("/payments" pay [mw.idempotency()])
```

`/stats` goes through `only_admins`, the other routes do not. The middlewares of the application run first, then those of the route, in their order. Those of `mw` run before everything, as always, for the route the request is for: `POST /api/orders` asks for the token, `GET /api/orders` (another route) does not.

There are three places for a middleware:

| Where | Written | Runs for |
|---|---|---|
| The whole application | `middleware(app m)` | every request: the routes, the static files, the paths without a route |
| A group | `middleware(group m)`, then `mount(app "/prefix" group)` | what is under the prefix |
| One route | `on_get(app path handler [m])` | that route |

`mw.logger()`, `mw.compress()`, `mw.request_id()`, `mw.timing()`, `mw.etag()` and `mw.shield()` are switches of the whole application: Facile refuses them on one route and says where to put them.

## Static files

```rythme
app("Site") |> assets("/static" "public")
```

`public/css/site.css` is served at `/static/css/site.css`. In production each file is read once, compressed with gzip, with an `ETag` (a `304` when the browser already has it) and `Cache-Control`; a name holding a fingerprint (`app.4f3a9c1e.js`) is kept for a year. During development, files are read again at each request.

- **Brotli or gzip**, as the browser prefers them (`Accept-Encoding` and its qualities): a text, a script, a style sheet, SVG or WebAssembly of 1 kB or more is sent compressed. Brotli is made the first time a browser asks for it, once, in production; while developing, gzip only. A file compressed beforehand beside it (`app.js.br`, `app.js.gz`, made by your build) is sent as it is in place of the file to who accepts it, large files included (from the disk too).

- **Large files are never held in memory.** A file over 1 MiB (8 MiB for a text, a script or WebAssembly, which is kept compressed) stays on the disk: each response reads it in pieces of 256 kB, as fast as the client takes them (the socket, or the windows of HTTP/2 and HTTP/3), so a video of 2 GB costs the server a few hundred kB per download. Its `ETag` is made of its size and its date.
- **Parts of a file**: every file says `Accept-Ranges: bytes`, and `Range: bytes=0-1023` (`bytes=1000-`, `bytes=-500`) gets `206 Partial Content` with its `Content-Range`, the way a video player seeks or a download resumes. A range past the end gets `416`; several ranges at once, the whole file. With `If-Range`, the part is sent only if the file is still the version the client names (its `ETag` or its date), the whole new file otherwise.
- **Dates**: every file has its `Last-Modified`, and `If-Modified-Since` gets `304` when the file did not change since (`If-None-Match` wins when both are sent).

- **Hidden files are never served.** A file or a folder whose name starts with a dot (`public/.env`, `public/.git/config`, `public/docs/.htpasswd`) answers `404`, whatever the middlewares. The one exception is `.well-known/`, right in the served folder: what certificate tools, `security.txt` and application links are looked for in.
- **An HTML file may run its own scripts.** Behind the shield (or `mw.security_headers`), the policy forbids inline scripts; a `.html` file of a served folder gets the same policy with the hash of each `<script>` it writes itself, so it works as written and nothing else inline can run (see [Security](/en/docs/security#the-content-security-policy)).
- **The middlewares of the application see the files**: a gate written in Rythme guards them too (see [Middlewares](/en/docs/middlewares#static-files-404-and-405)).

`send_file` answers the same way: parts, dates, and a large file read from the disk as it leaves. For a file whose path comes from the request, it takes the folder it must stay in, and treats it the same way (`..` and hidden files answer `404`):

```rythme
fn attachment(req) = send_file(req.params.path {root: "uploads"})

app("Site") |> on_get("/attachments/*path" attachment [auth.login_required])
```

## Missing pages and errors

```rythme
fn missing(req) = page({title: "Not found" status: 404} [h1("This page does not exist")])

fn failed(req message) = page({title: "Oops" status: 500} [h1("Something went wrong")])

app("Site")
  |> not_found(missing)
  |> on_error(failed)
```

Without `not_found`, Facile answers a plain 404 page (or JSON when the client does not accept HTML). A method not planned on a known path gives `405` with the `Allow` header (and `OPTIONS` gives `204` with the same header). During development, a runtime error shows Rythme's whole message; in production, a short page.

### One format for every error: `on_error`

Errors are sent as `{"error": "message"}` by default. Given a function of **three** arguments, `on_error` replaces that format for the whole application: it gets the request, the status and the message of every error response, and what it returns is sent.

```rythme
fn errors(req status message) = match req.header("accept")
  Some(accept) if accept.contains("text/html") -> page("Error {status}" h1("{status}") p(message) a({href: "/"} "Home"))
  _ -> json({error: {status: status message: message}})
end

app("Shop")
  |> on_get("/products/:id" fn(req) = Err(:not_found))
  |> on_error(errors)
```

```json
{"error":{"status":404,"message":"not_found"}}
```

| It is called for | The message |
|---|---|
| a path without a route (`404`), a method the path does not take (`405`) | `not found`, `method not allowed` |
| a body larger than the limit (`413`, over HTTP/1.1, HTTP/2 and HTTP/3) | `the body of the request is too large` |
| a handler that returns `None`, `Err(:not_found)`, `Err("...")`, `Err({status: 409 error: "..."})` | `not found`, the name of the symbol (`not_found`), the text, the `error` of the record |
| `problem(422 "the title is missing")`, the `400` of `req.json()?` | the text |
| the errors of `resource` (`404`, `409`, `422`, a body that is not JSON, a wrong `?limit=`) | the `error` it would send |
| a handler that fails (`500`) | Rythme's whole message: show it in development only |

- A response it returns with the status `200` (a page, a record) is sent with the status of the error; another status is kept. The headers of the error it does not write itself stay: `Allow` of a `405`, those the middlewares added.
- It is not called for the refusals of the middlewares of `mw` (the shield has its own format: `mw.shield({error_format: :problem})`), nor for the responses you build yourself (`json(x 404)`, `"Gone" |> status(410)`), nor for `not_found`'s.
- The middlewares see the error before it (`next(req)` gives `{status: 404 ...}`); the response of `on_error` is the one sent. If `on_error` itself fails, the error is sent as Facile writes it, and the failure is printed.
- A function of **two** arguments, `fn(req message)`, is called only when a handler fails, as before: its response is sent with `500` unless it gives another status.

## At startup

```rythme
fn fill() = if db.count(tasks) > 0 then Ok([]) else db.insert_all(tasks [{title: "Welcome"} {title: "Read the documentation"}])

app("Tasks") |> models([tasks]) |> on_start(fill)
```

`on_start` is called **once**, before the workers start serving. When it returns `Err(...)`, the server does not start: `facile serve` says `` `on_start` returned `Err`: ... `` with what the error holds, and ends with a status other than 0 (on Heroku, the dyno crashes and the log says why). An error while it runs does the same. `facile check` does not run it.

The server does not start either when its port is taken: `the port 3000 is already in use: another program (or another facile) listens on it`, said before the database is touched. The workers of one server share the port; a second server on the same port, of Facile or another program, is refused.

## Settings

```rythme
app("Shop") |> settings({port: 8080 workers: 4 quiet: true client_ip: :cloudflare})
```

| Setting | Effect | Default |
|---|---|---|
| `port` | the port to listen on, when neither `--port` nor `PORT` says | `3000` |
| `workers` | the number of worker threads, when neither `--workers` nor `WEB_CONCURRENCY` says | one per core |
| `quiet` | `true`: no startup line, and no request log even with `mw.logger()` | `false` |
| `client_ip` | where the client's address is read (see [Security](/en/docs/security)) | the connection; on Heroku, its router |
| `cache` | `false`: no cache of pure responses | `true` |
| `body_limit` | the largest body the server reads, in bytes | 8 MiB |
| `lang` | the language of the pages and of Facile's messages (see [The language](#the-language)) | English, unless the environment says |
| `theme` | `true`, `:light` or `:dark`: the built-in theme on every page (see [Views](/en/docs/views#the-built-in-theme)) | no theme |
| `secret`, `previous_secret` | the key that signs sessions and logins, and the keys it replaces (see [Authentication](/en/docs/authentication#the-key)) | `APP_KEY`, `APP_KEY_PREVIOUS` |
| `session_ttl` | how long a session lasts, in seconds | 30 days |
| `tls` | `{cert key}`: the server speaks HTTPS and HTTP/2 itself; also `http2`, `http3`, `redirect`, `challenges` (see [Deploying](/en/docs/deploy#https-without-a-proxy)) | plain HTTP; `TLS_CERT` and `TLS_KEY` win |

The settings Facile reads are checked when they are written: a wrong value stops the application from loading, and says what to write.

The port is chosen in this order: the `--port` option, the `PORT` variable, `settings(app {port: ...})`, then 3000. What the host sets always wins over what the application wrote.

Your own settings are read with Rythme's `env(name)`, which gives `Some(text)` or `None`:

```rythme
site_name = unwrap_or(env("SITE_NAME") "My site")
```

While you develop, write them in a **`.env` file** next to `app.ry`: `facile dev`, `serve`, `check`, `test`, `routes`, `doctor`, the generators and the `db:` commands read it at startup.

```sh
# .env
PORT=8080
SITE_NAME="My shop"
export API_TOKEN='0123456789abcdef0123'
```

One `KEY=value` per line; `#` starts a comment; `export` is allowed; values may be between quotes. A variable the environment already has **keeps its value**: in production the host's settings count, not the file. `facile new` puts `.env` in `.gitignore`, and `facile deploy` writes `.env.example`, the list of the settings to copy: keep secrets out of Git.

### The language

Every text Facile writes by itself, its default 404 and 500 pages, the pages of `auth.accounts` and of the admin panel, its JSON errors (`{"error": "not found"}`), its messages in the terminal, and the `lang` of the pages that do not give one, follow one rule:

1. `settings(app {lang: "fr"})`, when the application says;
2. otherwise `--lang fr` on the command line;
3. otherwise the locale of the environment: `RYTHME_LANG`, then `LC_ALL`, `LC_MESSAGES`, `LANG`, `LANGUAGE` (`fr_FR.UTF-8` is French);
4. otherwise **English**.

A container (Docker, Heroku) has no locale: without `lang`, an application answers in English there, whatever the language of the machine it was written on. Facile's texts are in English and French; another language (`es`, `de`...) is written in the `lang` of the pages, and Facile's own texts are in English.
