# Deploying

`facile serve` is the production server: it reads `PORT`, starts one worker per core (`WEB_CONCURRENCY` to choose how many), reads `DATABASE_URL` (or `NUAGE_URL`), speaks HTTPS, HTTP/2 and HTTP/3 itself when it is given a certificate ([HTTPS without a proxy](#https-without-a-proxy)), and stops cleanly on `SIGTERM`: it finishes what it is writing within 10 s, and a handler still running then does not hold it. Its startup line ends with the database it runs on. The port is `--port`, else `PORT`, else `settings(app {port: ...})`, else 3000.

```sh
facile serve my-app --port 8080 --workers 4
```

## Docker

`facile new` writes a two-stage `Dockerfile`: building `facile` (`cargo install`, where `--features http3` or `--features mongodb` are added when the application needs [HTTP/3](#http-3) or [MongoDB](#databases)), then a light image that holds only the binary and the application, run by a user that is not root (`app`, uid 10001), who owns `/app/data` and may write nowhere else.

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

### From GitHub, even from a phone

A new application also holds two GitHub workflows, which put it online without the Heroku CLI nor a computer: every step below works in a phone's browser.

| File | Name in the Actions tab | Runs | Does |
|---|---|---|---|
| `.github/workflows/ci.yml` | **CI** | on every push and pull request, and by hand | `facile check .` and `facile test .`; when they pass, merges the branch into the default branch (`main`) and starts the deployment |
| `.github/workflows/heroku.yml` | **Deploy to Heroku** | after each merge, on a push to the default branch, by hand | sends the code to Heroku, which builds the image of `heroku.yml`, and writes the address of the application in the summary of the run |

**The merge.** Only for pushes, on any branch but the default one, and never for a branch whose name starts with `wip/` (`wip/new-design`: tested, never merged, for work in progress). A branch made from the default branch moves it forward; one the default branch has left behind is merged with a commit `Merge branch '...' into main (auto-merge)`. A branch already in it changes nothing; merges wait for each other. A conflict makes the job fail and leaves the default branch as it was: bring it into your branch, fix, push again. Then the job starts the deployment itself, since a push made by a workflow starts no other workflow.

**Setting up the deployment**, once, on github.com (the GitHub app does not show these settings): the repository, **Settings → Secrets and variables → Actions**.

| Name | Kind | Value |
|---|---|---|
| `HEROKU_API_KEY` | secret | the API key of your Heroku account: dashboard.heroku.com, **Account settings → API Key → Reveal** (or a token of its own: **Applications → Create authorization**) |
| `HEROKU_APP_NAME` | variable | the name of the Heroku app; the workflow makes it (container stack, an `APP_KEY` made for it, `FACILE_ENV=production`) when it does not exist |
| `HEROKU_REGION` | variable, optional | `us` (the default) or `eu`, read when the app is made |

Without the secret and the variable, the deployment is skipped with a notice, and the run stays green.

**Deploying from a phone**, then: edit a file on github.com (the pencil), choose **Create a new branch for this commit**, confirm. **CI** checks and tests it; green, it merges the branch and starts **Deploy to Heroku**; a few minutes later (the first build compiles `facile`, which takes a while), the new version is online. **To deploy again by hand** (after changing a config var, say): **Actions → Deploy to Heroku → Run workflow**, on the default branch. Heroku only releases a build that succeeded: when one fails, the version before stays online, and the log of the run says why.

The app this workflow makes has no database add-on: add **Heroku Postgres** in its **Resources** tab (Heroku then sets `DATABASE_URL`), or set `NUAGE_URL` and `NUAGE_TOKEN` in its **Settings → Config Vars**, before you keep data there: Heroku's disk is emptied at each start.

### With the Rust buildpack

With the Rust buildpack (`emk/rust`) instead of the container stack, Facile's repository shows the setup for its own site: `RustConfig` skips the default build and runs `heroku-build.sh`, which builds the `facile` command into `bin/`, and the `Procfile` serves the application:

```sh
heroku buildpacks:set emk/rust
heroku stack:set heroku-24
```

```text
web: exec bin/facile serve site
```

## HTTPS without a proxy

On Heroku and behind most proxies and CDNs, HTTPS is handled in front of the application, which keeps speaking plain HTTP: nothing to do. On your own machine, the server speaks HTTPS itself. Give it a certificate and its private key, two PEM files:

```rythme
app("Shop")
  |> on_get("/" home)
  |> settings({
    port: 443
    tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" redirect: 80}
  })
```

or leave the application as it is and name the two files in the environment, which wins over the settings:

```sh
TLS_CERT=/etc/facile/fullchain.pem TLS_KEY=/etc/facile/privkey.pem facile serve my-app --port 443
```

```text
Facile · Shop · https://localhost:443 · HTTP/2 · 4 workers · production · sqlite
```

Routes, middlewares, handlers, the cache of pure responses, compression and metrics stay the same. What changes:

- Every connection on the port starts with a TLS handshake (TLS 1.2 and 1.3, with [rustls](https://github.com/rustls/rustls): no OpenSSL to install), which a client has 10 seconds to finish. The port only speaks TLS: a plain `http://` request to it gets no answer. `{redirect: 80}` opens a second port for those.
- HTTP/1.1, WebSocket (`wss://`) and HTTP/2 are served on the same port. Each client takes the one it speaks: browsers take HTTP/2.
- Cookies are `Secure`, in development too. `mw.https()` and the strict shield leave alone a request that came over the server's own HTTPS, whatever its headers say; HSTS is sent in production, as before.

| In `tls` | What it does |
|---|---|
| `cert` | the PEM file of the certificate, followed by the certificates that signed it (Let's Encrypt's `fullchain.pem`) |
| `key` | the PEM file of its private key (`privkey.pem`): RSA, ECDSA P-256 or P-384, or Ed25519 |
| `http2` | `false` to speak HTTP/1.1 only (HTTP/2 is offered when it is not given) |
| `http3` | `true` to serve [HTTP/3](#http-3) too, on the UDP port of the same number (a `facile` built with `--features http3`) |
| `redirect` | a port that answers plain HTTP by sending to the same address over HTTPS (`308`): `80` |
| `challenges` | with `redirect`: a folder whose `.well-known/acme-challenge/` files that port serves, for the tool that gets your certificates |

The paths are read from the application's folder. `TLS_CERT` and `TLS_KEY` replace `cert` and `key`; the other settings stay.

### Certificates

A certificate that cannot be used stops the server before it listens, and says what to give:

```text
facile: the private key `/etc/facile/privkey.pem` is not the key of the certificate `/etc/facile/fullchain.pem`: give the two files made together, the certificate first in its file
```

**Let's Encrypt.** [certbot](https://certbot.eff.org) gets free certificates. The server holds port 80 for the redirect: let certbot write its challenge in a folder, which the plain port serves.

```rythme
settings(app {port: 443 tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" redirect: 80 challenges: "/var/www/acme"}})
```

```sh
sudo certbot certonly --webroot -w /var/www/acme -d example.com -d www.example.com
```

For the very first certificate, start the server on port 80 without `tls`, with `assets(app "/.well-known/acme-challenge" "/var/www/acme/.well-known/acme-challenge")`, or use certbot's `--standalone` before the server starts.

**Renewals.** Let's Encrypt renews a certificate every two months or so. The files are read when the server starts, and again when it gets `SIGHUP`, without closing a connection: the connections that start afterwards are shown the new certificate. Files that cannot be used leave the one in service, and say why.

```sh
certbot renew --deploy-hook "cp -L /etc/letsencrypt/live/example.com/*.pem /etc/facile/ && chown app /etc/facile/*.pem && pkill -HUP -x facile"
```

Let's Encrypt's keys are readable by root only: the hook above copies them where the user of the service can read them.

**Ports below 1024** need a right: run in a container (`docker run -p 443:8443 -p 80:8080 ...`), give it to the program (`sudo setcap cap_net_bind_service=+ep $(which facile)`), or let systemd do it (`AmbientCapabilities=CAP_NET_BIND_SERVICE`).

**In development**, [mkcert](https://github.com/FiloSottile/mkcert) makes a certificate your own machine trusts (`mkcert localhost` writes `localhost.pem` and `localhost-key.pem`), and `openssl` one that browsers warn about:

```sh
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 365 \
  -keyout my-app/key.pem -out my-app/cert.pem -subj /CN=localhost -addext subjectAltName=DNS:localhost
TLS_CERT=cert.pem TLS_KEY=key.pem facile dev my-app
```

### HTTP/2

A client that offers HTTP/2 during the TLS handshake (ALPN `h2`) gets it; the others stay in HTTP/1.1, on the same port. HTTP/2 is only spoken over TLS, as browsers do. Many requests then travel at once on one connection, each on its stream, with their headers compressed (HPACK): the fields that repeat from one response to the next, the security headers of the shield first, cost one byte each after the first response.

A handler sees the same request as in HTTP/1.1: `req.header("host")` is the address the client asked for, and the cookies a browser sends in several fields are one `cookie` header. To see which protocol a client got: `curl -sI --http2 https://example.com | head -1`.

What protects the server, with nothing to set:

| Limit | Value |
|---|---|
| Streams open at once on a connection | 100; the next ones are refused (`REFUSED_STREAM`: the client sends them again) |
| Header fields of a request | 16 KiB, 100 fields: `431` beyond |
| Body of a request | `body_limit` (8 MiB): `413` beyond. The bodies arriving on one connection share a budget of `body_limit` + 1 MiB (flow control): a client cannot make the server keep a hundred large bodies at once |
| Responses a client does not read | past 4 MiB waiting on a connection, its next requests wait in turn |
| A request that does not arrive whole | given up after 30 seconds (its stream alone is reset) |
| Requests opened and given up at once ("rapid reset"), floods of `PING`, `SETTINGS`, empty or `CONTINUATION` frames | counted: past a threshold no browser comes near (200 resets in 10 seconds), the client is told `ENHANCE_YOUR_CALM` and the connection ends |
| A connection without a request | closed after 75 seconds, with a `GOAWAY` |

When the server stops (`SIGTERM`), each HTTP/2 client is told which requests were handled (`GOAWAY`: it may send the others again elsewhere), the responses being sent are finished, within 10 seconds, and TLS says goodbye.

**WebSocket** routes work over the server's HTTPS as they are (`wss://`). A WebSocket is opened in HTTP/1.1: a browser that speaks HTTP/2 with the server opens a second connection for it, by itself. (WebSocket inside HTTP/2, RFC 8441, is not offered; nor is server push, which browsers removed, nor HTTP/2 without TLS.)

### HTTP/3

A `facile` built with HTTP/3 also serves it, over QUIC, on the UDP port of the same number as its HTTPS port. HTTP/3 is only compiled when asked, like MongoDB: add `--features http3` to the `cargo install` (or `cargo build`) line.

```sh
cargo install --git https://github.com/maxlestage/Facile facile --locked --features http3
```

Then say it in the settings:

```rythme
settings(app {port: 443 tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" http3: true redirect: 80}})
```

```text
Facile · Shop · https://localhost:443 · HTTP/2 · HTTP/3 · 4 workers · production · sqlite
```

- **Browsers find it by themselves.** A browser first comes over TCP, in HTTP/2; each response tells it that HTTP/3 is spoken on the same port (`Alt-Svc: h3=":443"; ma=86400`), and it uses it from its next connection on. Open the UDP port too: in the firewall, and with Docker (`-p 443:443/tcp -p 443:443/udp`). Where UDP does not pass, browsers stay in HTTP/2 without a word.
- **The same application.** Requests, routes, middlewares, the cache of pure responses, compression and metrics do not change, nor do the certificate and its renewal (`SIGHUP`). `TLS_CERT` and `TLS_KEY` name the files; `http3: true` is said in the settings.
- **The same limits as HTTP/2**: 100 streams at once, 16 KiB of header fields (`431`), bodies within `body_limit` (`413`) and within one budget per connection, a request that does not arrive in 30 seconds given up alone, requests given up or refused counted (past 200 in 10 seconds the connection ends, `H3_EXCESSIVE_LOAD`), a silent connection closed after 75 seconds. Past 2,048 connections on a worker, a new client must first show that its address is its own (a QUIC "retry"), so that forged addresses cost the server nothing. No request is taken before the handshake ends (no 0-RTT: such a request could be replayed).
- **One UDP socket per worker.** The system gives all the datagrams of one client address to the same worker. A client whose address changes (a phone leaving Wi-Fi) is not followed: it connects again, as it would over TCP.
- **WebSocket** stays on TCP (`wss://`), as with HTTP/2: browsers do this by themselves.

**With Docker**, the feature goes on the `cargo install` line of the `Dockerfile` that `facile new` writes (a comment marks the place), and the image opens the UDP port next to the TCP one:

```dockerfile
FROM rust:1-bookworm AS build
RUN rustup target add wasm32-unknown-unknown
RUN cargo install --git https://github.com/maxlestage/Facile facile --locked --features http3

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/cargo/bin/facile /usr/local/bin/facile
WORKDIR /app
COPY . .
ENV PORT=443
EXPOSE 443/tcp 443/udp 80/tcp
CMD ["facile", "serve", "."]
```

```sh
docker build -t my-app .
docker run -p 443:443/tcp -p 443:443/udp -p 80:80 -v /etc/facile:/etc/facile:ro -v my-app-data:/app/data my-app
```

The certificate stays on the host, mounted read-only; `--features "http3 mongodb"` builds both.

QUIC itself (encryption, loss, congestion) is [quinn-proto](https://github.com/quinn-rs/quinn)'s, quinn's protocol as a state machine: the worker's event loop gives it the datagrams and the time, with no thread and no runtime of its own. HTTP/3 and its header compression (QPACK, used without its dynamic table: a header block never waits for another stream) are written for the engine.

A `facile` built without it stops at startup when `http3: true` is asked, and says how to get it. To see HTTP/3 at work: the Protocol column of the browser's network tools shows `h3` after the first page, or `curl --http3 -sI https://example.com` with a curl that speaks it. The server listens on IPv4: a test on your own machine uses `https://127.0.0.1`.

### HTTPS in the server, or a proxy?

Both are sound. The server's own HTTPS is one program to run and nothing between the client and the application; `req.ip()` is the client's address without any setting. A proxy or a CDN (Caddy, Nginx, Cloudflare, a load balancer) is the better choice when several applications share the machine's port 443, when certificates must renew themselves without a hook, or when you want its cache and its protection against floods of traffic. Behind one, leave `tls` out and say where the client's address is (`client_ip`, see [Security](/en/docs/security)).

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
| `MEMORY_ENCRYPTION_KEY` | encrypts the file of `memory://file` (see [ORM](/en/docs/orm#the-in-memory-database-kept-in-a-file)) |
| `NUAGE_ADMIN_TOKEN` | read by `facile nuage create` and `facile nuage list` only, from your terminal: the server's management token |
| `TLS_CERT`, `TLS_KEY` | two PEM files, the certificate and its private key: the server speaks HTTPS and HTTP/2 itself (see [HTTPS without a proxy](#https-without-a-proxy); HTTP/3 with `{tls: {http3: true}}`). Win over `settings(app {tls: ...})` |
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
