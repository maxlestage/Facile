# Middlewares

A middleware wraps the handlers: it sees the request before them and the response after them. Facile has two kinds, which combine.

## In Rythme: `fn(req next)`

```rythme
## Adds a header to every response.
fn signature(req next)
  res = next(req)
  with_header(res "x-served-by" "Facile")
end

## Turns away those whose cart is empty.
fn with_a_cart(req next) = match get(req.session() "cart")
  Some(_) -> next(req)
  None -> redirect("/shop")
end

## Gives the handlers something more.
fn locale(req next) = next({..req locale: unwrap_or(req.cookie("locale") "en")})

app("Site")
  |> middleware(signature)
  |> middleware(locale)
```

`next(req)` runs the rest of the chain (the next middlewares, then the handler) and returns its response as a record `{status headers body}`, which the middleware may read and change. A middleware may also answer without calling `next`.

The middlewares of an application apply to **every request** it answers, in the order they were added: its routes, the static files of `assets`, and the paths without a route (the `404` and `405` answers). A gate of your own guards the files too. To guard only part of a site:

```rythme
admin = app("Admin") |> on_get("/" dashboard) |> middleware(auth.admin_required)

app("Site")
  |> auth.accounts()
  |> on_get("/checkout" checkout [with_a_cart])   # one route: a last argument
  |> mount("/admin" admin)                         # a group: an application under a prefix
```

A route's own middlewares run after those of the application, in their order (see [Routes](/en/docs/routes)). `auth.login_required` and `auth.admin_required` are two such middlewares, ready to use: they let through the users who are logged in, and the administrators (see [Authentication](/en/docs/authentication)).

### Static files, `404` and `405`

```rythme
fn members_only(req next) = match get(req.session() "member")
  Some(_) -> next(req)
  None -> redirect("/login")
end

app("Club")
  |> on_get("/" home)
  |> assets("/files" "private")   # /files/report.pdf asks for a member too
  |> middleware(members_only)
```

| Request | What the middlewares of the application get from `next(req)` |
|---|---|
| a route | the response of the handler |
| a static file of `assets` | its status and its headers (`content-type`, `etag`, `cache-control`), with an empty `body`: the content is not copied. Returned as it is, or with headers added, the file is sent, with its `304` and its gzip as usual; any other response is sent in its place |
| a path without a route, a method the path does not take | the `404` or `405` Facile answers (the response of `not_found` when there is one) |

- The middlewares of a group (`middleware(group m)`, then `mount(app "/admin" group)`) see what is below its prefix, after those of the application: its routes, its files, and the paths under `/admin` that are nothing.
- Facile's own files (`/_facile/...`: the runtime of the islands, the theme) are the same for everyone, and are not given to your middlewares.
- An application without a middleware written in Rythme pays nothing for this: its files are served straight away, as before.
- A file sent through a middleware (a static one, or `send_file`) keeps its bytes as they are: images and archives too.

## In Rust: `mw`

The middlewares of `mw` are written in Rust and run in the engine, before the cache and before Rythme. They cost almost nothing.

| Middleware | Effect |
|---|---|
| `mw.shield()` | all of the following at once: WAF, robots, security headers, CSRF, 300 requests/min, compression, ids; `mw.shield({preset: :strict})`, `{preset: :api}` and its other options are in [Security](/en/docs/security) |
| `mw.security_headers()` | CSP (WebAssembly allowed), HSTS in production, `X-Frame-Options`, `nosniff`, `Referrer-Policy`, `Permissions-Policy` |
| `mw.waf()` | refuses SQL injections, XSS, path traversal, Log4Shell, command injections in the path, the query and the headers (403); `mw.waf({headers: false})` leaves the headers alone |
| `mw.block_bots()` | refuses attack robots and the paths they probe (`/.env`, `/wp-admin`...) |
| `mw.csrf()` | refuses POST, PUT, PATCH, DELETE sent by another site; `{trusted_origins: [...]}` and `{exempt: [...]}` are in [Security](/en/docs/security#a-front-end-on-another-origin) |
| `mw.cors(["https://a.com"])` | CORS and preflight requests (`"*"` for all) |
| `mw.rate_limit(120)` | at most 120 requests a minute per address, then 429 and `Retry-After`; `mw.rate_limit({per_second: 20 burst: 100})` for a rate with a burst |
| `mw.ip_filter({allow: [...] deny: [...]})` | lets addresses and networks in, or keeps them out (403) |
| `mw.host_filter(["example.com"])` | only answers the requests addressed to these names (421) |
| `mw.basic_auth(user password)` | HTTP Basic authentication, compared in constant time |
| `mw.bearer(token)` | requires `Authorization: Bearer <token>` |
| `mw.api_key([key ...])` | requires one of these keys in `X-Api-Key`, compared in constant time (401) |
| `mw.signature(secret {provider: :github})` | checks the signature of a webhook's body (401) |
| `mw.body_limit(1000000)` | refuses bodies that are too large (413) |
| `mw.maintenance()` | `503` with `Retry-After` for everyone while `MAINTENANCE` is set |
| `mw.idempotency()` | a `POST` or `PATCH` sent twice with the same `Idempotency-Key` runs once |
| `mw.etag()` | an `ETag` on the responses of the handlers, and `304` when the browser has that version |
| `mw.compress()` | Brotli or gzip for texts, JSON, SVG and WebAssembly of 1 kB or more, as the browser prefers them (the qualities of `Accept-Encoding`; Brotli when they are equal); computed once for cached responses |
| `mw.timeout(10)` | a request that takes longer than 10 s gets 503 (see [Time and concurrency](#time-and-concurrency-mwtimeout-mwconcurrency)) |
| `mw.concurrency(4)` | at most 4 requests in progress at once, on every worker; the others get 503 and `Retry-After` |
| `mw.decompress()` | request bodies sent compressed (`Content-Encoding: gzip`, `deflate`, `br`) are read decompressed, before everything else; never more than the body limit once decompressed (`{max: bytes}`): 413 past it, without decompressing the rest, 400 for a body that is not what it says, 415 for another coding |
| `mw.request_id()` | an `X-Request-Id` on every response |
| `mw.timing()` | a `Server-Timing` header |
| `mw.logger()` | a line per request: method, path, status, duration |
| `mw.https()` | redirects `http://` to `https://` behind a proxy (a server that speaks HTTPS itself redirects from its plain port: `{tls: {... redirect: 80}}`) |
| `mw.headers({...})`, `mw.cache_control("...")` | headers on every response |

```rythme
app("API")
  |> middleware(mw.shield())
  |> middleware(mw.cors(["https://my-front.com"]))
  |> middleware(mw.logger())
```

Like the Rythme ones, they can be given to one route (`on_post(app "/orders" create [mw.bearer(token)])`) or to a group (`mount`); `mw.logger()`, `mw.compress()`, `mw.request_id()`, `mw.timing()`, `mw.etag()` and `mw.shield()` are for the whole application. A limit (`mw.rate_limit`, the shield's) is counted by all the workers together.

## Who gets in: addresses, hosts, keys

```rythme
back_office = app("Back office")
  |> on_get("/" dashboard)
  |> middleware(mw.ip_filter({allow: [:private "203.0.113.0/24"]}))   # the office and the VPN

partners = app("Partners")
  |> resource("/orders" orders)
  |> middleware(mw.api_key([unwrap_or(env("KEY_OF_ADA") "") unwrap_or(env("KEY_OF_GRACE") "")]))

app("Shop")
  |> mount("/back-office" back_office)
  |> mount("/partners" partners)
  |> middleware(mw.ip_filter({deny: ["198.51.100.0/24"]}))            # a network that attacks
  |> middleware(mw.host_filter(["shop.example.com" "*.shop.example.com"]))
```

| Middleware | Lets through | Refuses with |
|---|---|---|
| `mw.ip_filter({allow: [...] deny: [...]})` | the addresses that are not in `deny` and, when `allow` is given, that are in it. Addresses and networks (`"203.0.113.7"`, `"10.0.0.0/8"`, `"2001:db8::/32"`); `:private` is the private networks and this machine. `deny` always wins | `403` |
| `mw.host_filter([names])` | the requests whose `Host` is one of the names (`"*.example.com"` is every name below `example.com`, not `example.com` itself; `:localhost` is `localhost`, `127.0.0.1` and `[::1]`; ports are ignored) | `421`, and `400` without a `Host` |
| `mw.api_key(keys options)` | the requests that carry one of the keys (16 characters at least each) in `X-Api-Key`; `{header: "x-partner-key"}` names another header, `{query: "api_key"}` also reads `?api_key=...` | `401` |

- The address is the one [`client_ip`](/en/docs/security#the-client-s-address-behind-a-proxy) reads: behind a proxy, name it, or every visitor has the proxy's address and `allow: [:private]` lets everyone in.
- An address list is a second barrier, not a login: keep the password or the token on what it guards.
- `mw.host_filter` is what stops a forged `Host` from reaching the links the application writes (password resets, redirections). Health checks that ask by address get `421`: name the address, or leave their route out of the group that carries the filter.
- Keys are compared in constant time, each one whole: the time taken tells neither which key nor where it differs. A key in the address ends up in logs and histories: prefer the header.

## Webhooks: `mw.signature`

A webhook is a public address that does something: mark an invoice as paid, deploy a commit. Whoever finds it can post to it, so providers sign what they send with a secret they share with you. `mw.signature` checks that signature before the handler runs:

```rythme
app("Shop")
  |> on_post("/hooks/github" on_push [mw.signature(unwrap_or(env("GITHUB_SECRET") "") {provider: :github})])
  |> on_post("/hooks/stripe" on_payment [mw.signature(unwrap_or(env("STRIPE_SECRET") "") {provider: :stripe})])
  |> on_post("/hooks/partner" on_order [mw.signature(secret {header: "x-signature" timestamp: "x-timestamp"})])
```

| Options | Signature read | What is signed |
|---|---|---|
| `{provider: :github}` | `X-Hub-Signature-256: sha256=<hex>` | the body |
| `{provider: :stripe}` | `Stripe-Signature: t=<time>,v1=<hex>` | `<time>.<body>` |
| `{provider: :slack}` | `X-Slack-Signature: v0=<hex>`, `X-Slack-Request-Timestamp` | `v0:<time>:<body>` |
| `{provider: :shopify}` | `X-Shopify-Hmac-Sha256: <base64>` | the body |
| `{header: "x-signature"}` | the header named, in hexadecimal; `prefix: "sha256="` for what precedes it, `encoding: :base64` | the body |
| `{header: "x-signature" timestamp: "x-timestamp"}` | the same, with the time (seconds) in the other header | `<time>.<body>` |

The signature is an HMAC-SHA256, compared in constant time; a request without it, with another one, or whose signed time is more than 5 minutes away (`{tolerance: seconds}`) gets `401`, and the handler does not run. A webhook comes from a server, not from a browser: the cross-site check of the shield lets it through. To sign what you send to others, `hmac_sha256(secret text)` gives the same signature, in hexadecimal.

## Maintenance: `mw.maintenance()`

```rythme
app("Shop")
  |> health("/health")
  |> middleware(mw.maintenance({retry_after: 600 exempt: ["/health"] allow: ["203.0.113.7"]}))
```

While the `MAINTENANCE` variable of the environment is set (to something else than `0`, `false`, `off` or `no`), every request gets `503` with `Retry-After` (300 seconds when `retry_after` does not say) and `Cache-Control: no-store`: a page for browsers, `{"error": ...}` for programs, with your `message` when you give one. The paths of `exempt` (and what is below them) are still served, and the addresses of `allow` still get in, to check the site before opening it again. The variable is read when the server starts: `heroku config:set MAINTENANCE=1` starts it again in maintenance, `heroku config:unset MAINTENANCE` ends it. `{on: true}` and `{on: false}` decide in its place. Off, the middleware costs nothing: it is not there.

## Time and concurrency: `mw.timeout()`, `mw.concurrency()`

```rythme
app("Reports")
  |> on_get("/report" report [mw.timeout(10) mw.concurrency(2)])
  |> middleware(mw.timeout(30))
```

`mw.timeout(seconds)` answers `503` to a request that takes longer (`{"error": "the request took longer than 10 s"}`), as Paquets does; the shortest limit that applies wins (the route's, its group's, the application's). A worker runs one handler at a time and cannot leave it in the middle, so the handler is stopped where it can be:

| Stopped | Not stopped |
|---|---|
| at its next call to the database (`db.*`), to the key-value store (`kv.*`) or to the request (`req.*`) once it is late: refused, nothing more is written | a function of Rythme that waits (`sleep`, `http_get`, `read` of an address): the handler goes on when it returns |
| a computation that runs away (a loop that never ends): by a budget of calls, within a few times the limit | the tasks of `async fn`, on other cores: they run to their end, their results are dropped |
| an answer that comes late: replaced by the `503` | what was written before the limit stays written |

`mw.concurrency(n)` lets `n` requests be in progress at once, counted by every worker of the application; the others get `503` with `Retry-After: 1` at once. Each worker answers one request at a time: a limit below the number of workers keeps workers free for the other routes while an expensive one is busy.

When the server stops (`SIGTERM`), it finishes what it is writing, ends the streams of events, and waits 10 s at most: a handler still running then does not hold it (the process ends, and that request with it).

## Versions the browser already has: `mw.etag()`

```rythme
app("Blog") |> on_get("/posts/:id" post) |> middleware(mw.etag())
```

Each `GET` and `HEAD` response of a handler (status 200, up to 4 MiB) gets an `ETag` made from its content. A browser that comes back with it (`If-None-Match`) gets `304` without the body: the page is still computed, but not sent again. For the responses the cache keeps, the name is computed once. A response that carries its own `ETag` keeps it; static files have theirs already.

## A request sent twice: `mw.idempotency()`

A phone loses its network right after "Pay", and the application sends the same `POST` again. With `mw.idempotency()`, a request that carries the same `Idempotency-Key` header as an earlier one does not run again: it gets the answer kept for the first one, marked `Idempotent-Replayed: true`. Use it for payments and orders:

```rythme
app("Shop")
  |> on_post("/payments" pay [mw.idempotency()])          # this route
  # |> middleware(mw.idempotency({ttl: 3600}))            # or every POST and PATCH, kept one hour
```

| Request | Answer |
|---|---|
| `POST` or `PATCH` without the header, and the other methods | runs as usual |
| the first one with a key | runs; its answer is kept 24 hours (`{ttl: seconds}`) |
| the same key, the same request | the first answer again, with `Idempotent-Replayed: true` |
| the same key, another request (method, path, query or body) | `422` |
| the same key while the first request still runs | `409` with `Retry-After: 1` |
| a key that is empty, longer than 255 characters, or not visible ASCII | `400` |

Errors of the server (`5xx`), `408`, `409` and `429` are not kept: the retry runs. Keys belong to the client's credentials (`Authorization`, `X-Api-Key`): one client cannot read another's answers by guessing its key. The answers live in the server's memory, shared by its workers and bounded (10,000 answers, 1 MiB each, 64 MiB in all; the oldest leave first): they are lost when the server restarts, and each server of several has its own.

With several servers, keep the answers where they all look: `mw.idempotency({store: :kv})` writes them in the [key-value store](/en/docs/orm#the-key-value-store) of the application, which the servers that share its database share too (Redis, PostgreSQL, MySQL, a Nuage DB server...). The retry that reaches another server gets the first answer, and the answers outlive a restart. The key is claimed in the store in one step, so two servers that get the same request at once do not both run it; if the store does not answer, the request is refused (`503`) rather than run twice.

## The order

For each request, Facile does, in this order:

1. the middlewares of `mw` that may refuse (maintenance, WAF, robots, filters, limit, authentication, signature, CSRF, CORS), those of the application, of the group and of the route alike, in the order they were added; `mw.idempotency` comes last of them;
2. the cache of pure responses;
3. Facile's own files (`/_facile/...`);
4. **your Rythme middlewares** (the application's, the group's, the route's), around what answers: a static file, the handler of the route, or the `404` and `405` of a path without one;
5. the headers of `mw` (security, CORS, ids, `ETag`), compression, the log.

A response is only kept by the cache when nothing it read can change: a Rythme middleware that reads a header, a cookie, the session or the user makes its route computed at each request, and the middlewares of `mw` run before the cache, so a kept page still asks the next visitor for its password.
