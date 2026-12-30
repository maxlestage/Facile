# Changelog

## Unreleased

### Security

- **The browser side is built again**: `facile.wasm` still carried `serde_json` 1.0.154 and Rythme
  5.5. It now has 1.0.157 and Rythme 5.9, like the rest of 0.8.8. The 3D module, `scene.wasm`, is
  not built again yet.

## 0.8.8 — 2026-12-30

### Added

- **Rythme 5.9**, with what 5.6, 5.7 and 5.8 brought: `rythme build --native` makes machine code of
  a whole program, on Linux, macOS and Windows, and `rythme bench` says how long programs take. An
  application that works gives the same result.

### Security

- **`serde_json` 1.0.157**, which closes three published weaknesses (RUSTSEC-2026-0649, -0650 and
  -0659). The bodies of the requests were never read by the code at fault; a database or a page
  could reach it.

## 0.8.7 — 2026-12-29

### Added

- **Rythme 5.5.** `rythme verify` proves more, with nothing to write: it follows the numbers with
  a decimal point, and finds by itself what a loop keeps true from one turn to the next. An
  application that works gives the same result.

## 0.8.6 — 2026-12-28

### Added

- **Rythme 5.4.** Function calls are faster: code made of small calls takes about a third less time.
  `rythme verify` follows the types with several cases and the functions given to others, and
  proves that a function which goes through a list or a tree ends. An application that works gives
  the same result.

## 0.8.5 — 2026-12-28

### Added

- **Rythme 5.3.** Loops that compute, or that change a list or a dictionary piece by piece, are
  about twice as fast. `rythme profile`
  says where a program spends its time, and `rythme verify` follows texts and Options. An
  application that works gives the same result.

## 0.8.4 — 2026-12-27

### Added

- **Rythme 5.2.** A task can give its values one by one, while it works, through a channel:
  `channel()`, `send`, `receive`, `close` and `for x in channel`. The promises of a function
  (`requires`, `ensures`) may be written on an `async fn` too, and `rythme verify` follows records
  and dictionaries. A response that used a channel is never kept by the cache of purity. An
  application that works gives the same result.

### Fixed

- **`memory://`: a transaction undone takes back its own writes, and nothing else.** It put all the
  tables back as they were when it started: what another page wrote meanwhile was lost. A
  transaction no longer copies the tables either.

## 0.8.3 — 2026-12-27

### Added

- **Rythme 5.1.** `await_for(task seconds)` waits no longer than a given time, `await_first(tasks)`
  takes the first answer, `cancel(task)` stops a task: a page can ask several services at once
  and answer without the slowest. Tasks that wait no longer take the place of those that
  compute. An application that works gives the same result.

## 0.8.2 — 2026-12-27

### Added

- **Rythme 5.0.** A function can say what it needs and what it gives: `requires n > 0`, `ensures
  result >= 0`, `where value >= 0` after a type; a false promise answers 500, as any error.
  `rythme verify` proves some of them. Also new since Rythme 4.0: `break` and `continue`, default
  values (`fn greet(name word = "Hello")`), and changes of a part (`cart.total += 3`). An
  application that works gives the same result.
- **`run` and `ask` start a program in another language** (Python, Go, Shell...) from the
  application's folder. `find_files`, `copy_file`, `move_file`, `read_bytes`, `write_bytes` and
  `current_folder` start from there too.
- **`auth.login(credentials)` and `auth.logout()`** log a user in and out from a handler, for an
  API that answers JSON. The rules are those of the login page: the same count of failures, the
  same two-factor codes, the same cookie, and requests of another site are refused.

### Fixed

- Responses that draw with `random_normal`, `random_choice_weighted` or `train_test_split`, or
  that write with `print_error`, are no longer kept: each request computes them again.
- `highlight` and the code of `markdown` color `for`, `while`, `return`, `async`, `await` and the
  words of Rythme 5.0; the name of a field (`{type: "text"}`) no longer looks like a keyword.
- A client who connected at the very moment the server started could have its connection cut:
  the server opened its port to see if it was free, closed it, then opened it again. It now
  opens it once.

## 0.8.1 — 2026-12-24

### Changed

- **Rythme 4.0.2.** The messages of the language are clearer: a loop used as a value, the
  braces of a regex, `unless`, too many nested calls... `rythme steps` shows the loops turn by
  turn. A program that works gives exactly the same result.

### Fixed

- A test no longer stops with an internal error when a `return` in it gives the result of a
  call to a function of the file.

## 0.8.0 — 2026-12-23

Facile no longer favours any host: `facile deploy` writes what Docker and GitHub Actions
need, and the application says itself what is in front of it.

### Removed

- **`facile deploy` knows two targets, `docker` and `github`.** The one that wrote the files
  of a single host is gone, and `facile new --full` no longer writes them (11 files instead
  of 14). `facile deploy github` writes the Docker files and `.github/workflows/ci.yml`,
  which checks and tests each push and merges the green branches into the default branch: it
  asks for no secret and deploys nothing. The files an application already has are not
  touched.
- **Nothing is detected from the host's environment any more.** A variable set by one host
  used to change, by itself, where the client's address is read and whether the certificates
  of PostgreSQL and Redis are checked. The value of `client_ip` that named that host is
  refused, with the list of those that exist.

### How to migrate

- **Behind a proxy, set `client_ip`**: `settings(app {client_ip: :forwarded})` reads the last
  address of `X-Forwarded-For`, exactly as before. Without it, every visitor has the proxy's
  address and shares one rate limit.
- **A database whose certificate is its own** (self-signed): add `?sslmode=require` to the
  address of PostgreSQL, and `#insecure` or `?insecure=true` to a `rediss://` address. The
  connection is encrypted, the certificate is not checked.
- **HTTPS behind a proxy does not change**: in production cookies are `Secure`, and
  `mw.https()` redirects the requests that come with `X-Forwarded-Proto: http`.
- **An older `.github/workflows/ci.yml`** ends by starting a deployment workflow. To get the
  one that only tests and merges, delete it and run `facile deploy github`.

### Added

- **`pwa()` takes `shortcuts`, `screenshots` and `dir`**: the pages a long press on the icon
  opens, the pictures a phone and a computer show before installing, the direction of the
  text. A missing name, address or size is said when the application loads.
- The service worker asks the server for the files it saves at installation, not the copy the
  browser may have kept from the version before.
- `pwa`: an icon of 180x180 among `icons` is the one of the home screen of an iPhone, which
  rounds the corners itself. Without it, the largest PNG is taken, as before.

### Fixed

- HTTP/3: when the server stops, each client is told at once that the connection ends. The
  message could stay unsent long enough for the connection to be forgotten first; the client
  then saw a connection cut short.

### Website

- The site brings its own fonts (Bricolage Grotesque, IBM Plex Sans, JetBrains Mono). It
  asked for fonts it did not provide: each device drew the pages with whatever it had.
- New icons, in full colour, with one of its own for the home screen of an iPhone.
- The site of Facile installs as an application, in French and in English, and the pages
  already read open without a network. Its footer is complete on every page: the links of
  the site, how to install it, the author's other projects, the legal pages.
- The newsletter's form is gone: a static site has nothing to receive it.

### Changed

- The name of the image `facile deploy docker` prints is in lowercase, as Docker asks
  (`facile new Shop` printed a `docker build` that Docker refuses).
- `facile deploy docker` prints a `docker run` line with a volume when the application keeps
  data, and reminds of `APP_KEY`. The guide *Deploying* explains Docker on any host, a server
  with the `facile` program and systemd, a proxy in front, and GitHub Actions for the tests.

## 0.7.0 — 2026-12-23

New license: Facile is now proprietary, © 2026 Maxime Nathan Lestage, all rights reserved.
Using the official versions stays free, and your applications stay yours; copying, modifying
or redistributing Facile needs a written permission ([LICENSE](LICENSE)). Copies published
before under the MIT license keep it.

On Rythme 4.0: a name can get a new value (`total = total + x`, `total += x`, also `-=`,
`*=`, `/=`), `while condition do ... end` repeats, `return value` leaves a function early,
and a loop whose body follows `do` on the same line needs no `end`
(`for user in users do print(user.name)`). Values still never change in place
(`xs = push(xs 4)`), and a function cannot change a name defined outside of it (`E011`):
a handler gives a new value back, so the cache of purity keeps working as before. The
applications written for Rythme 3.x run unchanged, except where a block gave a value to
a name the function around it already had: it now changes that name (see the changelog
of Rythme 4.0). `facile check` reads the new forms, and `facile doctor` names the
version of Rythme.

On Rythme 3.0.1: an `if` may do something without an `else`, on several lines it is
closed by `end` (`if kv.set(...) then`, its lines, `end`), and `+` joins a text and a
number (`"price: " + 12`).

Since Rythme 3.0: one way to write each thing. A function without a name is always
`fn(x) = ...` (or `fn(x)`, its lines, then `end`), given inside the parentheses of the
call: `xs.map(fn(t) = t.title)`, `db.transaction(fn() ... end)`; a call always has
parentheses (`print("hi")`, only `await task` stays without); a value goes in a text as
`"{x}"`; `if not` says what `unless` said. The blocks `do |x| ... end` and `{ |x| ... }`,
`unless`, `#{x}` and calls without parentheses are refused (`E028`, which says what to
write). `facile fix` applies the safe fixes that `facile check` finds, in every file of
the application, and rewrites the code written before. The templates of `facile new`,
the generators, the applications of the tests, the site and the documentation are
written that way.

## 0.6.0 — 2026-12-13

On Rythme 2.2: a space separates values. In a list, the arguments of a call, a record
or a pattern, a `[`, a `(`, a `-` or a `..` after a space starts the next value, so
`page({title: "Home"} [h1("Hello")])` gives `page` its two arguments, `[x -1 0]` is
three numbers and `db.sql("... WHERE id = ?" [id])` needs no comma; `xs[0]`, `f(x)` and
`x - 1` stay one value. The warning of `facile check` about a list read as an index is
gone, since the language now reads it right; an index written with a space outside
brackets (`x = xs [0]`) gets Rythme's own warning, `W012`, which `rythme fix` corrects.
Values are shown without any comma (`[1 -2]`, `[[1] [2]]`), and `rythme fmt` removes
every comma between values: the applications of the tests, the site and the
documentation are written that way. The browser side of the islands is built again on
Rythme 2.2, and the site's playground examples lose their commas.

## 0.5.0 — 2026-12-13

On Rythme 2.1: the `for` loop, values shown without commas, a faster interpreter.
`for x in xs do ... end` goes through a list for its effects, in handlers, tests and
islands, and `facile check` reads it like any other code; `for` is now a keyword. Values
are shown the way they are written in code, `[1 2 3]` and `{a: 1 b: [1 2]}`: in `print`,
in a text that holds a list or a record, in the errors and in the notes of a failed test,
so a test that compares such a text may need its commas removed. The browser side of the
islands is built again on Rythme 2.1 (it still ran the Rythme of before 2.0), and the
example of the site's playground written with Ruby names is now a `for` loop.

## 0.4.0 — 2026-12-13

On Rythme 2.0: one name for each function. The Ruby and REBOL names (`puts`, `upcase`,
`probe`, `write`...) and the duplicate functions (`has`, `rest`, `sort_desc`...) are gone from
applications too; each one gives an error that names its replacement, and `rythme fix app.ry`
rewrites them. Facile's own functions (`db.count_by`...) do not change.

## 0.3.0 — 2026-12-12

A simpler start. `facile new` writes a small application that reads in ten
seconds, and everything else is one command away; nothing was removed, and
an application made before works as it did.

### Changed

- **`facile new NAME` writes four files**: `app.ry` (a home page, a page
  whose path takes a parameter, `/hello/:name`, and the shield), its tests in
  `tests/app_test.ry`, a `README.md` of four commands (`dev`, `test`, `add`,
  `deploy`) and a `.gitignore`. With `--lang fr`, its comments and its texts
  are in French; without `--lang`, in English, whatever the locale.
- **`facile new NAME --full` writes the application `facile new` used to
  write** (14 files): a page, a model and its REST API, an island,
  `public/style.css`, a health check, tests, the `Dockerfile` and the other
  files of a deployment, `.env.example`, `.dockerignore` and the GitHub
  workflows.
  `--minimal` is now the default, and still accepted.
- **`facile help` shows six commands**, one line each (`new`, `dev`, `test`,
  `check`, `add`, `deploy`); `facile help all` gives the whole list it gave
  before, `facile help make` the generators, `facile help deploy` the
  deployments. An unknown command shows the short list.
- **The first model gives the application its database**: `facile make:model`,
  `make:api` and `make:auth` add `nuage("data")` to an application that names
  no database (`nuage(...)` or `database(...)`), so its data is kept in
  `data/` instead of in memory.

### Added

- **`facile add KIND ...`**, the same as `facile make:KIND ...`: `facile add
  page about`, `facile add api Post title:string`, `facile add auth`...
- **`facile make:island NAME`** (`facile add island counter`): a component in
  `client/counter.ry`, shown on a page of its own at `/counter`, with a test.
- **`facile deploy docker`, `facile deploy github`** (or `facile
  make:deploy ...`): writes the files of a deployment that are not there
  yet, and prints what to run next. `docker`: `Dockerfile`,
  `.dockerignore`, `.env.example`; `github`: the same with the CI that
  tests and merges. A file that exists is kept.
- **The documentation starts in one screen**: the README and the guide
  *Getting started* go from installing Rythme to `facile deploy` in
  six steps; the tour of everything Facile does follows.

## 0.2.0 — 2026-11-29

Facile now does what Paquets, the Rust framework of the same family, does:
HTTPS, HTTP/2 and HTTP/3 in the server, WebSockets, Server-Sent Events and
bodies made over time, file uploads and large files sent from the disk,
seven databases with foreign keys, versioned migrations and a key-value
store, sessions kept in a cookie or on the server, accounts and an admin
panel, the whole security shield of Paquets, health checks, metrics and
API documentation, installable applications, islands that share their
data, keep records in the browser, change screens without loading a page
and draw in 3D, templates in files, and a command line with generators,
tests written in Rythme and a doctor. Applications are still written in
Rythme from end to end, and a server that uses none of it answers its
requests exactly as before.

### Changed

What an application written for 0.1 must know.

**Requests, responses and the server**

- **The client's address is the connection's.** `req.ip()` and the rate
  limits used to read the first address of `X-Forwarded-For`, which any
  client can write. They now use the address of the connection, unless the
  application names its proxy: `settings(app {client_ip: :forwarded})`
  (the last address of `X-Forwarded-For`, the one the proxy added),
  `:cloudflare`, `:fly`, or a header's name (`"x-real-ip"`). **Behind a
  proxy, set `client_ip`**, or every visitor has the proxy's address.
- **The server stops within 10 seconds of `SIGTERM`**: the responses being
  written are finished and the streams of events ended; a client that does
  not read, or a handler still running then, no longer keeps the server
  from stopping (it waited for a handler without limit).
- **What stops the loading or the start.** Two routes for one method and
  one path stop the loading: `facile check`, `dev` and `serve` say `two
  routes answer GET /users/:name: one is written at app.ry:6, the other at
  app.ry:8` (the names of the parameters and a trailing slash do not count;
  the routes of `resource`, `mount`, `auth.accounts` and `admin_panel`
  count); the second route used to be accepted, and never answered. An
  `on_start` that returns `Err(...)` stops the start, with what the error
  holds and a status other than 0, as an error in it did (it was ignored).
  A port another program, or another server, listens on is refused (`the
  port 3000 is already in use`, before the database is touched); the
  workers of one server still share the port, and a second `facile serve`
  on it used to start and take half of the requests.
- **One language for Facile's own texts.** Without `lang` and without a
  locale in the environment, the default 404 and 500 pages are in English,
  like the pages of the accounts: `settings(app {lang})`, then `--lang`,
  then `LC_ALL`, `LC_MESSAGES`, `LANG`, `LANGUAGE`, then English. They were
  in French whatever the language.
- **`OPTIONS` and `HEAD`**: an `OPTIONS` request on a known path without a
  route of its own is answered `204` with `Allow`; a route that answers
  `HEAD` itself no longer takes, nor leaves, the kept response of the `GET`
  route.
- **`/files` matches `/files/*path`**, with an empty `path`, as `/files/`
  did.
- **Bodies**: `req.form()` reads the fields of a `multipart/form-data` form
  too (it gave a record made of the raw body). A response record written by
  hand whose `body` is a list of whole numbers from 0 to 255 sends those
  bytes (it sent the list as text); in tests, `{body: [1 2 3]}` sends three
  bytes (it sent the text `[1, 2, 3]`). A file sent through a middleware
  written in Rythme keeps its bytes (`send_file` of an image behind
  `fn(req next)` used to arrive changed).
- **Static files and `send_file`**: they carry `Accept-Ranges: bytes` and
  `Last-Modified`, and `send_file` an `ETag` (its size and its date); a
  request with `Range` gets `206` and a part (it got the whole file, `200`),
  and `If-Modified-Since` gets `304`. In production, a file of `assets` over
  1 MiB (over 8 MiB for a text) is no longer read at startup, nor
  compressed: it is read from the disk at each request.
- **Hidden files of a served folder are no longer served**: a file or a
  folder whose name starts with a dot (`/static/.env`, `/static/.git/config`)
  answers `404`. `.well-known/`, right in the folder, is still served.
- **Brotli**: `mw.compress()` (and so `mw.shield()`) and the static files in
  production send Brotli to the browsers that accept it (every current
  one): they got gzip. A client that only names `gzip` still gets gzip.
- **Cookies are `Secure` whenever the server speaks HTTPS itself**, in
  development too, and `mw.https()` never redirects a request that came
  over the server's own HTTPS, whatever its headers say.
- **One Content-Security-Policy per response**: a response that carries
  its own keeps it in place of the middlewares' (both were sent before).
- **Pages: a setting `page` does not know is a mistake**, said with the
  nearest one (`` `twiter` is not a setting of `page`: did you mean
  `twitter`? ``): written in the call (`page({twiter: ...} ...)`), it stops
  the loading, so `facile check` says it with its place; made by the code,
  the page answers `500` with that message. It used to be ignored without a
  word.
- **A page under the service worker of `pwa` no longer preloads the
  runtime of the islands** (`<link rel="modulepreload">`, the 3D module
  too): the worker gives it from its cache, and Chromium warned that it
  could not use a preload made before the worker took the page.
- **A folder `templates/` next to `app.ry` is read when the application
  loads**: its text files are compiled as templates, and one that is not
  valid in Jinja's language stops the loading with its file and its line.
  An application that keeps other files there moves them, or makes them
  valid templates.
- `facile routes` lists a route of `on_sse` as `SSE`.

**Middlewares and security**

- **A middleware written in Rythme and added to the whole application (or
  to a group) now runs for static files, `404` and `405`** too. One that
  refuses visitors (`middleware(app auth.login_required)`) now refuses them
  the files of `assets` as well; Facile's own files (`/_facile/...`) stay
  open. Give the middleware to the routes it is for, or let the files
  through by their path, if they must stay public.
- **The middlewares of `mount` guard the prefix and what is below it**
  (`/admin`, `/admin/...`), no longer every path that starts with the same
  letters (`/administrators`). Mounted security headers
  (`mw.security_headers` in a group or on a route) are now the whole set,
  like those of the application.
- **The firewall reads the headers in every preset** (and in `mw.waf()`):
  an attack in a `User-Agent` or a `Referer` (`${jndi:...}`) is refused
  with `403` by the default shield and by `{preset: :api}`, as the strict
  one already did. `Authorization`, `Cookie` and `X-Api-Key` are not read.
  `mw.waf({headers: false})` reads the path and the query only.
- **Rate limits are counted by all the workers together**: each worker
  used to count its own window, so the real limit was the one written times
  the number of workers.
- **`Permissions-Policy` no longer names `interest-cohort`**, which Chrome
  no longer knows and reported on every page:
  `camera=(), microphone=(), geolocation=()`.
- The message of an unknown option of `mw.shield`, and of a wrong argument
  of `mw.rate_limit`, name the new options.

**Databases**

- **A `belongs_to` is a foreign key that is kept true**, the same way on
  every database. A row written with a reference to a row that does not
  exist gets `Err({status: 409 ...})` (with the field in `fields`), and
  deleting a row that others refer to gives `Err({status: 409 ...})` and
  deletes nothing (`:restrict`, the default of `on_delete`: `db.delete`
  gave `true`). Existing applications keep loading; one that relied on
  unchecked references gives them `{on_delete: :ignore}`.
- **A `unique` value already taken is a `409`** (it was `422`): `resource`
  answers it, and `db.insert` and `db.update` give `Err({status: 409 ...})`.
- **A new field the rows cannot fill stops the start.** A field that is
  `required` and has no `default`, added to a model whose table has rows,
  used to be added empty; the application now refuses to start, before
  anything changes, and says what to write: a `default`, an optional
  field, or a migration that has the model as a step and fills the field.
- **`db.sql` gives the number of rows a statement that writes changed**
  (`Ok(3)` for an `UPDATE`, where it gave `Ok([])`); a statement that
  reads, or has `RETURNING`, still gives its rows.
- **`resource`**: `PUT` gives a field the body leaves out its `default` (it
  was emptied); `?limit=` and `?offset=` that are not whole numbers, zero or
  more, answer `400` instead of being guessed.
- **`:like` takes a pattern** (`:like "%milk%"`): it used to be another
  name of `:contains`.
- **`order_by` gives the same list on every database.** On PostgreSQL and
  Nuage DB the rows whose field is empty come first (they came last), and
  PostgreSQL sorts texts byte by byte (`COLLATE "C"`: they followed the
  collation of the database), as SQLite, MySQL, Redis and the database in
  memory already did. On SQLite, `:contains`, `:starts_with`, `:ends_with`,
  `:ilike` and `search` ignore the case of accented letters too (`É` finds
  `é`), as the other databases do.
- **`db.transaction` runs again on conflicts**, so its function may run
  more than once (see Databases).

**Accounts, names and the command line**

- **The instances of an application count failed logins together.** The
  counters of `auth.accounts` (logins, reset links, two-factor codes) live
  in the key-value store of the database (a Nuage DB server's, Redis, or
  the table `facile_kv`), under `facile:throttle:<digest>`, each ending
  with its window: several servers behind a load balancer refuse the sixth
  try together. With `memory://` they stay in the memory of the server,
  shared by its workers. A login without a failure before it costs one read
  of the store.
- **The account page of `auth.accounts` has a second button**, **Log out of
  every device**, below **Log out**.
- **New names of Facile.** `auth` is a name of Facile, like `mw` and `db`:
  an application that defined its own `auth` at the top of a file must
  rename it. `ip(req)`, `body(req)`, `cookie(req name)`, `location`,
  `browser`, `template`, `binary`, `stream`, `sse`, `on_sse` and
  `hmac_sha256` are new functions and names: a function of the application
  with one of these names hides Facile's (`facile check` says so, `W003`).
- **`facile new` writes another application**: its data is kept with Nuage
  DB in the folder `data/`, it has a model in `models/`, a health check,
  the built-in theme, tests, workflows that merge and deploy, a
  `Dockerfile` that does not run as root, and it is written in English all
  through (see The command line). **The name given to it is checked**:
  ASCII letters, digits, `-` and `_`, starting with a letter (`My App` and
  `2fast` are refused, before anything is written).
- **`facile check` warns about a list read as an index**: inside brackets,
  a list of one element right after a value (`page({title: "Home"}
  [h1("Hello")])`) is an index of that value, and the page would fail when
  asked for; the warning says where, and what to write (a comma, or the
  element without its list).
- **`client.logout()`**, in tests, deletes a login kept on the server
  (`{session: {store: :kv}}`) from the store, as the page of logout does.

### Fixed

- **`mw.cors`: a preflight request is told its origin once.** The answer
  to a preflight carried `Access-Control-Allow-Origin` (and `Vary`, and
  `Access-Control-Allow-Credentials`) twice, which browsers refuse: a page
  of another site could not send a `PUT`, a `DELETE` or a JSON `POST` to an
  API that allowed it.
- **`facile check` says nothing about a new application.** The `fn
  update` of a component no longer gets `W003` (`update` hides the built-in
  function), and `req.ip()`, `req.body()` and `req.cookie(name)` no longer
  get `W005`, in a text either (`"Hello {req.ip()}"`). A name that is really
  unknown after a dot is still told. The browser, which runs the same
  checker on each component, no longer writes that `W003` in its console
  for every island.
- **`facile dev` stopped by `SIGTERM`, `SIGHUP` or `Ctrl-C` stops the server
  it started**, which also stops by itself when `facile dev` is killed: no
  server is left holding the port.
- **The documentation gives the measured sizes of the WebAssembly
  modules**: about 1.5 MB for the islands' with Brotli, which browsers get
  (1.8 MB with gzip, 5.3 MB before compression), not 1 MB; about 0.6 MB for
  the 3D (0.7 MB with gzip). The rule of the comma in a list of one element
  is said as Rythme reads it (see In step with Rythme).
- Errors of PostgreSQL now carry what the server said (`db error: ERROR:
  deadlock detected`), and `db.find` in memory no longer reads every row.

### HTTPS, HTTP/2 and HTTP/3

- **`settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem"}})`**, or
  the variables `TLS_CERT` and `TLS_KEY` (which win): the server speaks
  HTTPS itself, with TLS 1.2 and 1.3 (rustls, driven by the engine's own
  event loop: no thread, no runtime of its own). HTTP/1.1 and WebSocket
  (`wss://`) travel through it unchanged. The startup line says
  `https://localhost:443 · HTTP/2`. A certificate or a key that cannot be
  used (a missing file, the two files swapped, a key that is not the
  certificate's) stops the server before it listens, and says what to give.
  `SIGHUP` reads the files again after a renewal, without closing a
  connection.
- **HTTP/2** for the clients that ask for it during the handshake (ALPN),
  HTTP/1.1 for the others, on the same port: streams multiplexed on one
  connection, HPACK (the security headers of the shield cost one byte each
  after the first response), flow control both ways. A handler sees the same
  request as in HTTP/1.1, so routes, middlewares, the cache of pure
  responses, compression and metrics work unchanged. `{http2: false}` keeps
  to HTTP/1.1.
- **The limits a server needs**, with nothing to set: 100 streams per
  connection, 16 KiB of header fields (`431`), bodies within `body_limit`
  (`413`) and within one budget per connection, requests that wait while a
  client does not read its responses, a request that does not arrive in 30
  seconds given up alone, and a count of the frames that only cost the
  server something (requests opened and given up at once, floods of `PING`,
  `SETTINGS`, empty and `CONTINUATION` frames): past it, the client gets
  `ENHANCE_YOUR_CALM` and the connection ends. When the server stops, each
  client is told which requests were handled (`GOAWAY`), the responses being
  sent are finished, and TLS says goodbye.
- **HTTP/3**, for a `facile` built with `--features http3`:
  `{tls: {... http3: true}}` also serves HTTP/3, over QUIC, on the UDP port
  of the same number, and the responses of the TCP port tell browsers so
  (`Alt-Svc`). QUIC is quinn-proto's (quinn's protocol as a state machine,
  without a runtime), driven by each worker's event loop with a UDP socket
  of its own; HTTP/3 and QPACK (without its dynamic table) are written for
  the engine. The same request for the handlers, the same limits as HTTP/2,
  an address to prove when a worker holds many connections, no 0-RTT. A
  `facile` built without it says how to get it.
- **`{tls: {... redirect: 80}}`** opens a plain port that sends every
  request to HTTPS (`308`); with `{challenges: "/var/www/acme"}` it also
  serves the files certbot writes to get a certificate (`--webroot`).
- **`facile doctor` reads the certificate as the server would**: with
  `settings(app {tls: ...})` or `TLS_CERT` and `TLS_KEY`, it says whether
  the certificate and its key go together, or what is wrong, in the
  server's own words; whether this `facile` speaks the HTTP/3 the
  application asks for; whether the port of `redirect` is free and the
  folder of `challenges` exists. A port below 1024 that the user may not
  open is said so, no longer "taken".
- Tested against real clients: a TLS client that checks the certificate
  (HTTP/1.1, pipelining, WebSocket), `curl --http2` (60 streams at once,
  bodies of several MiB both ways), an HTTP/2 client that writes its frames
  by hand for what a well-behaved client never sends, quinn and h3 (an
  HTTP/3 client that is not ours) and streams written by hand, and Chromium
  (`tests/browser/https.cjs`: the page and its requests in HTTP/2 or, with
  `h3`, over QUIC, its WebSocket in `wss://`).

### WebSocket

- **`on_ws(app "/chat/:name" chat)`** declares a WebSocket route. Its
  handler is a function of one event, `{type id req rooms text binary data
  code reason json}` where `type` is `:open`, `:message` or `:close`, and it
  returns the list of what to do: `ws.send(message)` (a text as it is, any
  other value as JSON), `ws.send_json`, `ws.send_binary(bytes)`,
  `ws.join(room)`, `ws.leave(room)`, `ws.broadcast(room message)`
  (`{except: event.id}` for all the others, `{binary: true}`) and
  `ws.close(code reason)`. `event.json()` reads a message as JSON, and
  `event.req` is the request of the handshake at every event: parameters,
  headers, cookies, `event.req.session()`, `event.req.user()`. An echo
  server is three lines, a chat room six.
- **Rooms shared by the workers**: a socket lives on the worker that
  accepted it, a broadcast reaches the sockets of every worker, and all the
  sockets of a room get its messages in the same order.
  `ws.publish(room message)` sends from any handler (an ordinary route after
  a `POST`, `on_start`) and returns how many sockets are in the room;
  `ws.count(room)` counts them.
- **The protocol in the engine** (RFC 6455, no new dependency): the
  handshake, messages in several frames, pings answered, closes with their
  codes (`1002`, `1007`, `1009`, `1011`...), and a clean close (`1001`) of
  every socket when the server stops. A plain request on a WebSocket route
  gets `426`; `facile routes` shows these routes as `WS`.
- **Safe by default**: the handshake goes through the shield (firewall,
  robots, rate limit, bans) and the middlewares, those of a group (`mount`)
  and those of the route (`{middlewares: [auth.login_required]}`); only the
  pages of the application's own address may open a socket (`{origins:
  ["https://shop.example.com" :same]}`, `{origins: :any}`). Limits, as
  options of `on_ws`: `max_message` (1 MiB), `idle` (a socket silent for 90
  seconds is closed), `ping` (a silent socket is pinged every 30 seconds:
  a proxy then keeps it open), `max_connections` (10,000), `protocols`.
  A client that does not read is not read, and is closed once 4 MiB of a
  room's messages wait for it.
- **Islands live on a socket**: the effects `ws_open(url to_message)`,
  `ws_send(message)` and `ws_close()`. Events arrive in `update` as
  `{type text code reason}`; a connection that drops is opened again,
  waiting longer each time (1 s, 2 s, 4 s... up to 30 s). The policy of the
  shield (`connect-src 'self'`) lets a page open sockets to its own site;
  `with_csp(page "connect-src wss://other.example.com")` allows another.
- A handler of a socket is tested like a function, and `client` sees a
  handshake that is refused. A browser test, `tests/browser/chat.cjs`: two
  pages chatting in Chromium.

### Routes, requests and settings

- **Every method has its shortcut**: `on_head`, `on_options` and `on_any`
  next to `on_get`...
- **Middlewares for one route**: a last argument on `route` and on every
  `on_*`, a list of functions `fn(req next)` and of middlewares of `mw`:
  `on_get(app "/stats" stats [only_admins])`,
  `on_post(app "/api/orders" create [mw.bearer(token) mw.rate_limit(30)])`.
  Those of `mw` run before the cache, for the route found for the request.
  `mount` does the same for a group.
- **Settings**: `settings(app {port: 8080})` (after `--port` and `PORT`),
  `{quiet: true}` (no startup line, no request log), `{client_ip: ...}`,
  and those of the sections below (`theme`, `secret`, `session_ttl`,
  `tls`). The settings Facile reads are checked when they are written. A
  **`.env` file** next to `app.ry` is read by the commands that load the
  application (`KEY=value`, comments, `export`, quotes); the environment
  wins over it, and `facile dev` reloads when it changes.
- **Responses**: the documentation lists every kind of response, the five
  redirections, and how a cookie is deleted.
- **`resource`** sends the number of rows in `X-Total-Count` on its lists.
- **`on_error(app fn(req status message))` sees every error response**:
  the 404 and 405 of Facile, the 413 of a body too large (over HTTP/1.1,
  HTTP/2 and HTTP/3), `None`, `Err(...)`, `problem(...)`, the 400 of
  `req.json()?`, the errors of `resource`, and a handler that fails (500),
  with the request, the status and the message. What it returns is sent (a
  `200` takes the status of the error), with the headers of the error
  (`Allow`...): one place for an application's own error format, or its
  error pages. `on_error(app fn(req message))` is still called for the
  failures of handlers only, as before; another number of arguments is
  refused when the application loads.
- **The cache of pure responses** never keeps what reads or writes the
  session, reads the user or the key-value store, publishes to a room of
  sockets or of events or counts it (`ws.publish`, `ws.count`,
  `sse.publish`, `sse.count`), or reads a file or a web address with
  `read`; the health check and the pages of the admin panel are never kept
  either; a page made from a template is kept only when its values were.

### Bodies, files and streams

- **`req.bytes()`**: the body as it came, whatever it holds, as a list of
  bytes (whole numbers from 0 to 255, what `bytes("text")` gives and
  `ws.send_binary` takes); `req.body()` stays the text. **`binary(bytes
  type)`** sends bytes back as they are: a list, a file of a form, or the
  Base64 text a `:binary` field holds. They pass through the middlewares
  unchanged.
- **File uploads**: `req.multipart(options)` reads a form sent with
  `enctype="multipart/form-data"`: `Ok({fields files})`, each file
  `{name filename content_type size}` with `file.save("uploads/x.png")`,
  `file.bytes()` and `file.body()`. `415` when the request is not such a
  form, `400` when it cannot be read, `413` past a limit: `{max_file
  max_files max_parts max_field}`, under the body limit. A `:binary` field
  takes the file itself: `db.insert(photos {image: file})`.
- **Large files and ranges**: a file of `assets` or of `send_file` over 1
  MiB (8 MiB for a text, kept compressed) is no longer held in memory: the
  engine reads it from the disk in pieces of 256 kB as the client takes them
  (the socket, the windows of HTTP/2 and HTTP/3), on every protocol. Files
  answer `Range` (one range: `206`, `416`, `Accept-Ranges: bytes`,
  `If-Range`) and carry their `Last-Modified`; `If-Modified-Since` gets
  `304`. A file compressed beforehand beside it (`app.js.br`, `app.js.gz`)
  is sent in its place, large files included.
- **`send_file(req.params.path {root: "uploads"})`** keeps a path that comes
  from the request inside a folder (`404` for `..` and hidden files);
  `send_file(path {download: "invoice.pdf"})` asks the browser to save it.
- **Streaming responses and Server-Sent Events**: `on_sse(app path handler
  {keep_alive retry max_connections middlewares})` keeps a connection open;
  its handler returns `[sse.join(room) sse.send(event)]`, and
  `sse.publish(room event)`, from any handler of any worker, reaches every
  client of the room (`sse.count(room)`). Events are texts or `{event data id
  retry comment}`. `sse.stream(state step {every})` and `stream(state step
  {every content_type})` make a body step by step with a function of the
  application, called when the client has taken what came before. A client
  that leaves frees its place; one that does not read is given up past 4
  MiB; keep-alive comments every 15 s. Chunked over HTTP/1.1, frames over
  HTTP/2 and HTTP/3. Islands listen with `sse_open` (see Islands).

### Middlewares and security

- **`mw.shield(options)`**: `{preset: :strict}` (HTTPS, automatic bans,
  150 requests a minute, bodies of 1 MiB that are JSON or forms, the
  firewall on the headers too, stricter headers, `SameSite=Strict` cookies)
  and `{preset: :api}` (no CSRF, JSON only, a policy that allows nothing,
  `no-store`); `{without: [:block_bots]}`, `{rate_limit: 600}` (or
  `{rate_limit: {per_second: 20 burst: 100}}`, as Paquets counts; also for
  `mw.rate_limit`), `{body_limit: 1000000}`, `{csp: "..."}`, `{log: true}`
  for a line per refused request (protection, request, status, client
  address), `{csrf: {trusted_origins: ["https://app.example.com"] exempt:
  ["/auth/callback"]}}` (a front end on another origin allowed to write,
  paths that are not checked; `mw.csrf` takes the same record),
  `{error_format: :problem}` (refusals as `application/problem+json` with a
  `code` and the `request_id`; also `:text` and `:empty`; `{"error": ...}`
  stays the default), `{on_event: fn(event)}` (called with each refusal:
  `{guard code status enforced ip method path request_id}`), and `{monitor:
  true}` or `{monitor: [:waf]}` (count and report, refuse nothing).
  `mw.shield()` without options is unchanged.
- **New middlewares**: `mw.ip_filter({allow: [...] deny: [...]})` (addresses
  and CIDR networks, `:private`), `mw.host_filter(["example.com"
  "*.example.com"])`, `mw.api_key(keys {header query})` (constant time),
  `mw.maintenance()` (`503` with `Retry-After` while `MAINTENANCE` is set,
  but for the addresses and paths you name), `mw.etag()` (`ETag` and `304`
  for the responses of the handlers), `mw.signature(secret {provider:
  :github})` (HMAC-SHA256 of the body of a webhook, in constant time, with a
  timestamp tolerance; `:stripe`, `:slack`, `:shopify`, or your own header),
  and `hmac_sha256(secret text)` to sign what you send.
- **The middlewares of the application see every request**: one written in
  Rythme and added with `middleware(app m)` also runs for the static files
  of `assets` and for the paths without a route (`404`, `405`): a gate of
  your own guards the files too. For a file, `next(req)` gives its status
  and headers; returned as it is, the file is sent. The middlewares of a
  group (`mount`) see what is below its prefix. An application without
  such a middleware serves its files exactly as before.
- **Compression**: `mw.compress()` sends Brotli or gzip, as the browser
  prefers them (the qualities of `Accept-Encoding`, Brotli when they are
  equal); the static files of `assets` too, Brotli made once in
  production. `mw.decompress({max})` reads request bodies sent with
  `Content-Encoding: gzip`, `deflate` or `br`, never more than the body
  limit once decompressed (`413`), `400` for a body that is not what it
  says, `415` for another coding. The `brotli` crate (pure Rust) is a new
  dependency.
- **Time and concurrency limits**: `mw.timeout(seconds)` answers `503` to a
  request that takes longer: its handler is stopped at its next call to the
  database, the key-value store or the request, a computation that runs
  away by a budget of calls, and a late answer is replaced; a function of
  Rythme that waits (`sleep`, `http_get`) and tasks on other cores are not
  interrupted. `mw.concurrency(n)`: at most `n` requests in progress at
  once on every worker, the others get `503` with `Retry-After: 1`. For a
  route, a group or the whole application.
- **`mw.idempotency(options)`**: a `POST` or `PATCH` carrying an
  `Idempotency-Key` header runs once; sent again it gets the first answer,
  marked `Idempotent-Replayed: true`, for 24 hours (`{ttl: seconds}`). The
  same key with another request: `422`; while the first one runs: `409`.
  Kept in memory within bounds, shared by the workers; `{store: :kv}` keeps
  the answers in the key-value store of the application, so that the
  servers that share its database share them.
- **The Content-Security-Policy of a page**: a page that writes code itself
  (the speculation rules, the registration of the service worker, a
  `<script>` in `head: [...]`) is sent with a policy that allows exactly
  that code, by its SHA-256 hash, for that response only; the other
  responses keep the policy written once.
  `with_csp(res "font-src https://fonts.example.com")` adds sources for one
  response. **Static HTML files** of a served folder get a policy that
  allows the scripts they write themselves, by hash.

### Databases

- **MySQL and MariaDB**: `DATABASE_URL=mysql://user:password@host/base` (or
  `mariadb://`), with `?sslmode=require` for TLS. Models, added columns,
  validation, `unique`, relations, aggregates, pages, transactions with
  savepoints, `db.sql` and `resource` work as on PostgreSQL. Tables are
  made in `utf8mb4_bin`; a `:text` field that is `unique` or `index` is a
  `VARCHAR` of its `max` (255 without one). A connection the server closed
  is opened again at the next request.
- **Redis**: `redis://host:6379/0` (`rediss://` for TLS, `?prefix=name` to
  share a server). Each row is a JSON object in a hash, unique fields have
  their own hash, each write is one script that checks what it relies on.
  A row is read alone by its id; other queries are run on the rows of the
  table, as `memory://` does.
- **MongoDB**: `mongodb://host/base`, in a `facile` built with
  `--features mongodb` (without it, the URL stops the server with the
  command to install it). A collection per model, filters, sorting,
  `limit` and `offset` translated to MongoDB.
- **The in-memory database kept in a file**: `memory://data/app.facile`
  keeps the tables in memory, shared by the workers, and writes each
  change to the file, read back at startup. A line cut short by a crash is
  dropped; the file is written whole again by a rename, never half.
  `memory://` alone is as before. `MEMORY_ENCRYPTION_KEY` encrypts the file (AES-256-GCM, keys
  derived with HKDF-SHA256, Argon2id for a passphrase): it does not open
  without its key.
- **Nuage DB**: `app("Blog") |> nuage("data")` keeps the database in the
  folder `data/` of the project while you develop (Nuage DB's engine, inside
  `facile`: nothing to install), and on a Nuage DB server in production when
  `NUAGE_URL` and `NUAGE_TOKEN` are set, with the same code. `NUAGE_URL`
  (a server's address, or a folder) wins over `DATABASE_URL`, which wins
  over the folder; `NUAGE_BRANCH` runs the application on a branch of the
  database, made if it is missing (previews). Models, added columns,
  validation, `unique`, relations, aggregates, pages, transactions,
  `resource` and `db.sql` work on it. The token is never part of an address
  nor of a message. The engine is the default feature `nuage` (pure Rust,
  no asynchronous runtime); a server is reached without it. A write is
  never sent twice to a server: the client looks at its connection before
  writing (a closed one is replaced, and nothing was sent); once bytes of a
  request have left, only a request that reads (`GET`, a `SELECT`, a `GET`
  of the key-value store) is sent again, once; a write that got no answer
  returns an error that says the server may or may not have applied it.
- **`facile nuage create [NAME]`** makes the application's database on a
  Nuage DB server (`NUAGE_URL`, and `NUAGE_ADMIN_TOKEN` from your terminal)
  and writes `NUAGE_URL` and `NUAGE_TOKEN` in `.env` (`--print` shows them);
  `facile nuage list` lists the applications of the server.
- **Foreign keys**: a `belongs_to` is checked on every database (a row that
  refers to a row that does not exist gets `Err({status: 409 ...})` with the
  field in `fields`), and `belongs_to("projects" {on_delete: :cascade})`
  chooses what deleting the row referred to does: `:restrict` (the
  default: `db.delete` and `db.delete_where` give `Err({status: 409 ...})`
  and delete nothing while rows belong to it), `:cascade`, `:set_null`, or
  `:ignore` (nothing is checked). The check and the write run in one
  transaction.
- **Fields unique, or indexed, together**: `model("memberships" {...}
  {unique: [[:user :team]] index: [[:team :role]]})`. A second row with the
  same pair gets a `409`; each field alone may repeat. **A field kept under
  another column name**: `field(:text {column: "e_mail"})`, for a table that
  exists already or a field renamed without moving its data.
- **The kinds `:uuid`, `:binary` and `:time`.** A `:uuid` field is made for
  a new row that gives none; `:binary` holds bytes, written in Base64 in
  records and in JSON; `:time` is a time of the day (`08:30:00`). They are
  checked like the other kinds, have their fields in the admin panel and
  their types in `facile make:model` (`token:uuid`, `photo:binary?`,
  `opens:time`).
- **Ids that are not numbers.** `model("countries" {...} {id: :text})` has
  ids its rows give (`"fr"`), `{id: :uuid}` ids Facile makes. `db.find`,
  `db.update`, `db.delete`, `db.upsert`, `include`, `resource` (`GET
  /api/countries/fr`) and the admin panel take them, and a `belongs_to` to
  such a model keeps ids of its kind. Integer ids are as fast as they were.
- **Many to many.** `tags: has_many("tags" {through: "post_tags"})` reads
  the tags of a post across the model that links them; `include(posts
  :tags)` makes two more queries, however many posts.
- **`db.upsert(model record {on: :slug})`** inserts the record, or changes
  the row that is already there: the one with its `id`, with its value of a
  unique field, or of fields unique together (`{on: [:user :team]}`).
  **`db.increment(n)` and `db.decrement(n)`** in the changes of `db.update`
  and `db.update_where`: the database adds to what the field holds, in one
  step (`db.update_where(q {views: db.increment()})`); two requests that
  count at once both count, on every database.
- **`:matches`, a search by words.** `where(q :title :matches "rust orm")`
  keeps the rows whose text holds every word, as whole words, whatever the
  case ("An ORM for Rust!", not "Rusty nails"): the same rule on every
  database. `field(:text {fulltext: true})` gives the field an index for it
  on PostgreSQL. `search` and `:contains` are unchanged.
- **`db.to_sql(query)`** shows the SQL of a query and its parameters, for
  the database in use or the one named (`db.to_sql(q :postgres)`).
- **Another database next to the application's.** `old =
  db.open("sqlite://old.db")` opens it and `db.on(old fn() =
  db.all(tasks))` runs a function there: to read an old database or copy
  rows from one to the other.
- **The branches of a Nuage DB server, from code and in tests.**
  `db.reset_branch(name)` and `db.delete_branch(name)`; `facile test
  --nuage` runs each test on a branch of its own of the server of
  `NUAGE_URL`, a copy of its data deleted when the test ends.
- **Conditions**: `where(q :price :between [10 20])`, real patterns with
  `:like` and `:ilike` (`%`, `_`, `\%` for the character), `:is_null` and
  `:not_null`, `where_not(q field operator value)` for the opposite of a
  condition, and groups in `where_any`: a list of conditions that must all
  hold, `[:not condition]`. On every database an empty field is neither
  equal to a value nor different from it.
- **`db.transaction` runs again on conflicts**: a deadlock or a
  serialization failure (PostgreSQL 40001 and 40P01, MySQL 1213 and 1205),
  a busy SQLite database, a Redis table changed by another client. Five
  attempts in all, then an error; the function may therefore run more
  than once.
- **Versioned migrations**: `migrations(app [migration(1 "create_posts"
  posts) migration(2 "index_titles" "CREATE INDEX posts_title ON posts
  (title)")])`.
  A step is SQL in a text, a model (its table is made or completed), a
  function that uses `db`, a record with a step for each database
  (`{sqlite: "..." postgres: "..." default: fn() = ...}`) or a list of
  steps. Each migration runs once, in the order of its version, in a
  transaction, when the server starts (before the tables of `models` are
  made or completed) and with `facile db:migrate`; the
  table `facile_migrations` remembers them on every database. One that
  fails keeps nothing and stops the start. `migrations(app "migrations")`
  reads one migration per file from a folder; each file has its own names
  (two migrations may both define `fn up()`), and still sees the top-level
  names of `app.ry`. `facile db:status` lists them, applied or pending.
- **Seeds**: `seed(app function)`, run by `facile db:seed` only, never when
  the server starts.
- **A key-value store**: `kv.get(key)`, `kv.set(key value {ttl: 60})`
  (`{if_absent: true}` for a lock, `{if_present: true}`, `{keep_ttl:
  true}`), `kv.delete`, `kv.exists`, `kv.incr(key by {ttl: 60})` (a counter
  and its window in one step), `kv.expire`, `kv.persist`, `kv.ttl`,
  `kv.keys(prefix)`, `kv.clear()` and `kv.remember(key seconds function)`
  (a cache in one call). Values are texts, numbers, lists, records. The
  keys live in the application's store on a Nuage DB server, in Redis
  itself with `redis://`, in the server's memory with `memory://`, and in a
  table, `facile_kv`, with the other databases: the same calls answer the
  same everywhere, counters and locks hold between workers. From Rust:
  `facile::kv`.
- The startup line of `facile serve` and `facile dev` ends with the
  database the application runs on (`sqlite`, `nuage, local (data)`,
  `nuage (https://...)`): never an address with a password or a token.

### Sessions, accounts and the admin panel

- **Sessions**: `req.session()` is a record kept for the visitor in a
  signed cookie (or `{}`), `with_session(response {cart: [1 2]})` writes
  it, `clear_session(response)` ends it. The cookie (`facile_session`)
  holds the record as JSON, signed with HMAC-SHA256: `HttpOnly`,
  `SameSite=Lax`, `Secure` in production, 30 days
  (`settings(app {session_ttl: seconds})`), 3,800 bytes at most.
  **Sessions kept on the server**: `settings(app {session: {store: :kv ttl:
  86400}})` keeps the record in the key-value store of the application
  (memory, Redis, a Nuage DB server or the table `facile_kv`): the cookie
  holds only a random id, signed, the visitor cannot read the record, it
  may hold up to 1 MB, `clear_session` deletes it, and the servers that
  share the database share the sessions. `with_session(res record {renew:
  true})` gives the session a new id (at a login). The signed cookie stays
  the default.
- **The key** is `APP_KEY`, 32 bytes or more (or `settings(app {secret})`).
  Without one a random key is drawn at startup, and a warning says so in
  every mode; `facile dev` keeps it from one reload to the next. After a
  change, the old keys are still accepted: `APP_KEY_PREVIOUS` (separated by
  commas) or `{previous_secret: [...]}`.
- **Accounts**: `auth.accounts(app options)` adds `GET/POST /register`,
  `/login` (then `?next=`, a path of the site only, or the home),
  `POST /logout`, `GET/POST /forgot-password`, `/reset-password?token=`,
  `GET /account` and `GET/POST /two-factor`, rendered with the built-in
  theme, in English or French (`settings(app {lang})`), `noindex`, with a
  Content-Security-Policy of their own, their fields checked with an error
  under each. Options: `{prefix home name url secret previous_secret
  registration two_factor admins session_ttl throttle mailer hasher}`;
  `mailer` is a function that receives `{url user}` (without one the link
  is printed in the terminal outside production).
- **Logins kept on the server, and logged out everywhere.** With `{session:
  {store: :kv}}` the logins of `auth.accounts` are kept in the store too:
  logging out deletes the login. `auth.logout_everywhere(user)` ends every
  login of a user on every device, and the account page has a button that
  does it, **Log out of every device**.
- **In handlers**: `req.user()` is `Some({id email name admin two_factor
  created_at updated_at})` or `None`. `auth.login_required` sends visitors
  to the login page and brings them back (`401` for the clients that do not
  ask for a page), `auth.admin_required` answers `403` to the users who are
  not administrators: for the whole application, a group (`mount`) or one
  route (`on_get(app "/dashboard" dashboard [auth.login_required])`).
- **The users** are rows of a table `users` created at startup through
  the ORM, on the database of the application (in memory or in a memory
  file, SQLite, PostgreSQL, MySQL and MariaDB, Redis, MongoDB, Nuage DB).
  `auth.users` is its model, for queries, `resource` and relations: it does
  not know the columns of the password hash, of the two-factor secret and
  of the session version, so nothing made from it shows them.
  `auth.create_user({email name password admin})` and
  `auth.set_password(id password)` make and change accounts from code.
- **What protects them**: Argon2id with OWASP's parameters, and an address
  without an account that takes as long to refuse as a wrong password; 5
  failures per account and address (logins, reset requests, two-factor
  codes), then `429` with `Retry-After` for 15 minutes, counted by all the
  workers, and all the instances, together; reset links signed,
  valid one hour and once; a change of password that ends every login; TOTP
  two-factor codes (RFC 6238) whose secret is encrypted in the database
  with XChaCha20-Poly1305, with a key derived from `APP_KEY` and bound to
  the user's row; forms of another site refused as `mw.csrf` does; a
  forgotten-password page that answers the same whether the address has an
  account or not. `{hasher: :fast_for_tests}` hashes without work for
  tests, and is refused in production.
- **`admin_panel(app {models: [tasks projects auth.users]})`** gives the
  models an admin panel made from their fields: `GET /admin` (every model
  with its number of rows), `GET /admin/<table>` (the rows, 25 per page,
  with `?q=` searching every text field, `?sort=<field>&dir=desc`,
  `?<bool field>=true` for the filters shown above the table, `?page=`),
  `GET/POST /admin/<table>/new`, `/admin/<table>/:id` and
  `/admin/<table>/:id/delete` (after a confirmation). Options: `{models
  path title per_page allow}`; the tables of the models are created at
  startup, as with `models`. The function is called `admin_panel` because
  applications already call an application of theirs `admin`
  (`mount(app "/admin" admin)`).
- **Its forms** follow the kinds and the rules of the fields: a checkbox
  for a boolean, number fields with `min` and `max`, a list for `one_of`, a
  text area for a text without `max` (or with one above 255) and for JSON,
  date fields, and for a `belongs_to` the list of the rows it may refer to
  when their table is in the panel (their id to type otherwise). They are
  checked by the rules `db.insert` and `db.update` apply, and come back
  (`422`) with what was typed and each message under its field. The key and
  the timestamps are shown, never changed; a field whose name contains
  `password`, `secret` or `token` is never shown, searched, sorted,
  filtered nor written.
- **Who gets in**: with `auth.accounts`, the users whose `admin` is true
  (visitors are sent to the login page, other users get `403`); without
  accounts, only outside production and only the requests of this machine
  that no proxy relayed (in production nobody, and the server says so when
  it starts). `allow: fn(req)` decides otherwise.
- **Its pages** are rendered on the server with the built-in theme, in
  English or French (`settings(app {lang})`), `noindex`, with a
  Content-Security-Policy of their own and no script, `no-store`, left out
  of the API documentation; forms sent by another site are refused as
  `mw.csrf` does.
- **`auth.users` in `models`** lists the users and lets an administrator
  make someone an administrator, without ever showing a hash or a secret:
  addresses are kept in lowercase, and the two-factor codes can only be
  turned off there.

### Pages

- **A built-in theme**: `page({theme: true})` (or `:light`, `:dark`, or
  `settings(app {theme: true})` for every page), light and dark, with the
  classes `.hero .card .grid .row .stack .center .muted .button .ghost` and
  the variables `--accent --bg --fg --muted --line --card --radius --font`,
  served as a stylesheet whose name changes with its content. Off by
  default: existing pages do not change.
- **The rest of the SEO.** `page({... title_template: "%s · Shop"
  base_url: "https://shop.example" locale: "en_US" twitter: "@shop"})`: the
  `<title>` made from a template, the canonical URL, the image and the
  addresses of `alternates` made absolute, `og:locale`, `twitter:site`.
  Given to `settings(app {...})` with `site_name`, they are those of every
  page. `type` and `site_name` are in the reference.
- **`page({style: ":root \{ --accent: #e11d48 }"})`**: CSS written in the
  page, allowed by its hash where the policy forbids inline styles (the
  `<style>` of `head: [...]` too). The shield keeps `'unsafe-inline'` for
  styles: the `style` attributes of views and islands need it.
- **Templates in files.** `template("tasks.html" {title: "Tasks" tasks:
  db.all(tasks)})` renders a file of the folder `templates/` with
  minijinja, the language of Jinja: `{% extends %}` and `{% block %}`,
  `{% include %}`, macros, loops, filters, values escaped in `.html` files.
  The result is a view, returned by a handler or held by a page. The files
  are compiled when the application loads (a mistake stops `facile check`
  with the file and the line), and `facile dev` starts again when one
  changes. minijinja is compiled in by default, as the feature `templates`
  (about 1.4 MB of the binary).
- **Faster page changes**: `page({transitions: true prefetch: :hover})`
  animates the changes of page (View Transitions) and loads the next pages
  before the click (`prefetch` and `prerender`: `:hover`, `:press`,
  `:visible`; speculation rules, with a script for the browsers without
  them). Also `noindex: true` and `nofollow: true`.
- **An installable application**: `pwa(app {name: "My tasks" theme_color:
  "#6d4aff"})` serves a web app manifest (`/manifest.webmanifest`) and a
  service worker (`/sw.js`: pages from the network first, then from the
  cache; static files from the cache, refreshed behind; REST APIs always
  from the network), and every `page` links them and registers the worker.
  `start_url: "/:lang/"` gives each language its manifest. The worker keeps
  no copy of the pages of the admin panel nor of the accounts (`/login`,
  `/register`, `/account`, the reset link, the two-factor pages, under
  their `prefix`): they always go to the network, by their exact paths. It
  keeps the 3D module for offline use when a component draws a scene.

### Islands

- **Shared data**: `query(key url to_message options)` is an effect that
  gives an island data kept in the page under a key. Every island that asks
  for `"tasks"` shows the same data, fetched by one request:
  `to_message(Ok(value))` comes at once when the page already has it, and
  again each time it changes; `to_message(Err(message))` when the request
  fails. Data already there is fetched again behind, unless it is younger
  than `{stale: seconds}`. `mutate(method url body to_message {invalidates:
  ["tasks"]})` sends a change like `send_json`; once it succeeded, the
  queries whose key starts with one of those keys are fetched again and
  every island that shows them gets the fresh data. `invalidate(keys)` does
  that alone (a "Refresh" button), `set_query(key value)` puts data in
  place at once everywhere (an optimistic update), and `drop_query(key)`
  is for the island that goes from one key to another (the pages of a
  list). `fetch_json` and `send_json` are what they were.
- **A state kept in the browser, followed**: `watch(key to_message)` gives
  `Some(value)` or `None` now, then again each time an island of the page,
  or another tab, calls `save(key value)`: a cart and its badge, in two
  islands. `{storage: :session}` as the last argument of `save`, `load` and
  `watch` keeps the value in the tab's `sessionStorage` instead of the
  site's `localStorage`.
- **Records kept in the browser.** `browser.save("notes" note Saved)`,
  `browser.find("notes" id Found)`, `browser.all("notes" Listed {where:
  {done: false} order_by: [:id :desc] limit: 20 offset: 0})`,
  `browser.watch(...)` (the same, again at each change, in this page and in
  the other tabs), `browser.delete` and `browser.clear`: effects of an
  island, on collections of records with ids kept in the browser's
  IndexedDB, and still there offline with `pwa`.
- **Navigation without loading a page.** `location(Moved)` gives the
  island the address (`{path query hash url}`) now and at each change:
  `navigate(url {reload: false})` (`{replace: true}` too), the back and
  forward buttons, and the links of the island, which then change the
  address without loading a page. `navigate(url)` alone still loads it.
- **Server-Sent Events in an island**: `sse_open(url to_message {events})`
  listens to a route of `on_sse` (or `sse.stream`), each event a message of
  `update`, and `sse_close()` stops; a connection that drops is opened
  again by the browser.
- **3D in an island**: `scene3d({camera lights meshes ...})` in a view is a
  scene described as plain data: a camera (`position`, `look_at`, `fov`,
  `:orthographic`), lights (`:ambient`, `:hemisphere`, `:directional`,
  `:point`, `:spot`, with shadows), meshes (`:box`, `:sphere`, `:plane`,
  `:cylinder`, `:cone`, `:torus`; a material with `color`, `roughness`,
  `metalness`, `opacity`, an image as `map`; `position`, `rotation`,
  `scale`). The server writes an empty `<canvas>`; the browser draws the
  scene with WebGL 2 and, after each message, changes only what changed in
  the description. A mesh with a `body` (`mass`, `restitution`, `friction`,
  `velocity`, `force`, `:static`, `:kinematic`) falls, collides and is
  pushed (`push3d(id impulse)`, an effect); `gravity` and `paused` are the
  scene's. `on_frame: F` gives `{time dt bodies}` before each repaint (every
  `every` milliseconds), with the place of the bodies named by `report`;
  `on_collision`, `on_pointer` (with the mesh under the pointer) and
  `on_key` give the rest; `controls: :orbit` lets the visitor turn around.
  A mistake in a description is an error of the page that names the field.
  The scene, the renderer and the physics are those of
  [Active](https://github.com/maxlestage/Active), in a WebAssembly module of
  its own (`crates/facile-scene`, a workspace apart: building or installing
  `facile` needs neither it nor its dependencies; about 0.6 MB compressed
  with Brotli)
  that only the pages with a scene load, under the Content-Security-Policy
  of `mw.shield()` as it is. The home page of the site has one.

### Operations

- **Health check**: `health(app)` adds `GET /health`, which answers `200`
  with `{"status": "ok", "database": {"kind": "postgres", "ok": true},
  "uptime_seconds": 42, "facile": "..."}`, and `503` when the database does
  not answer. `kind` is `memory`, `sqlite`, `postgres`, `mysql`, `redis`,
  `mongodb` or `nuage`, and each database is asked in its own way
  (`SELECT 1`, `PING`, `ping`).
- **Metrics**: `metrics(app)` counts every request by status class, with a
  duration histogram, the requests in flight and the uptime, and serves
  them at `GET /metrics` in Prometheus' text format (`facile_requests_total`,
  `facile_request_duration_seconds`, `facile_requests_in_flight`,
  `facile_uptime_seconds`), to this machine only, or to
  `Authorization: Bearer $METRICS_TOKEN` when the variable is set. Each
  worker counts in its own counters; nothing is counted without `metrics`. The
  refusals of the middlewares are counted too:
  `facile_refusals_total{guard="waf",mode="refused"}`.
- **API documentation**: `api_docs(app "Tasks API")` serves an OpenAPI 3.1
  document at `/openapi.json`, built from the routes when the application
  starts (the routes of each `resource` with a JSON Schema of its model,
  from the types and the rules of its fields), and Swagger UI at `/docs`,
  with a Content-Security-Policy of its own. Options: `{path docs version
  description}`. `describe(app :get "/stats" {summary: "Statistics" tags:
  ["stats"]})` describes a hand-written route (also `description`, `query`,
  `body`, `returns`, `responses`, `deprecated`, `hidden`).

### The command line

- **`facile new`**: the new application keeps its data with Nuage DB in
  the folder `data/` (`nuage("data")`; `NUAGE_URL` and `NUAGE_TOKEN`, or
  `DATABASE_URL`, in production), has a model in `models/`, a health check,
  the built-in theme, a test file, `.env.example`, `.dockerignore`, `/data`
  in `.gitignore`, and GitHub workflows: `.github/workflows/ci.yml` runs
  `facile check` and `facile test`, then merges every branch whose checks
  and tests pass into the default branch (a fast-forward when it can; never
  a branch named `wip/...`). The `Dockerfile` runs the application as a user that
  is not root, who owns `/app/data`. It
  is written in English all through (`models/task.ry`,
  `client/counter.ry`, `fn home`, tests named in English), and `facile
  check` has nothing to say about it. `facile new` makes its Git
  repository (`git init`, on `main`) when `git` is installed and the folder
  is not inside a repository already. `facile new NAME --minimal` writes
  one page and its test, nothing in the browser.
- **`facile test`** runs the tests written in Rythme (`test "name" ... end`,
  `assert`, `assert_eq`: Rythme's own tests and runner) against the
  application, without a port. Each test starts on an empty database in
  memory, where the application started (its migrations, its tables,
  `on_start`), whatever `NUAGE_URL`, `DATABASE_URL` and `nuage(app "data")`
  say: the data of the project is never opened. `--filter NAME` runs some
  tests, `--sqlite` runs each one on an empty SQLite database in memory
  (for `db.sql` and migrations in SQL). A failed test, a file with errors
  or an application that does not start end the command with a status
  other than 0.
- **`client`**, in tests: `client.get(path options)`, `client.post`,
  `client.put`, `client.patch`, `client.delete` and
  `client.request(method path options)` send a request to the application
  of the project and give `{status headers body json}`; options are
  `{json form body headers query multipart}` (`{body: [137 80 78 71]}`
  sends bytes, `{multipart: {title: "Hi" photo: {filename: "me.png"
  content_type: "image/png" body: bytes}}}` a form with files), and
  `res.bytes()` is the body of a response as it came. With an application first
  (`client.get(small "/ping")`), they ask an application built in the test.
  The cookies a response sets are sent back by the next requests of the
  test; `client.login({email: "ada@example.com" admin: true})` logs a user
  in without the login page (and makes it when it does not exist),
  `client.logout()`, `client.forget()`, `client.cookies()`; with
  `{session: {store: :kv}}` the login is kept in the store of the test, as
  the login page keeps it, and `client.logout()` deletes it. Passwords are
  hashed with almost no work under `facile test`, and a key signs its
  sessions: no option, no `APP_KEY`. Nothing is left from one test to the
  next: rows, keys of the key-value store, requests counted by a rate
  limit, failed logins.
- **Generators**: `facile make:model Post title:string body:text
  published:bool "views:int?" slug:string:unique` writes `models/post.ry`
  and adds it to `app.ry` (`--api`, `--admin`); `make:api` adds
  `resource("/api/posts" post.posts)` and a test of the API; `make:page
  about` writes `pages/about.ry`, its route and a test; `make:migration
  add_slug` writes the next file of `migrations/`; `make:test checkout`;
  `make:auth` turns accounts on; `make:admin Post Comment` puts models in
  the admin panel. They never overwrite a file, write Rythme formatted as
  `rythme fmt` formats it, load the application afterwards, and print the
  lines to add when `app.ry` could not take them. A generator finishes its
  work even when nobody reads what it prints.
- **`facile doctor`** checks what a project needs, one line per check: the
  application loads, the database answers, the migrations that have not
  run, `APP_KEY` (required with `FACILE_ENV=production`), the folders of
  static files, the WebAssembly runtime when there are islands, the tests,
  `.env` out of Git, the certificate of HTTPS, the port. A problem ends it
  with a status other than 0.
- **`facile routes`** shows what each route does: the `summary` of
  `describe`, the action of a `resource`, the pages of the accounts and of
  the admin panel, the routes Facile adds.
- **`facile dev`** also starts the server again when a file of `public/`
  or a Markdown file changes, and **the pages opened in a browser reload by
  themselves** (a small script of the site itself, linked under `facile
  dev` only, allowed by the shield's policy as it is).
- **`facile check`** also reads what Rythme alone cannot know of Facile's
  functions: a setting `page` does not know, written in the call, is an
  error with its place; a list of one element read as an index
  (`page({title: "Home"} [h1("Hello")])`) is a warning that says what to
  write.
- `facile help` lists `facile reference`.
- **`facile db:migrate`, `db:status`, `db:seed`** and **`facile nuage
  create`, `nuage list`**: see Databases.
- There is no `facile build`: an application is not compiled, `facile
  serve` runs it from its source files; `facile build` says so, and names
  `facile check`, `facile test` and `facile doctor`.
- From Rust: `facile::testing::run` runs the tests of an application,
  `Runtime::of_value` makes a runtime of an application value.

### In step with Rythme

Rythme takes the simplicity of REBOL (`read` for a file or a web address,
`write`, and REBOL's names: `probe`, `ask`, `exists?`...):

- `read` is watched like `read_file`: a response that reads a file or a web
  address is never kept by the cache of pure responses, and a relative path
  starts from the application's folder, while a web address
  (`read("https://...")`) is left as it is. The REBOL names of the watched
  functions (`write`, `exists?`, `info?`, `delete`, `make_dir`, `probe`,
  `ask`, `wait`) are wrapped with them, like their Ruby names.
- Without commas, as Rythme now writes it (`[1 2 3]`, `f(a b)`,
  `{name: "Ada" age: 36}`): the site, the example, the benchmark, the
  templates of `facile new`, the applications of the tests and every
  sample of the documentation and of the READMEs; the browser side
  (`facile.wasm`) is built with that Rythme, and the islands run the same
  in Chromium.
- Signatures are shown as code is written: `route(app method path handler)`
  in `facile reference`, the documentation and the errors, like Rythme's;
  the calls given as examples in the sentences of the documentation and of
  the site are written without commas too.
- A view with one child takes it without a list, so without a comma:
  `button({on_click: :plus} "+")`, `a({href: "/"} "Home")` (Facile already
  accepted it). The site, the example, the template of `facile new` and the
  documentation are written this way; the pages are the same.
- **The comma in a list of one element**, as Rythme reads it: inside
  brackets, a list of one element right after a value is an index of that
  value (`state [x]` is `state[x]`), unless something else in the same
  brackets is written without commas, which makes Rythme read them all
  without commas. `with_effects(state, [navigate("/done")])` needs its
  comma, `with_effects(state [after(500 Tick)])` does not, and `rythme fmt`
  keeps the comma exactly where it is needed; Islands, Views, Testing and
  ORM say it so, and `facile check` warns about the others.
- Facile depends on the Rythme of `master` that brings them.

### Documentation and the site

- New pages, in English and French, in the menu of the site: Nuage DB, 3D
  in an island, WebSocket, Authentication, Admin panel, Operations,
  Generators, Testing. New sections in Views and SEO, Security, Routes,
  The facile command (serving, HTTPS, what `facile doctor` checks) and
  Deploying (HTTPS without a proxy: certificates, Let's Encrypt, renewals,
  HTTP/2 and its limits, HTTP/3, a `Dockerfile` with `--features http3`).
- The READMEs present what Facile does once, by theme, with samples that
  `facile check` accepts; the home page of the site presents the same
  capabilities. The site reads its pages with `read`, and the documentation
  (CLI, requests, views) shows it.
- New pages: **Streams and Server-Sent Events**, and **Coming from
  Paquets** (`/en/docs/paquets`): the names of Paquets in Facile, then the
  differences that remain, one line each.
- The READMEs, the home page of the site and Getting started present the
  bodies, the streams, the database, the browser side, the sessions on the
  server and the deployment from GitHub as they present the rest, with
  samples that `facile check` accepts; the sizes they give were measured
  again (`facile` about 32 MB, the WebAssembly of the islands about 1.5 MB
  with Brotli, the 3D about 0.6 MB).
- The reference in English gives its examples in English.
- The continuous integration also runs the ORM, the store, the accounts
  and the admin panel on MongoDB and on a Nuage DB server, HTTP/3, the 3D
  workspace, and the tests of a new application and of what the generators
  write.

## 0.1.4 — unreleased

Faster, with the same responses byte for byte (the pages of the site, the
example and its REST API on memory, SQLite and PostgreSQL, a model with
floats on the three databases, and the benchmark compared with 0.1.3; only
the seconds of `Retry-After` follow the clock). Times measured inside the
process, medians of 9 interleaved runs:

- **JSON**: floats are written with `zmij` (already used by `serde_json`)
  instead of `fmt`, about three times faster (75 → 22 ns a float). Both find
  the same shortest digits and write them the same way between 1e-5 and
  1e16; they differ only on a tie, which needs at least 16 significant
  digits: those texts, and the numbers outside that range, still go through
  `fmt`. A test compares the two on nearly two million floats, ties included.
- **`memory://`**: a row keeps its cells in the order of the table's columns
  instead of a map by name: each read finds them by position, without
  hashing the names, and sorting by `id` no longer looks the rows up.
- Together: 30 rows with a float each as JSON 15.6 → 13.7 µs (−12 %), the
  first 5 of them 4.8 → 4.3 µs (−10 %), the same 30 through `resource`
  14.8 → 12.9 µs (−13 %), one of them 2463 → 2330 ns (−5 %); the example's
  REST API 2397 → 2293 ns (−4 %), filtered and sorted 4707 → 4473 ns (−5 %),
  its JSON read from the database 4040 → 3851 ns (−5 %); the benchmark's
  `POST /echo` 1233 → 1172 ns (−5 %).

## 0.1.3 — unreleased

Faster, with the same responses byte for byte (the pages of the site, the
example and its REST API on memory, SQLite and PostgreSQL, and the benchmark
compared with 0.1.2; only the seconds of `Retry-After` follow the clock).
Times measured inside the process, medians of 7 interleaved runs;
`mw.shield()` measured with its rate limit set high:

- **The rate limit** reads the address of the socket without `format!`, and
  an address already counted without making its `String` (the windows are
  still hashed with SipHash: the addresses come from the clients). Behind
  `mw.shield()`, a page of the site from the cache: 488 → 414 ns (−15 %), a
  JSON response: 309 → 242 ns (−22 %).
- **Robots**: the user agent is searched by the first two bytes of the
  patterns instead of the first one, and a path is only compared with the
  prefixes whose second byte it has (30 to 60 ns → 2 to 10 ns). **Firewall**:
  a target with nothing to decode is not searched a second time.
- Together, behind `mw.shield()`: a page of the documentation from the cache
  564 → 376 ns (−33 %), `/static/css/site.css` 674 → 445 ns (−34 %), a
  request behind a proxy (`X-Forwarded-For`) 314 → 270 ns (−14 %), a JSON
  response 308 → 198 ns (−36 %), with the user agent of Firefox 421 → 289 ns
  (−31 %).
- **ORM**: the shape of the records and the kind of each column found once
  per query instead of once per row; the rows of `memory://` keep their
  cells in a map hashed with FxHash (their keys are the model's columns,
  never the client's). **JSON**: texts are looked at 8 bytes at a time for
  what needs escaping (a text of 125 bytes: 86 → 22 ns). 30 rows as JSON:
  19.0 → 15.9 µs (−16 %); the example's REST API: 2735 → 2429 ns (−11 %).
- **Headers** given by the application are checked for line breaks reading
  all their bytes at once instead of character by character: a response
  given `with_cookie` then `with_header` behind a middleware written in
  Rythme, 3594 → 3360 ns (−7 %).

## 0.1.2 — unreleased

Faster, with the same responses byte for byte (the pages of the site, the
example and its REST API on memory, SQLite and PostgreSQL, and the benchmark
compared with 0.1.1). Times measured inside the process, medians of 7
interleaved runs; `mw.shield()` measured with its rate limit set high:

- **The middlewares of `mw`**: those without a scope no longer compare an
  empty prefix with the path at each request and on each response (comparing
  zero bytes at the address of an empty `String` costs about 90 ns on some
  processors). Behind `mw.shield()`, a response from the cache: 1639 → 306 ns
  (−81 %); a page of the site's documentation: 2233 → 464 ns (−79 %); the
  example's REST API: 3606 → 2670 ns (−26 %).
- **Firewall and robots**: the path and the query are searched once for all
  the patterns, without copies when there is nothing to decode (the Unicode
  lowercase is still used for texts that are not ASCII); the user agent is
  read without a copy. `/static/style.css`: 606 → 48 ns (−92 %), the user
  agent of Firefox: 94 → 80 ns (−15 %).
- **Static files**: found without copying their path, their head written
  without building a response. 164 → 90 ns (−46 %).
- **`next(req)`, `with_header`, `with_cookie`, `status`**: the body made by
  Rythme code is given back without a copy, and the content type of JSON,
  HTML and text without a list to make. A page of 30 kB given back by
  `next`: 11 µs → 47 ns; the names of headers read once instead of twice
  (−68 %).
- **Request ids** written without `format!`: 34 → 8 ns. **Queries and
  forms** decoded straight into their fields (−15 to −30 %);
  `req.header(...)` (−33 %), `req.cookie(...)` (−8 %) and the address
  behind a proxy (−20 %) without intermediate copies.

## 0.1.1 — unreleased

Faster, with the same responses byte for byte (the pages of the site, the
example and the benchmark compared with 0.1.0). Times measured inside the
process (`examples/inproc`), medians of 7 interleaved runs, without the cache:

- **Views**: the elements made by `div(...)`, `p(...)`... are known by their
  shape, without looking their fields up by name; their tag is a text made
  once, not copied for each element; attributes and texts are escaped in
  slices, not character by character. A list of 30 items: 32.9 → 22.7 µs
  (−31 %).
- **ORM**: the rows read from the database no longer copy the names of the
  columns and of the table for each row. 20 rows as JSON: 15.3 → 11.1 µs
  (−27 %).
- **Small records stay inside their value**: the responses of `json(...)` and
  `html(...)`, the route parameters and the JSON objects of up to four keys
  are made without a list to allocate and free. `json({...})`: 543 → 511 ns
  (−6 %), `/users/:id`: 692 → 648 ns (−6 %), a JSON body read and sent back:
  1268 → 1144 ns (−10 %).
- **JSON**: integers are written without the machinery of `fmt` (itoa). 30
  records as JSON: 6.4 → 5.9 µs (−8 %).

## 0.1.0 — unreleased

The first version of Facile, the web framework of the Rythme language.

- **Engine**: one thread per core with its own event loop and `SO_REUSEPORT`
  socket, HTTP/1.1 with keep-alive and pipelining (one write per batch),
  chunked bodies, `Expect: 100-continue`, limits on heads, bodies and slow
  clients, graceful stop on SIGTERM.
- **Applications in Rythme**: `app`, routes with parameters and wildcards,
  `mount`, static files (gzip, ETag, cache headers), pages with their SEO,
  views, Markdown, responses built from any value, `not_found`, `on_error`,
  `on_start`, `settings`.
- **The cache of purity**: pure `GET` responses are kept and given again.
- **Middlewares**: in Rythme (`fn(req next)`) and native (`mw.*`: shield,
  WAF, robots, security headers, CSRF, CORS, rate limit, Basic, Bearer, body
  limit, gzip, request ids, timing, logs, HTTPS).
- **ORM**: models with rules, queries as values, relations, aggregates,
  pages, transactions with savepoints, hand-written SQL, automatic
  migrations, REST resources; memory, SQLite and PostgreSQL (TLS).
- **WebAssembly islands**: components in Rythme (`init`, `update`, `view`,
  effects) rendered on the server and run in the browser.
- **The `facile` command**: `new`, `dev` (live reload), `serve`, `check`,
  `routes`, `reference`.
- **The site**, written in Rythme and served by Facile, with its 3D scenes
  and its documentation in French and English.
- **Dependencies at their latest version**: socket2 0.6, sha2 0.11 and
  hmac 0.13, signal-hook 0.4, rusqlite 0.41 (SQLite 3.54), tokio-postgres-rustls
  0.14, webpki-roots 1.0. Facile now needs Rust 1.89 or newer.
