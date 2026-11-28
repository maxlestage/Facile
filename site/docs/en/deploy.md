# Deploying

`facile serve` is the production server: it reads `PORT`, starts one worker per core (`WEB_CONCURRENCY` to choose how many), reads `DATABASE_URL` (or `NUAGE_URL`), and stops cleanly on `SIGTERM`. Its startup line ends with the database it runs on. The port is `--port`, else `PORT`, else `settings(app {port: ...})`, else 3000.

```sh
facile serve my-app --port 8080 --workers 4
```

## Docker

`facile new` writes a two-stage `Dockerfile`: building `facile`, then a light image that holds only the binary and the application.

```sh
docker build -t my-app .
docker run -p 3000:3000 -v my-app-data:/app/data my-app
```

A new application keeps its data with [Nuage DB](/en/docs/nuage) in the folder `data/` (`/app/data` in the image): mount it as a volume, as above, or name another database (`-e NUAGE_URL=... -e NUAGE_TOKEN=...`, `-e DATABASE_URL=sqlite:///data/app.db`). `.dockerignore` keeps your own `data/` and `.env` out of the image.

## Heroku

The new application holds `heroku.yml` and `app.json`:

```sh
heroku create my-app --stack container
heroku addons:create heroku-postgresql:essential-0
heroku config:set APP_KEY="$(openssl rand -base64 48)"    # for sessions and accounts
git push heroku main
```

Heroku gives `PORT` and `DATABASE_URL`; Facile connects to PostgreSQL over TLS and creates the tables at startup (`DATABASE_URL` wins over the folder of `nuage("data")`, which Heroku's disk would not keep; with `NUAGE_URL` and `NUAGE_TOKEN` set, the application runs on your Nuage DB server instead). With another add-on, hand its URL to `DATABASE_URL`: `heroku config:set DATABASE_URL=$(heroku config:get JAWSDB_URL)` for MySQL (JawsDB), the same with `REDIS_URL` for Heroku Key-Value Store (its `rediss://` certificate is accepted as it is on Heroku). `APP_KEY` is the key that signs sessions and logins (see [Authentication](/en/docs/authentication)); a Heroku button or a review app, which read `app.json`, get one made for them. Behind Heroku's router, `req.ip()` and the rate limit read the address the router adds to `X-Forwarded-For` (Facile sees `DYNO`: nothing to set), and `mw.https()` redirects to HTTPS.

Behind another proxy (Render, Fly.io, Cloudflare, Nginx), say where the visitor's address is: `settings(app {client_ip: :forwarded})`, `:fly`, `:cloudflare` (see [Security](/en/docs/security)). Without it, every visitor has the proxy's address and shares one rate limit.

WebSockets (`on_ws`) work on Heroku as they are, with `wss://` and the application's address: the server pings silent sockets every 30 seconds, under the 55 seconds of Heroku's router. Behind Nginx, the proxy must pass the upgrade and the `Host` header (see [WebSocket](/en/docs/websocket)). Rooms live in the memory of one server: with several dynos, a broadcast reaches the sockets of the dyno where it was made.

With the Rust buildpack (`emk/rust`) instead of the container stack, Facile's repository shows the setup for its own site: `RustConfig` skips the default build and runs `heroku-build.sh`, which builds the `facile` command into `bin/`, and the `Procfile` serves the application:

```sh
heroku buildpacks:set emk/rust
heroku stack:set heroku-24
```

```text
web: exec bin/facile serve site
```

## Databases

`DATABASE_URL` chooses the database when the server starts (`NUAGE_URL`, a [Nuage DB](/en/docs/nuage) server or folder, wins over it); the [migrations](/en/docs/orm#migrations) that have not run yet run then, the tables of the models are made, and the columns added to the models since are added to them, before the workers start. To run them apart (a release step), `facile db:migrate`.

| Where you deploy | Database |
|---|---|
| a machine or a container with a disk that stays | `sqlite:///data/app.db`, `NUAGE_URL=/data/nuage` (Nuage DB in a folder), or `memory:///data/app.facile` for a small application (mount `/data` as a volume) |
| Heroku, Render, Fly.io... (the disk is emptied at each start) | a server: `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...`, or a Nuage DB server (`NUAGE_URL=https://...` and `NUAGE_TOKEN`) |

A file database (`sqlite://`, `memory://file`, Nuage DB in a folder) belongs to one server process: one container, not several.

On Heroku, a release phase runs the migrations before the new version takes the requests (they also run when the server starts):

```text
release: bin/facile db:migrate site
web: exec bin/facile serve site
```

`facile` holds SQLite, PostgreSQL, MySQL/MariaDB, Redis and Nuage DB. MongoDB is added when it is built, because its driver is large: in the `Dockerfile` that `facile new` writes, add `--features mongodb` to the `cargo install` (or `cargo build`) line. A `mongodb://` URL given to a `facile` built without it stops the server at startup, with the command to install it.

## Health checks and metrics

`health(app)` gives load balancers and container platforms a `GET /health` to ask (`200`, or `503` when the database does not answer), and `metrics(app)` a `GET /metrics` for Prometheus. Behind a proxy such as Heroku's router, the metrics need `METRICS_TOKEN`: see [Operations](/en/docs/operations).

## Environment variables

| Variable | Effect |
|---|---|
| `PORT` | the port (after `--port`; before `settings(app {port: ...})`, then 3000) |
| `WEB_CONCURRENCY` | the number of workers (one per core by default) |
| `DATABASE_URL` | the database: `memory://`, `memory://file`, `sqlite://...`, `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...` (see [ORM](/en/docs/orm)) |
| `NUAGE_URL` | [Nuage DB](/en/docs/nuage): the address of a server (`https://...`), or a folder (`data`). Wins over `DATABASE_URL` |
| `NUAGE_TOKEN` | the token of the application on the Nuage DB server (never in the address) |
| `NUAGE_BRANCH` | a branch of the database on the server, made if it is missing (previews) |
| `NUAGE_ENCRYPTION_KEY` | encrypts Nuage DB's folder (not used with a server, which has its own) |
| `NUAGE_ADMIN_TOKEN` | read by `facile nuage create` and `facile nuage list` only, from your terminal: the server's management token |
| `FACILE_ENV` | `development` for detailed errors with `facile serve` |
| `DYNO` | set by Heroku: the client's address is then read from its router |
| `METRICS_TOKEN` | with `metrics(app)`: the token that reads `/metrics` (`Authorization: Bearer ...`) |
| `APP_KEY` | the key that signs sessions and logins, 32 bytes or more (`openssl rand -base64 48`); without it a random key is drawn at each start |
| `APP_KEY_PREVIOUS` | the keys `APP_KEY` replaces, separated by commas: what they signed is still read |
| `APP_URL` | with `auth.accounts`: the public address of the site (`https://example.com`), written in e-mailed links |
| `SITE_URL` | read by your application with `env("SITE_URL")` |

A `.env` file next to `app.ry` gives these variables while you develop (`KEY=value` lines); a variable the environment already has wins over the file (see [Routes](/en/docs/routes)).

## Check before sending

```sh
facile check my-app       # the whole application, without running it
facile test my-app        # its tests, in memory
facile routes my-app      # the list of routes, with what each one does
FACILE_ENV=production facile doctor my-app    # on the host: the database answers, APP_KEY is set...
```

There is no build step: `facile serve` runs the application from its source files (see [The facile command](/en/docs/cli#before-a-deployment)).
