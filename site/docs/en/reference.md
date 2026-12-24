# Reference

Every function Facile adds to Rythme, with what it does. This page is written by `facile reference --lang en`, from the code.

## Application

| Function | Effect |
|---|---|
| `app(name)` | A new web application, without routes yet. The file ends with the application to serve. |
| `route(app method path handler middlewares)` | The application with one more route: `route(app :get "/tasks/:id" detail)`. The handler gets the request. Optional: middlewares for this route only (`[only_admins mw.bearer(token)]`). |
| `on_get(app path handler middlewares)` | `route(app :get path handler)`. Optional: middlewares for this route only. |
| `on_post(app path handler middlewares)` | `route(app :post path handler)`. |
| `on_put(app path handler middlewares)` | `route(app :put path handler)`. |
| `on_patch(app path handler middlewares)` | `route(app :patch path handler)`. |
| `on_delete(app path handler middlewares)` | `route(app :delete path handler)`. |
| `on_head(app path handler middlewares)` | `route(app :head path handler)`: its own answer to `HEAD` (without one, `HEAD` uses the `GET` route). |
| `on_options(app path handler middlewares)` | `route(app :options path handler)`. |
| `on_any(app path handler middlewares)` | `route(app :any path handler)`: every method. |
| `middleware(app middleware)` | The application with a middleware around every request: a function `fn(req next)`, or one of `mw`. It sees the routes, the static files of `assets`, and the paths without a route (404, 405). For one route, give it to the route; for a group, to an application put under a prefix by `mount`. |
| `mount(app prefix other_app)` | The routes of another application under a prefix, with its middlewares: `mount(app "/admin" admin)`. |
| `assets(app prefix folder)` | Serves the files of a folder: `assets(app "/static" "public")`, with Brotli or gzip (a `.br` or `.gz` file beside it is sent in its place), ETag, Last-Modified and cache headers, and parts of a file (`Range`: 206); a large file is read from the disk in pieces as the client takes it, never held in memory. Hidden files and folders (a name that starts with a dot: `.env`, `.git/`) are never served, but `.well-known/`; an HTML file gets a Content-Security-Policy that allows the scripts it writes itself. |
| `models(app models)` | The models whose tables the server creates or completes when it starts. |
| `resource(app path model actions)` | A REST API for a model: GET and POST on the path, GET, PUT, PATCH and DELETE on `path/:id`. Optional: the actions to keep (`[:list :show]`). |
| `not_found(app handler)` | The handler for paths without a route (a 404 page). |
| `on_error(app handler)` | One place for every error response: `on_error(app fn(req status message))` is called for the 404s and 405s of Facile, the 413 of a body too large, `None`, `Err(...)` and `problem(...)` (the 400 of `req.json()?` too), and a handler that fails (500), with the request, the status and the message; what it returns is sent (with that status when it says none), with the headers of the error (`Allow`...). Not for the refusals of `mw` (the shield has `error_format`) nor for the responses built by hand (`json(x 404)`). `fn(req message)` is only called when a handler fails, as before. |
| `on_start(app function)` | A function called once when the server starts (to fill a database, say). When it returns `Err(...)`, or fails, the server does not start, and says why. |
| `settings(app settings)` | Settings: `{port: 8080}` (`PORT` and `--port` win), `{workers: 4}`, `{quiet: true}` (no startup line, no request log), `{client_ip: :forwarded}` (where the client's address is read: :direct, :forwarded, :cloudflare, :fly or a header's name), `{cache: false}`, `{body_limit: 1000000}`, `{lang: "fr"}`, `{theme: true}` (the built-in theme on every page), `{title_template: "%s · Shop" base_url: "https://shop.example.com" locale: "en_US" twitter: "@shop" site_name: "Shop"}` (the SEO of every page, see `page`), `{secret: "..."}` (the key that signs sessions, in place of `APP_KEY`; `{previous_secret: [...]}` for the keys it replaces), `{session_ttl: 86400}` (how long a session lasts, in seconds), `{session: {store: :kv ttl: 86400}}` (sessions, and the logins of `auth.accounts`, kept on the server in the key-value store: the cookie holds only a random id; `:cookie`, the default, keeps them in their signed cookie), `{tls: {cert: "cert.pem" key: "key.pem"}}` (HTTPS and HTTP/2 served by the server itself, from two PEM files; `TLS_CERT` and `TLS_KEY` win; optional `http2: false`, `http3: true` (HTTP/3 too, on the UDP port of the same number, with a `facile` built with `--features http3`), `redirect: 80` for a port that sends plain HTTP to HTTPS, `challenges: "/var/www/acme"` for the files of a certificate tool). |
| `database(app url)` | The database: `memory://`, `memory://app.facile` (kept in a file), `sqlite://app.db`, `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...` (Nuage DB: `nuage(app "data")`). `DATABASE_URL` wins when it is set. |
| `admin_panel(app options)` | An admin panel for the models, made from their fields: `GET /admin` (every model with its number of rows), `/admin/<table>` (the rows, with `?q=` searching the texts, `?sort=<field>&dir=desc`, `?<bool field>=true`, `?page=`), `/admin/<table>/new`, `/admin/<table>/:id` and `/admin/<table>/:id/delete`. Forms follow the kinds and the rules of the fields, and are checked as `db.insert` does; fields named `password`, `secret` or `token` are never shown. Who gets in: with `auth.accounts`, the administrators; without, only this machine outside production; or `allow`. Options: `{models: [tasks projects auth.users] path: "/admin" title: "Admin" per_page: 25 allow: fn(req) = ...}`. |

## Operations

| Function | Effect |
|---|---|
| `health(app path)` | A health check: `GET /health` (or the path given) answers 200 with `{"status": "ok", "database": {"kind": "postgres", "ok": true}, "uptime_seconds": 42, "facile": "..."}`, and 503 when the database does not answer. |
| `metrics(app path options)` | Counts every request (by status class, with a duration histogram) and serves the counts in Prometheus' text format at `GET /metrics` (or the path given), to this machine only, or with `Authorization: Bearer <token>` when `METRICS_TOKEN` (or the option `{token: "..."}`) is set. |
| `api_docs(app title options)` | Documents the API: `GET /openapi.json` is an OpenAPI 3.1 document built from the routes (those of each `resource` with the schema of its model), `GET /docs` shows it with Swagger UI. Options: `{path: "/openapi.json" docs: "/docs" version: "1.0.0" description: "..."}`. |
| `describe(app method path description)` | Describes a route for the API documentation: `describe(app :get "/stats" {summary: "Statistics" tags: ["stats"]})`. Also `description`, `query: {q: "..."}`, `body: model`, `returns: model`, `responses: {"404": "..."}`, `deprecated: true`, `hidden: true`. |
| `pwa(app options)` | An installable application that works offline: serves the web app manifest (`/manifest.webmanifest`) and a service worker (`/sw.js`), and every `page` links them. Options: `{name short_name description theme_color background_color icons: [{src sizes type purpose}] start_url display scope id orientation lang categories offline precache: [...] network_only: [...]}`. |

## Request

| Function | Effect |
|---|---|
| `req.header(name)` | A header of the request: `Some(value)` or `None`. Names have no case. |
| `req.cookie(name)` | A cookie of the request: `Some(value)` or `None`. |
| `req.body()` | The body of the request, as text. |
| `req.json()` | The body read as JSON: `Ok(value)` or `Err(message)`. |
| `req.form()` | The fields of a form sent by the browser, as a record. |
| `req.ip()` | The client's address: the connection's, or the one a proxy gives when `settings(app {client_ip: :forwarded})` names it. |
| `req.session()` | The session of the visitor: the record written by `with_session`, or `{}`. Read from a signed cookie: a cookie that was changed, or has expired, is no session. |
| `req.user()` | The user who is logged in: `Some({id email name admin two_factor created_at updated_at})`, or `None` for a visitor. Needs `auth.accounts(app)`. |
| `req.bytes()` | The body of the request as it came, whatever it holds: a list of bytes, whole numbers from 0 to 255 (`req.body()` is the same body read as text). Also `file.bytes()` for a file of `req.multipart()`, and `res.bytes()` for a response in a test. `bytes("text")` stays Rythme's: the bytes of a text. |
| `req.multipart(options)` | A form sent with `enctype="multipart/form-data"`: `Ok({fields files})`, where `fields` is a record of the fields that are not files and `files` the list of the files, each `{name filename content_type size}` (`name` is the field of the form, `filename` the name the browser gave, without any folder: never trust it as a path). `file.save("uploads/photo.png")` writes a file, `file.bytes()` gives its bytes, `file.body()` its content as text; a `:binary` field of a model takes the file itself, and `binary(file file.content_type)` sends it back. `Err({status error})` otherwise, which `?` answers: 415 when the request is not such a form, 400 when it cannot be read, 413 past a limit. Options, under the body limit: `{max_file: 5000000}` (the largest file, in bytes), `{max_files: 20}`, `{max_parts: 100}`, `{max_field: 1048576}` (the largest field that is not a file). |
| `file.save(path)` | Writes a file of `req.multipart()` under a path of the application's folder (its folders are made): `Ok(path)` or `Err(message)`. Choose the name yourself (`"uploads/{uuid()}.png"`): the one the browser gave is the visitor's. (`save(key value options)` stays the effect of islands.) |

## Responses

| Function | Effect |
|---|---|
| `html(content status)` | An HTML response, from a text or a view. |
| `json(value status)` | A JSON response: records are objects, lists arrays. |
| `status(response code)` | The response with another status: `"Not found" \|> status(404)`. |
| `redirect(url code)` | A redirection: 303 See Other (after a form) unless given: 301 (moved for good), 302, 307 and 308 (the method and the body are kept). |
| `with_header(response name value)` | The response with a header. |
| `with_cookie(response name value options)` | The response with a cookie (HttpOnly, SameSite=Lax, Secure in production and over the server's own HTTPS). Options: `{max_age path same_site http_only secure}`; `{max_age: 0}` deletes it. |
| `send_file(path options)` | The content of a file, with its media type, its `ETag` and its `Last-Modified`: a large one is read from the disk in pieces as the client takes it, `Range` gets a part (206), `If-Modified-Since` a 304. `{download: "invoice.pdf"}` asks the browser to save it under that name. For a path that comes from the request, name the folder it must stay in: `send_file(req.params.path {root: "uploads"})` answers 404 to `..` and to hidden files (`.env`), as `assets` does. |
| `binary(bytes content_type)` | A response whose body is bytes, sent as they are: a list of whole numbers from 0 to 255 (`binary(req.bytes() "image/png")`), a file of `req.multipart()` (`binary(file file.content_type)`), or the Base64 text a `:binary` field of a model holds (`binary(photo.image "image/png")`). `application/octet-stream` when the type is not given. For a file on the disk, `send_file` reads it in pieces. |
| `no_content()` | An empty response (204). |
| `problem(status detail)` | A JSON error: `problem(422 "the title is missing")` gives `{"error": "the title is missing"}`. |

## Sessions

| Function | Effect |
|---|---|
| `with_session(response session options)` | The response with the session written: a record, read again by `req.session()` at the next requests. By default it is in its cookie, signed with `APP_KEY` (the visitor can read it, not change it); with `settings(app {session: {store: :kv}})` it is kept on the server, in the key-value store, and the cookie holds only a random id, signed. The cookie is `HttpOnly`, `SameSite=Lax`, `Secure` in production, and lasts 30 days (`settings(app {session: {ttl: seconds}})`). Option: `{renew: true}`, a new id for a session kept on the server (at a login: the id the visitor had before no longer works). |
| `clear_session(response)` | The response that ends the session: its cookie is deleted, and, kept on the server, its record too. |

## auth

| Function | Effect |
|---|---|
| `auth.accounts(app options)` | Accounts for the application: the pages `/register`, `/login`, `/logout`, `/forgot-password`, `/reset-password`, `/account` and `/two-factor`, in the built-in theme, in English or French (`settings(app {lang})`), and the table `users`. Passwords are hashed with Argon2id, failures are counted (5, then 15 minutes), reset links are signed and work once, two-factor codes work with any authenticator app. Options: `{prefix: "/auth" home: "/dashboard" name: "My app" url: "https://example.com" secret previous_secret registration: false two_factor: false admins: ["me@example.com"] session_ttl: 2592000 throttle: {attempts: 5 minutes: 15} mailer: fn(link) hasher: :fast_for_tests}`. |
| `auth.login_required` | A middleware that lets logged-in users through: visitors are sent to the login page and come back afterwards; clients that do not ask for a page (`Accept: application/json`) get `401`. For one route (`on_get(app "/dashboard" dashboard [auth.login_required])`), a group (`mount`) or the whole application (`middleware(app auth.login_required)`: the login pages stay open). |
| `auth.admin_required` | A middleware that lets administrators through (`admin` is true on their row): `403` for the other users, the login page for visitors. |
| `auth.users` | The model of the users, to query like any model (`auth.users \|> where(:admin true) \|> db.all`) or to list in an API (`resource(app "/api/users" auth.users [:list :show])`): `{id email name admin two_factor created_at updated_at}`. It never holds the password nor the two-factor secret. |
| `auth.login(credentials)` | Logs a user in from a handler, for an API: `auth.login({email password code})` gives `Ok(response)`, the user in JSON with the cookie of its login, or `Err({status error reason})`, where `reason` is `credentials`, `code_required`, `code`, `too_many` (with `retry_after`, in seconds) or `other_site`. Failures are counted with those of the login page. |
| `auth.logout()` | Logs the user of the request out from a handler, for an API: `Ok(response)`, an empty response that takes the cookie of the login back, or `Err({status: 403 ...})` for a request of another site. |
| `auth.create_user(user)` | Creates a user from code, with the rules of the sign-up page: `auth.create_user({email: "ada@example.com" name: "Ada" password: "..." admin: true})` gives `Ok(user)`, or `Err({status: 422 error fields})`. |
| `auth.set_password(id password)` | Gives a user (its id, or its record) a new password: `Ok(user)` or `Err(...)`. Its sessions and its reset links end. |
| `auth.logout_everywhere(user)` | Logs a user (its record, or its id) out everywhere: every login it has, on every device, ends at its next request; its password stays. `Ok(user)`, or `Err({status: 404 ...})` without such a user. With `settings(app {session: {store: :kv}})` the logins kept on the server are deleted too. |

## Middlewares

| Function | Effect |
|---|---|
| `next(req)` | Runs the rest of the chain (the next middlewares, then the handler) and returns its response `{status headers body}`. |

## mw

| Function | Effect |
|---|---|
| `mw.security_headers(options)` | Security headers: Content-Security-Policy (WebAssembly allowed), HSTS, X-Content-Type-Options, X-Frame-Options, Referrer-Policy, Permissions-Policy, Cross-Origin-Opener-Policy. Options: `{csp: "..."}`. |
| `mw.cors(origins options)` | CORS: the origins allowed to call the API (`"*"` for all), and the answers to preflight requests. |
| `mw.rate_limit(limit)` | At most this many requests per minute and per address; then 429 with Retry-After. Or a rate with a burst: `mw.rate_limit({per_second: 20 burst: 100})` lets an address send 100 requests at once, then 20 a second (`per_minute` too; `burst` is the rate when not given). |
| `mw.logger()` | A line per request on the standard output: method, path, status, duration. |
| `mw.compress()` | Brotli or gzip for texts, JSON, SVG and WebAssembly of 1 kB or more, as the browser prefers them (`Accept-Encoding` and its qualities; Brotli when they are equal); computed once for cached responses. Images, archives and bodies made over time pass as they are. |
| `mw.timeout(seconds)` | A request that takes longer than this many seconds gets 503: its handler is stopped at its next call to the database, to the key-value store or to the request, and a computation without such calls is stopped by a budget of calls (within a few times the limit); an answer that comes late is replaced by the 503. Not interrupted: a function of Rythme that waits (`sleep`, `http_get`), and tasks on other cores. For one route, a group (`mount`) or the whole application; the shortest applies. |
| `mw.concurrency(limit)` | At most this many requests in progress at once, counted by every worker: the others get 503 with `Retry-After: 1` at once. For an expensive route (`on_get(app "/report" report [mw.concurrency(2)])`), so that the workers stay free for the others; a group or the whole application too. |
| `mw.decompress(options)` | Reads the bodies sent compressed (`Content-Encoding: gzip`, `deflate` or `br`) decompressed, for every request of the application, before the other middlewares: `req.body()` and `req.json()` see what was sent. Never more than the body limit once decompressed (`{max: 10000000}` for another): past it, 413, without decompressing the rest; 400 when the body is not what its coding says, 415 for another coding. |
| `mw.request_id()` | An `X-Request-Id` on every response (the one received, or a new one). |
| `mw.timing()` | A `Server-Timing` header: the time spent on the request, shown by the browsers' tools. |
| `mw.basic_auth(user password)` | HTTP Basic authentication (compared in constant time). For part of a site: give it to a route, or to an application put under a prefix by `mount`. |
| `mw.bearer(token)` | Requires `Authorization: Bearer <token>` (compared in constant time). For part of a site: give it to a route, or to an application put under a prefix by `mount`. |
| `mw.body_limit(bytes)` | Refuses bodies larger than this (413). |
| `mw.headers(headers)` | Headers added to every response: `mw.headers({"x-powered-by": "Facile"})`. |
| `mw.cache_control(value)` | A `Cache-Control` header on every response. |
| `mw.https()` | Behind a proxy, redirects `http://` to `https://` in production. A server that speaks HTTPS itself (`settings(app {tls: ...})`) redirects from its plain port: `{tls: {... redirect: 80}}`. |
| `mw.waf(options)` | A web application firewall: refuses SQL injections, XSS, path traversal, Log4Shell and command injections in paths, queries and headers (403). `{headers: false}` reads the path and the query only. |
| `mw.block_bots()` | Refuses attack robots and the paths they probe (`/.env`, `/wp-admin`...). |
| `mw.csrf(options)` | Refuses POST, PUT, PATCH and DELETE requests sent by another site (Origin and Sec-Fetch-Site checked). Options: `{trusted_origins: ["https://app.example.com"]}` (other origins allowed to write: a front end served elsewhere; allowing it in `mw.cors` does not trust it here), `{exempt: ["/auth/callback"]}` (paths that are not checked, with what is below them). |
| `mw.idempotency(options)` | A POST or PATCH carrying an `Idempotency-Key` header runs once: sent again, it gets the first answer, marked `Idempotent-Replayed: true`. Kept 24 hours (`{ttl: seconds}`), shared by the workers; with `{store: :kv}`, kept in the key-value store of the application and shared by every server that shares its database. The same key with another request: 422; while the first one runs: 409. |
| `mw.ip_filter(options)` | Lets addresses in or keeps them out: `mw.ip_filter({allow: ["203.0.113.7" "10.0.0.0/8" :private] deny: ["198.51.100.0/24"]})`. Addresses and networks (CIDR), IPv4 and IPv6; `:private` is the private networks and this machine. `deny` always wins; with `allow`, only its addresses get in; the others get 403. The address is the one `settings(app {client_ip})` reads. For part of a site: a route, or a group under `mount`. |
| `mw.host_filter(hosts)` | Only answers the requests addressed to these names: `mw.host_filter(["example.com" "*.example.com" :localhost])` (`*.example.com` is every name below `example.com`, not `example.com` itself; `:localhost` is `localhost`, `127.0.0.1` and `[::1]`; ports are ignored). Another `Host` gets 421, none gets 400: a forged `Host` never reaches the links the application writes. |
| `mw.api_key(keys options)` | Requires one of these keys in the `X-Api-Key` header (compared in constant time; 401 otherwise): `mw.api_key([key_of_ada key_of_grace])`. Options: `{header: "x-partner-key"}` (another header), `{query: "api_key"}` (the key may also come in the address, `?api_key=...`). For part of a site: a route, or a group under `mount`. |
| `mw.maintenance(options)` | Answers 503 with `Retry-After` to every request while the site is in maintenance: when the `MAINTENANCE` variable of the environment is set (to something else than `0`, `false`, `off` or `no`) at startup, or with `{on: true}`. Options: `{retry_after: 600}` (seconds; 300 when not given), `{message: "Back at 6 pm."}`, `{allow: ["203.0.113.7" :private]}` (addresses still let in), `{exempt: ["/health"]}` (paths still served). Browsers get a page, programs get JSON. |
| `mw.etag()` | An `ETag` on the `GET` and `HEAD` responses of the handlers (200, up to 4 MiB), and `304` without the body when the browser already has that version (`If-None-Match`). Computed once for cached responses. Static files have theirs already. |
| `mw.signature(secret options)` | Checks that the body of a request was signed by who shares the secret (webhooks): an HMAC-SHA256 compared in constant time, 401 otherwise. `{provider: :github}`, `:stripe`, `:slack` or `:shopify` read the signature as each sends it, with its time when it has one (5 minutes at most, `{tolerance: seconds}`). For another sender: `{header: "x-signature"}`, with `prefix: "sha256="`, `encoding: :base64` (:hex when not given) and `timestamp: "x-timestamp"` (a header holding the time in seconds; `<time>.<body>` is then what is signed). Give it to the route that receives the webhook. |
| `mw.shield(options)` | All the protections at once: WAF, robots, security headers, CSRF, 300 requests a minute, compression, request ids. Options: `{preset: :strict}` (HTTPS, automatic bans, tighter limits and headers) or `{preset: :api}` (JSON only, no CSRF), `{without: [:block_bots]}`, `{rate_limit: 600}` or `{rate_limit: {per_second: 20 burst: 100}}`, `{body_limit: 1000000}`, `{csp: "..."}`, `{csrf: {trusted_origins: ["https://app.example.com"] exempt: ["/auth/callback"]}}`, `{error_format: :problem}` (refusals as application/problem+json with `code` and `request_id`; :json when not given, :text, :empty), `{log: true}` (a line per refused request), `{on_event: fn(event)}` (called with each refusal: `{guard code status enforced ip method path request_id}`), `{monitor: true}` or `{monitor: [:waf]}` (these only watch: what they would refuse is counted and told, and goes on). |
| `hmac_sha256(secret text)` | The HMAC-SHA256 of a text with a secret, in 64 hexadecimal digits: the signature `mw.signature` checks, to sign what you send to another server. |

## WebSocket

| Function | Effect |
|---|---|
| `on_ws(app path handler options)` | The application with a WebSocket route: `on_ws(app "/chat/:name" chat)`. The handler gets each event of a socket, `{type id req rooms text binary data code reason json}` where `type` is `:open`, `:message` or `:close`, and returns the list of what to do, made with `ws` (`[ws.send("hello")]`, or `[]`). Optional: `{origins: ["https://chat.example.com"]}` (the sites whose pages may connect: the application's own address when not given, `:any` for all), `{max_message: 65536}` (bytes, 1 MiB when not given), `{idle: 90}` (a socket silent for that many seconds is closed), `{ping: 30}` (a silent socket is pinged this often; 0 for never), `{max_connections: 10000}`, `{protocols: ["chat.v1"]}`, `{middlewares: [auth.login_required]}`. |
| `event.json()` | The text of a message read as JSON: `Ok(value)` or `Err(message)`. |
| `ws.send(message)` | An action for the handler of a socket: sends a message to the socket of the event. A text is sent as it is, any other value as JSON. |
| `ws.send_json(value)` | An action: sends a value as JSON to the socket of the event (a text too: `"hi"` is sent with its quotes). |
| `ws.send_binary(bytes)` | An action: sends a binary message, a list of bytes (`bytes("text")`, `[137 80 78 71]`). |
| `ws.join(room)` | An action: puts the socket of the event in a room. It then gets what is broadcast or published there, on whichever worker. A socket leaves its rooms when it closes. |
| `ws.leave(room)` | An action: takes the socket of the event out of a room. |
| `ws.broadcast(room message options)` | An action: sends a message to every socket of a room, the sender too if it is in it. Optional: `{except: event.id}` (all but this socket), `{binary: true}` (the message is a list of bytes). |
| `ws.close(code reason)` | An action: closes the socket of the event, with a code (1000 when not given; yours go from 3000 to 4999) and a short reason. What follows it in the list is not sent. |
| `ws.publish(room message options)` | Sends a message to every socket of a room, at once, from any handler (an ordinary route after a `POST`, `on_start`, a task): `ws.publish("orders" {id: 42 state: "paid"})`. Returns how many sockets are in the room. Same message and options as `ws.broadcast`. |
| `ws.count(room)` | How many sockets are in a room, on every worker. |

## Streams and Server-Sent Events

| Function | Effect |
|---|---|
| `on_sse(app path handler options)` | The application with a route of Server-Sent Events (`EventSource` in the browser): `on_sse(app "/events" live)`. The handler gets the request and returns what to do when a client connects, made with `sse` (`[sse.join("orders") sse.send("hello")]`), or a response that refuses (`Err(:forbidden)`). The connection then stays open: `sse.publish(room event)` reaches its client. Options: `{keep_alive: 15}` (seconds between the comments that keep a quiet connection open; 0 for none), `{retry: 5000}` (what the browser waits before it connects again, in milliseconds), `{max_connections: 10000}` (on every worker; past it, 503), `{middlewares: [auth.login_required]}`. |
| `stream(state step options)` | A response whose body is made over time by a function: `step(state)` gives `Some([piece next_state])`, or `None` at the end; a piece is a text or bytes. The worker calls it when the client has taken what came before; `{every: 1000}`: not more often than every second. `{content_type: "application/x-ndjson"}` (text when not given). The request is over when it runs: put in the state what it needs. |
| `sse.send(event)` | An action for the handler of `on_sse`: sends an event to the client that connects. A text is its data; a record says `{event data id retry comment}` (`data` that is not a text is sent as JSON); any other value is its data, as JSON. |
| `sse.join(room)` | An action for the handler of `on_sse`: puts the client in a room. It then gets what is published there, from any worker. It leaves its rooms when it goes. |
| `sse.publish(room event)` | Sends an event to every client of a room, at once, from any handler (a route after a `POST`, `on_start`, a task): `sse.publish("orders" {event: "paid" data: {id: 42} id: "42"})`. Returns how many clients got it. |
| `sse.count(room)` | How many clients a room has, on every worker. |
| `sse.stream(state step options)` | A response of Server-Sent Events made by a function: `step(state)` gives `Some([event next_state])`, or `None` at the end. The worker calls it when the client has taken the event before; `{every: 1000}`: not more often than every second; `{keep_alive: 15}` as for `on_sse`. The request is over when it runs: put in the state what it needs. |

## Pages and views

| Function | Effect |
|---|---|
| `page(settings content...)` | A whole HTML page. Settings: `{title description lang url image icon css: [...] js: [...] style head: [...] json_ld theme_color alternates noindex nofollow robots status}`; for search engines and social networks, `type` (Open Graph's, `"website"` without it), `site_name`, `locale` (`"en_US"`), `twitter` (`"@shop"`), `title_template` (`"%s · Shop"`: the `<title>`, `%s` being the page's) and `base_url` (`"https://shop.example.com"`: the canonical URL, the image and the other languages made absolute), each also given once for every page by `settings(app {...})`; `style: "..."` is CSS written in the page, allowed by its hash; the built-in theme (`theme: true`, `:light`, `:dark`), animated changes of page (`transitions: true`), the next pages loaded before the click (`prefetch` and `prerender`: `:hover`, `:press`, `:visible`). Another setting is a mistake, said with the nearest one. |
| `with_csp(response sources)` | The response with sources added to its Content-Security-Policy, for itself only: `with_csp(res "script-src https://cdn.example.com")`. |
| `island(component props)` | A component computed on the server and brought to life in the browser by WebAssembly: `island(counter.component {start: 0})`. |
| `stylesheet(href)` | A `<link rel="stylesheet">`. |
| `script(src)` | A `<script type="module">` loaded from a file. |
| `meta(attributes)` | A `<meta>` element: `meta({name: "author" content: "Ada"})`. |
| `template(name values)` | A file of the folder `templates/` of the application, rendered with minijinja (Jinja's language: `{{ title }}`, `{% for %}`, `{% if %}`, filters, `{% extends "base.html" %}` and `{% block %}`, `{% include %}`, macros), given a record of values: `template("tasks.html" {title: "Tasks" tasks: db.all(tasks)})`. Values are escaped in `.html`, `.htm` and `.xml` files (`\|safe` for HTML you trust; a view given is written as HTML). The result is a view: a handler returns it as HTML, a page holds it. The files are read when the application loads, and a mistake stops it with the file and the line; `facile dev` reloads them when they change. |
| `h(tag attributes children)` | Any HTML element: `h("input" {name: "q"})`, `h("my-widget" "text")`. |
| `raw(html)` | HTML written as it is, without escaping (only for HTML you trust). |
| `fragment(children ...)` | Several children without an element around them. |
| `render(view)` | The HTML of a view, as text. |
| `markdown(text)` | Markdown as a view: headings with anchors, emphasis, code (Rythme colored), links, lists, quotes, tables. HTML in the text is shown as text. |
| `toc(text)` | The headings of a Markdown text: `[{level title anchor}]`, for a table of contents. |
| `highlight(code)` | Rythme code, colored (`<span class="tok-keyword">`...). |

## Islands: effects

| Function | Effect |
|---|---|
| `with_effects(state effects)` | What `init` or `update` returns to ask the browser for effects with the new state: `with_effects(s [after(1000 :tic)])`. |
| `fetch_json(url to_message)` | Fetches JSON; its result goes to `update` as `to_message(Ok(value))` or `to_message(Err(message))`. |
| `send_json(method url body to_message)` | Sends JSON (`:post`, `:put`, `:patch`, `:delete`); the answer goes to `update` like for `fetch_json`. |
| `after(milliseconds message)` | Gives the message to `update` after this many milliseconds. |
| `save(key value options)` | Keeps a value in the browser (localStorage), as JSON. `{storage: :session}` keeps it in the tab's sessionStorage instead: gone when the tab closes, and not seen by the other tabs. |
| `load(key to_message options)` | Reads a value kept by `save`: `to_message(Some(value))` or `to_message(None)`. `{storage: :session}` reads the tab's sessionStorage. |
| `navigate(url options)` | Goes to another page. `{reload: false}` changes the address without loading a page: the islands that follow `location` get the new one (a same-site address only; another site is always loaded). `{replace: true}` takes the place of the current address in the history instead of adding one. |
| `location(to_message)` | Follows the address of the page: `to_message({path query hash url})` now, then at each change made without reloading: `navigate(url {reload: false})`, the back and forward buttons, and the links of the island to the same site, which then change the address without loading a page (but those with `target`, `download` or `rel: "external"`). `query` is a record of texts: `get(loc.query "tab")`. |
| `focus(selector)` | Puts the focus on an element of the page (`"#name"`). |
| `ws_open(url to_message)` | Opens the island's WebSocket (`"/chat/ada"`, or a whole `wss://` address). Each event goes to `update` as `to_message({type text code reason})`, where `type` is `:open`, `:message` or `:close`. A connection that drops is opened again, waiting longer each time (1 s, 2 s, 4 s... up to 30 s). An island has one socket: opening another closes the first. |
| `ws_send(message)` | Sends a message on the island's socket: a text as it is, any other value as JSON. What is sent before the socket is open leaves when it opens. |
| `sse_open(url to_message options)` | Listens to Server-Sent Events (a route of `on_sse`, or `sse.stream`): each event goes to `update` as `to_message({type event data id})`, where `type` is `:open`, `:message` or `:error` (the connection dropped; the browser connects again by itself, sending the `id` of the last event). Events without a name come; those with one, when named: `{events: ["paid"]}`. An island listens to one address: opening another closes the first. |
| `sse_close()` | Stops listening to the island's events, for good. |
| `ws_close()` | Closes the island's socket, for good: it is not opened again. |
| `query(key url to_message options)` | Shared data, kept in the page under a key: every island that asks for `"tasks"` shows the same data, fetched once. `to_message(Ok(value))` comes at once when the page already has the data, then again each time it changes (fetched again, `mutate`, `invalidate`, `set_query`); `to_message(Err(message))` when the request fails. Data already there is fetched again behind, unless it is younger than `{stale: seconds}`. |
| `mutate(method url body to_message options)` | Sends a change as JSON, like `send_json`; once it succeeded, the queries whose key starts with one of `{invalidates: ["tasks"]}` are fetched again, and every island that shows them gets the fresh data. |
| `invalidate(keys)` | Fetches again the queries whose key starts with this key (or one of a list): `invalidate("tasks")` reloads `"tasks"`, `"tasks/7"`... |
| `set_query(key value)` | Replaces the data of a query at once, in every island that shows it, without a request: an optimistic update, before `mutate`. |
| `drop_query(key)` | The island stops showing the data of a key: it is no longer told when it changes, and the key is not fetched again for it. For an island that goes from one key to another (a page of a list, a filter): `[drop_query("tasks?page=1") query("tasks?page=2" url Loaded)]`. |
| `watch(key to_message options)` | Follows a value kept by `save`: `to_message(Some(value))` or `to_message(None)` now, then again each time an island of the page, or another tab, saves that key. A state shared by several islands (a cart and its badge). `{storage: :session}` follows the tab's sessionStorage (the other tabs do not share it). |
| `push3d(id impulse)` | Gives a push to a body of the island's `scene3d`: `push3d("ball" [0 5 0])` (an impulse, in N·s: a mass of 1 kg leaves at 5 m/s). |
| `evaluate(code)` | Runs a Rythme program apart: `{ok output errors}`. It stops after a few million calls. |

## Islands: records in the browser

| Function | Effect |
|---|---|
| `browser.save(collection record to_message)` | An effect: keeps a record in a collection of the browser (IndexedDB), with an `id` given by the browser when it has none (1, 2, 3... in each collection); a record with an `id` replaces the one that has it. Optional: `to_message(Ok(record with its id))` or `to_message(Err(message))`. |
| `browser.find(collection id to_message)` | An effect: the record of a collection of the browser that has this id: `to_message(Some(record))` or `to_message(None)`. |
| `browser.all(collection to_message options)` | An effect: the records of a collection of the browser, `to_message(Ok(list))` or `to_message(Err(message))`. Options: `{where: {done: false}}` (the records that have these values), `order_by: :title` or `order_by: [:due :desc]`, `limit: 20`, `offset: 40`. |
| `browser.watch(collection to_message options)` | An effect: like `browser.all`, then again each time the collection changes, in this page or in another tab of the site. One per collection and island: asking again replaces the options. |
| `browser.delete(collection id to_message)` | An effect: deletes the record of this id from a collection of the browser. Optional: `to_message(Ok(true))` when it was there, `Ok(false)` when it was not. |
| `browser.clear(collection to_message)` | An effect: deletes every record of a collection of the browser. Optional: `to_message(Ok(how many there were))`. |

## Islands: 3D

| Function | Effect |
|---|---|
| `scene3d(scene)` | 3D in the view of an island: a `<canvas>` drawn with WebGL 2. `{camera: {position look_at fov} lights: [{type: :directional position intensity shadow}] meshes: [{id geometry: {type: :box size} material: {color roughness metalness} position rotation scale body: {mass restitution friction velocity force}}] background gravity controls: :orbit paused}`. Meshes with a `body` fall, collide and are pushed (`push3d`). `on_frame: F` gives `F({time dt bodies})` before each repaint (or every `every` milliseconds), with the places of the bodies named by `report`; `on_pointer`, `on_key` and `on_collision` give what happens on the canvas. `class`, `id`, `style` and `label` go to the canvas. |

## Models and queries

| Function | Effect |
|---|---|
| `model(table fields options)` | A model: a table and its fields. `model("tasks" {title: :text done: field(:bool {default: false})})`. Options: `{timestamps: false}`, `{id: :uuid}` or `{id: :text}` (the kind of `id`, an integer made by the database without it), `{unique: [[:user :team]]}` and `{index: [[:team :role]]}` (fields unique, or indexed, together). A model is also the query of all its rows. |
| `field(kind options)` | A field with rules: `field(:text {required: true min: 3 max: 120 unique: true email: true one_of: [...] default: "x" index: true})`. Kinds: :text, :int, :float, :bool, :date, :datetime, :time, :json, :uuid, :binary. `column: "e_mail"` keeps it under another column name; `fulltext: true` prepares a text for `:matches`. |
| `belongs_to(table options)` | A relation to a row of another table: `project: belongs_to("projects")` stores `project_id`; `include(q :project)` adds the row. The row must exist (409 otherwise), and `on_delete` says what deleting it does: `:restrict` (the default: refused while rows belong to it), `:cascade`, `:set_null`, or `:ignore` (nothing is checked). |
| `has_many(table field)` | The rows of another table that refer to this one: `tasks: has_many("tasks" :project)`; `include(q :tasks)` adds them. Through a table between the two (many to many): `tags: has_many("tags" {through: "post_tags"})`. |
| `where(query field operator value)` | Keeps the rows where the field has the value (`where(q :done false)`), or compares it: `where(q :price "<" 10)`, `:contains`, `:starts_with`, `:ends_with` (case ignored), `:like` and `:ilike` (`%` any text, `_` one character), `:matches` (every word of the value, as whole words), `:in`, `:not_in`, `:between [10 20]`, `:is_null`, `:not_null`. |
| `where_not(query field operator value)` | Keeps the rows for which the condition is false: `where_not(q :status "closed")`, `where_not(q :price :between [10 20])`. With a list of conditions, the rows that do not meet them all. A row whose field is empty is not kept (as in SQL): add `where_any` with `:is_null` to keep it. |
| `where_any(query conditions)` | Keeps the rows that meet one of the conditions: `where_any(q [[:city "Paris"] [:city "Lyon"]])`. A condition can be a list of conditions that must all hold (`[[:a 1] [:b 2]]`), or the opposite of one (`[:not [:a 1]]`). |
| `search(query fields text)` | The rows where one of the fields contains the text (case ignored). |
| `order_by(query field direction)` | Sorts the rows by a field, :asc (the default) or :desc; several calls sort by several fields. |
| `limit(query n)` | At most n rows. |
| `offset(query n)` | Skips the first n rows. |
| `include(query relation)` | Adds a relation to each row (`belongs_to` or `has_many`), in one more query, not one per row (two for a `has_many` through another table). |
| `pick(query fields)` | Only these fields in the records. |

## db

| Function | Effect |
|---|---|
| `db.all(query)` | The rows of a query, as a list of records. |
| `db.first(query)` | The first row: `Some(record)` or `None`. |
| `db.find(model id)` | The row of this id: `Some(record)` or `None`. |
| `db.count(query)` | The number of rows. |
| `db.exists(query)` | Whether the query has rows. |
| `db.sum(query field)` | The sum of a field: `Some(n)`, or `None` without rows. |
| `db.avg(query field)` | The average of a field: `Some(x)` or `None`. |
| `db.min(query field)` | The smallest value: `Some(x)` or `None`. |
| `db.max(query field)` | The largest value: `Some(x)` or `None`. |
| `db.count_by(query field)` | How many rows for each value of a field, as a Dict. |
| `db.insert(model record)` | Adds a row, checked by the rules of the fields: `Ok(record with its id)` or `Err({status: 422 error fields})` (status 409 when a unique value is already taken). |
| `db.insert_all(model records)` | Adds several rows, all or none: `Ok(records)` or the first `Err`. |
| `db.update(model id changes)` | Changes the fields given of a row: `Ok(record)`, `Err(:not_found)` or `Err({status: 422 ...})` (409 for a unique value already taken). |
| `db.save(model record)` | Inserts a record without id, updates a record with one. |
| `db.upsert(model record options)` | Inserts the record, or changes the row that is already there: the one with its `id`, or with its value of a unique field (`{on: :slug}`) or of fields unique together (`{on: [:user :team]}`). `Ok(record)` or the `Err` of `db.insert`. |
| `db.increment(by)` | In the changes of `db.update` and `db.update_where`: adds a number (1 without one) to what the field holds, in one step of the database: `db.update_where(q {views: db.increment(1)})`. An empty field counts as 0. |
| `db.decrement(by)` | `db.increment` of the opposite: `db.update(accounts id {balance: db.decrement(50)})`. |
| `db.update_where(query changes)` | Changes every row of a query: `Ok(number of rows)`. |
| `db.delete(model id)` | Deletes a row: whether it existed. The rows that belong to it follow their `on_delete`; when one of them holds it back (`:restrict`), `Err({status: 409 error})` and nothing is deleted. |
| `db.delete_where(query)` | Deletes the rows of a query: how many (or `Err({status: 409 error})`, and nothing deleted, when rows of another model hold one back). |
| `db.paginate(query page per_page)` | A page of rows: `{items page per_page total pages}` (20 per page unless given). |
| `db.transaction(function)` | Runs the function in a transaction: kept if it returns anything but `Err(...)`, undone otherwise. When the database reports a conflict with another transaction (a deadlock, a serialization failure), the function runs again, five times in all. |
| `db.sql(sql parameters)` | SQL written by hand (SQLite, PostgreSQL, MySQL, Nuage DB), with `?` for the parameters: `Ok(records)` for a statement that reads, `Ok(number of rows changed)` for one that writes, or `Err(message)`. |
| `db.open(url options)` | Another database, besides the application's own, to read or copy from with `db.on`: `old = db.open("sqlite://old.db")`. Options: `{models: [...]}` makes their tables there, `{branch: "preview"}` and `{token: ...}` are for a Nuage DB server. |
| `db.on(database function)` | Runs the function with another database (opened by `db.open`) in the place of the application's: everything `db` does in it is done there. Its result: `rows = db.on(old fn() = db.all(tasks))`. |
| `db.reset_branch(name)` | On a Nuage DB server: a branch forgets what was written on it and holds again what its parent holds. `Ok(true)`, `Ok(false)` without such a branch, `Err(message)` on another database. |
| `db.delete_branch(name)` | On a Nuage DB server: deletes a branch. `Ok(true)`, `Ok(false)` without such a branch, `Err(message)` on another database. |
| `db.to_sql(query database)` | The SQL that `db.all` sends for a query, and its parameters: `{sql params}`. In the SQL of the database in use, or of the one named (`:sqlite`, `:postgres`, `:mysql`, `:nuage`). |
| `db.validate(model record)` | Checks a record by the rules of the fields, without writing it. |

## Nuage DB, migrations and seeds

| Function | Effect |
|---|---|
| `nuage(app folder)` | Nuage DB as the database: in a folder of the project while you develop (`nuage(app "data")`; `data` when no folder is given), on a Nuage DB server when `NUAGE_URL` and `NUAGE_TOKEN` are set, with the same code. `NUAGE_URL` wins over `DATABASE_URL`, which wins over the folder. |
| `migrations(app migrations)` | Versioned migrations: a list of `migration(...)`, or the folder that holds one per file (`migrations(app "migrations")`). Each runs once, in the order of its version, in a transaction, when the server starts (before the tables of `models` are made or completed) and with `facile db:migrate`; the table `facile_migrations` remembers which ones ran. |
| `migration(version name steps)` | A migration: `migration(2 "index_titles" "CREATE INDEX posts_title ON posts (title)")`. A step is SQL in a text, a model (its table is made or completed), a function that uses `db` (it fails by returning `Err(...)`), a record with a step for each database (`{sqlite: "..." postgres: "..." default: "..."}`; a database without a step skips it), or a list of steps. |
| `seed(app function)` | A function that fills the database with its first rows: run by `facile db:seed` only, never when the server starts (that is `on_start`). |

## kv

| Function | Effect |
|---|---|
| `kv.get(key)` | The value kept under a key: `Some(value)`, or `None` when there is none or it expired. |
| `kv.set(key value options)` | Keeps a value (a text, a number, a list, a record...) under a key. Options: `{ttl: 60}` (it expires after that many seconds), `{if_absent: true}` (only when the key has no value: a lock), `{if_present: true}`, `{keep_ttl: true}`. `true` when the value was written. |
| `kv.delete(key)` | Deletes a key; `true` if it existed. |
| `kv.exists(key)` | Whether a key has a value. |
| `kv.incr(key by options)` | Adds to a counter (1, or `by`) in one step, and gives its new value. `{ttl: 60}` is the expiry of a counter this call creates: `kv.incr("hits:{ip}" 1 {ttl: 60})` counts per minute. |
| `kv.expire(key seconds)` | Makes a key expire after that many seconds; `true` if the key exists. |
| `kv.persist(key)` | Removes the expiry of a key; `true` if the key exists. |
| `kv.ttl(key)` | The seconds a key still lives: `Some(seconds)`, or `None` without an expiry (or without the key). |
| `kv.keys(prefix)` | The keys that start with a prefix (all of them without one), sorted. |
| `kv.clear()` | Deletes every key; how many there were. |
| `kv.remember(key seconds function)` | A cache in one call: the value kept under the key, or the result of the function, kept for that many seconds (`None`: for good). |

## client (in tests)

| Function | Effect |
|---|---|
| `client.get(path options)` | In a test (`facile test`): sends `GET path` to the application of the project, without a port, and gives the response, `{status headers body json}` (`json` is the body read as JSON, or `None`). Options: `{headers: {accept: "text/html"} query: {page: 2}}`. `client.get(app path options)` asks an application built in the test. The cookies a response sets are sent back by the next requests of the test; redirections are not followed. |
| `client.post(path options)` | Sends `POST path`, with one body: `{json: {title: "Milk"}}`, `{form: {email: "ada@example.com"}}`, `{body: "text"}` (or bytes, `{body: [137 80 78 71]}`) or a form with files, `{multipart: {title: "Hello" photo: {filename: "me.png" content_type: "image/png" body: bytes}}}`; also `headers` and `query`. Gives `{status headers body json}`; `res.bytes()` is its body as it came. With an application first, asks that one. |
| `client.put(path options)` | Sends `PUT path`, like `client.post`. |
| `client.patch(path options)` | Sends `PATCH path`, like `client.post`. |
| `client.delete(path options)` | Sends `DELETE path`, like `client.post`. |
| `client.request(method path options)` | Sends a request of any method: `client.request(:head "/")`, `client.request(:options "/api/tasks")`. |
| `client.login(user)` | Logs a user in for the next requests of the test, without the login page: `client.login({email: "ada@example.com"})` makes the user when it does not exist (`name`, `password`, and `admin: true` for an administrator), and gives it. Needs `auth.accounts`. With an application first, logs in to that one. |
| `client.logout()` | Logs out: the next requests of the test come from a visitor. The other cookies are kept. A login kept on the server (`settings(app {session: {store: :kv}})`) is deleted from the store, as the page of logout does. |
| `client.forget()` | Forgets every cookie: the next request comes from a new visitor. |
| `client.cookies()` | The cookies the responses of this test have set, by name: `client.cookies().facile_session`. |

## HTML elements

Each is called `tag()`, `tag(children)`, `tag(attributes)` or `tag(attributes children)`; `h("name" ...)` gives the others.

`div`, `span`, `p`, `a`, `h1`, `h2`, `h3`, `h4`, `h5`, `h6`, `ul`, `ol`, `li`, `nav`, `header`, `footer`, `main`, `section`, `article`, `aside`, `button`, `img`, `form`, `label`, `strong`, `em`, `code`, `pre`, `small`, `br`, `hr`, `textarea`, `video`, `audio`, `canvas`, `iframe`, `figure`, `figcaption`, `blockquote`, `mark`, `dl`, `dt`, `dd`, `details`, `summary`, `svg`, `table`, `thead`, `tbody`, `tr`, `th`, `td`, `kbd`, `abbr`, `cite`, `picture`, `address`, `fieldset`, `legend`, `output`, `progress`, `meter`, `dialog`
