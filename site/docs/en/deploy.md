# Deploying

`facile serve` is the production server: it reads `PORT`, starts one worker per core (`WEB_CONCURRENCY` to choose how many), reads `DATABASE_URL` (or `NUAGE_URL`), speaks HTTPS, HTTP/2 and HTTP/3 itself when it is given a certificate ([HTTPS without a proxy](#https-without-a-proxy)), and stops cleanly on `SIGTERM`: it finishes what it is writing within 10 s, and a handler still running then does not hold it. Its startup line ends with the database it runs on. The port is `--port`, else `PORT`, else `settings(app {port: ...})`, else 3000.

```sh
facile serve my-app --port 8080 --workers 4
```

## Docker

`facile deploy docker` (or `github`; `facile new --full` too) writes a `Dockerfile` for a light image: Rythme's installer, then `rythme install facile`, put the ready-to-use programs in it (no Rust), with the application, run by a user that is not root (`app`, uid 10001), who owns `/app/data` and may write nowhere else. These programs know [HTTP/3](#http-3) and [MongoDB](#databases) too.

```sh
docker build -t my-app .
docker run -p 3000:3000 -v my-app-data:/app/data my-app
```

An application with models keeps its data with [Nuage DB](/en/docs/nuage) in the folder `data/` (`/app/data` in the image): mount it as a volume, as above, or name another database (`-e NUAGE_URL=... -e NUAGE_TOKEN=...`, `-e DATABASE_URL=sqlite:///app/data/app.db`, in the same volume). `.dockerignore` keeps your own `data/` and `.env` out of the image.

The image runs on any host that runs Docker. Give it its settings there, as variables of the container:

```sh
docker run -d --restart unless-stopped -p 3000:3000 -v my-app-data:/app/data \
  -e APP_KEY="..." my-app
```

`APP_KEY` is the key that signs sessions and logins (`openssl rand -base64 48` makes one; see [Authentication](/en/docs/authentication)): keep the same from one start to the next. On a host that empties the disk at each start, no volume: name a [database](#databases) on a server, `DATABASE_URL` or `NUAGE_URL` with `NUAGE_TOKEN` (they win over the folder of `nuage("data")`). When the host chooses the port, it gives it in `PORT`, which Facile reads.

## A server of yours

On a machine without Docker, the `facile` program is enough: `rythme install facile --dir /usr/local/bin` puts it there, ready to use. Copy the folder of the application (without `data/` nor `.env`), then let systemd start it, with a user of its own:

```ini
# /etc/systemd/system/my-app.service
[Unit]
Wants=network-online.target
After=network-online.target

[Service]
User=app
WorkingDirectory=/srv/my-app
ExecStart=/usr/local/bin/facile serve . --port 3000
# APP_KEY=..., DATABASE_URL=...: a file only root can read.
EnvironmentFile=/etc/my-app.env
Restart=always

[Install]
WantedBy=multi-user.target
```

```sh
sudo useradd --system app               # once: the user of the service
sudo systemctl enable --now my-app      # starts it, and starts it again with the machine
sudo systemctl restart my-app           # after a new version of the files
```

`systemctl stop` sends `SIGTERM`: the server finishes what it is answering. The user `app` must be able to write in `data/` when the application keeps its data there.

## Behind a proxy

Behind a proxy (your host's, Nginx, Caddy, a CDN), say where the visitor's address is: `settings(app {client_ip: :forwarded})`, or `:cloudflare`, `:fly`, the name of a header (see [Security](/en/docs/security#the-client-s-address-behind-a-proxy)). It is never guessed: without it, every visitor has the proxy's address and shares one rate limit. HTTPS is then the proxy's: in production cookies are `Secure` without any setting, and `mw.https()` (part of the strict shield) redirects to HTTPS the requests the proxy says came in plain HTTP; the proxy must send `X-Forwarded-Proto` for it.

```rythme
app("Shop")
  |> on_get("/" home)
  |> settings({client_ip: :forwarded})
  |> middleware(mw.https())
```

WebSockets (`on_ws`) pass through a proxy with `wss://` and the application's address: the server pings silent sockets every 30 seconds, which keeps them open behind a proxy that closes silent connections after a minute. The proxy must pass the upgrade and the `Host` header (see [WebSocket](/en/docs/websocket)). Rooms live in the memory of one server: with several, a broadcast reaches the sockets of the server where it was made.

## GitHub Actions

`facile deploy github` writes, with the files of Docker, a GitHub workflow, `.github/workflows/ci.yml` (**CI** in the Actions tab). On every push and pull request, and by hand, it runs `facile check .` and `facile test .`; when they pass, it merges the branch into the default branch (`main`). It needs no secret and deploys nothing: your host builds the image of the `Dockerfile` from the default branch, or you do.

**The merge.** Only for pushes, on any branch but the default one, and never for a branch whose name starts with `wip/` (`wip/new-design`: tested, never merged, for work in progress). A branch made from the default branch moves it forward; one the default branch has left behind is merged with a commit `Merge branch '...' into main (auto-merge)`. A branch already in it changes nothing; merges wait for each other. A conflict makes the job fail and leaves the default branch as it was: bring it into your branch, fix, push again. A push made by a workflow starts no other workflow: one you add to follow the merges needs `workflow_run`, not `push`.

## HTTPS without a proxy

Behind most proxies and CDNs, HTTPS is handled in front of the application, which keeps speaking plain HTTP (see [Behind a proxy](#behind-a-proxy)). On your own machine, the server speaks HTTPS itself. Give it a certificate and its private key, two PEM files:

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

The `facile` installed by `rythme install facile` also serves HTTP/3, over QUIC, on the UDP port of the same number as its HTTPS port. Say it in the settings:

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

**With Docker**, the image of the `Dockerfile` that `facile deploy` writes already has HTTP/3: open the UDP port next to the TCP one (`EXPOSE 443/tcp 443/udp 80/tcp`, and `-p 443:443/udp` when it runs).

```sh
docker build -t my-app .
docker run -p 443:443/tcp -p 443:443/udp -p 80:80 -v /etc/facile:/etc/facile:ro -v my-app-data:/app/data my-app
```

The certificate stays on the host, mounted read-only.

QUIC itself (encryption, loss, congestion) is [quinn-proto](https://github.com/quinn-rs/quinn)'s, quinn's protocol as a state machine: the worker's event loop gives it the datagrams and the time, with no thread and no runtime of its own. HTTP/3 and its header compression (QPACK, used without its dynamic table: a header block never waits for another stream) are written for the engine.

A `facile` built without it stops at startup when `http3: true` is asked, and says how to get it. To see HTTP/3 at work: the Protocol column of the browser's network tools shows `h3` after the first page, or `curl --http3 -sI https://example.com` with a curl that speaks it. The server listens on IPv4: a test on your own machine uses `https://127.0.0.1`.

### HTTPS in the server, or a proxy?

Both are sound. The server's own HTTPS is one program to run and nothing between the client and the application; `req.ip()` is the client's address without any setting. A proxy or a CDN (Caddy, Nginx, Cloudflare, a load balancer) is the better choice when several applications share the machine's port 443, when certificates must renew themselves without a hook, or when you want its cache and its protection against floods of traffic. Behind one, leave `tls` out and say where the client's address is (`client_ip`, see [Security](/en/docs/security)).

## Databases

`DATABASE_URL` chooses the database when the server starts (`NUAGE_URL`, a [Nuage DB](/en/docs/nuage) server or folder, wins over it); the [migrations](/en/docs/orm#migrations) that have not run yet run then, the tables of the models are made, and the columns added to the models since are added to them, before the workers start. To run them apart (a release step), `facile db:migrate`.

| Where you deploy | Database |
|---|---|
| a machine or a container with a disk that stays | `sqlite://data/app.db`, `NUAGE_URL=data` (Nuage DB in a folder), or `memory://data/app.facile` for a small application: the folder `data/` of the application, which must exist for SQLite (with Docker it does, `/app/data`: mount it as a volume) |
| a host whose disk is emptied at each start | a server: `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...`, or a Nuage DB server (`NUAGE_URL=https://...` and `NUAGE_TOKEN`) |

A file database (`sqlite://`, `memory://file`, Nuage DB in a folder) belongs to one server process: one container, not several.

A server with a certificate of its own (self-signed) must be accepted in the address: `?sslmode=require` for PostgreSQL and MySQL, `#insecure` (or `?insecure=true`) for `rediss://`. The connection is encrypted, but the certificate is not checked: keep it for a private network.

When your host can run a command before the new version takes the requests, give it the migrations (they also run when the server starts):

```sh
facile db:migrate my-app
```

`facile` holds SQLite, PostgreSQL, MySQL/MariaDB, Redis and Nuage DB. MongoDB too, in the program `rythme install facile` installs.

## Health checks and metrics

`health(app)` gives load balancers and container platforms a `GET /health` to ask (`200`, or `503` when the database does not answer), and `metrics(app)` a `GET /metrics` for Prometheus. Behind a proxy, the metrics need `METRICS_TOKEN`: see [Operations](/en/docs/operations).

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
