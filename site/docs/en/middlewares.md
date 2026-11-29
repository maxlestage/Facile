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

The middlewares of an application apply to **all its routes**, in the order they were added. To guard only part of a site:

```rythme
admin = app("Admin") |> on_get("/" dashboard) |> middleware(auth.admin_required)

app("Site")
  |> auth.accounts()
  |> on_get("/checkout" checkout [with_a_cart])   # one route: a last argument
  |> mount("/admin" admin)                         # a group: an application under a prefix
```

A route's own middlewares run after those of the application, in their order (see [Routes](/en/docs/routes)). `auth.login_required` and `auth.admin_required` are two such middlewares, ready to use: they let through the users who are logged in, and the administrators (see [Authentication](/en/docs/authentication)).

## In Rust: `mw`

The middlewares of `mw` are written in Rust and run in the engine, before the cache and before Rythme. They cost almost nothing.

| Middleware | Effect |
|---|---|
| `mw.shield()` | all of the following at once: WAF, robots, security headers, CSRF, 300 requests/min, gzip, ids; `mw.shield({preset: :strict})`, `{preset: :api}` and its other options are in [Security](/en/docs/security) |
| `mw.security_headers()` | CSP (WebAssembly allowed), HSTS in production, `X-Frame-Options`, `nosniff`, `Referrer-Policy`, `Permissions-Policy` |
| `mw.waf()` | refuses SQL injections, XSS, path traversal, Log4Shell, command injections (403) |
| `mw.block_bots()` | refuses attack robots and the paths they probe (`/.env`, `/wp-admin`...) |
| `mw.csrf()` | refuses POST, PUT, PATCH, DELETE sent by another site |
| `mw.cors(["https://a.com"])` | CORS and preflight requests (`"*"` for all) |
| `mw.rate_limit(120)` | at most 120 requests a minute per address, then 429 and `Retry-After` |
| `mw.basic_auth(user password)` | HTTP Basic authentication, compared in constant time |
| `mw.bearer(token)` | requires `Authorization: Bearer <token>` |
| `mw.body_limit(1000000)` | refuses bodies that are too large (413) |
| `mw.idempotency()` | a `POST` or `PATCH` sent twice with the same `Idempotency-Key` runs once |
| `mw.compress()` | gzip for texts, JSON, SVG and WebAssembly (computed once for cached responses) |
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

Like the Rythme ones, they can be given to one route (`on_post(app "/orders" create [mw.bearer(token)])`) or to a group (`mount`); `mw.logger()`, `mw.compress()`, `mw.request_id()`, `mw.timing()` and `mw.shield()` are for the whole application. A limit (`mw.rate_limit`, the shield's) is counted by all the workers together.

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

## The order

For each request, Facile does, in this order:

1. the middlewares of `mw` that may refuse (WAF, robots, limit, authentication, CSRF, CORS), those of the application, of the group and of the route alike; `mw.idempotency` comes last of them;
2. the cache of pure responses;
3. static files;
4. the router, then **your Rythme middlewares** (the application's, the group's, the route's), then the handler;
5. the headers of `mw` (security, CORS, ids), compression, the log.

A response is only kept by the cache when nothing it read can change: a Rythme middleware that reads a header, a cookie, the session or the user makes its route computed at each request, and the middlewares of `mw` run before the cache, so a kept page still asks the next visitor for its password.
