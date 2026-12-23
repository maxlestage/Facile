# Security

Facile is safe by default where it can be, and gives the rest in one line: `middleware(app mw.shield())`.

## What is always true

- **No SQL injection**: values are always parameters; table and field names are checked when the model is made.
- **No HTML injection**: every text of a view is escaped; `raw` is explicit, and `markdown` shows HTML as text and refuses `javascript:` links.
- **No response splitting**: a header holding a line break is refused.
- **No request smuggling**: a request with both `Content-Length` and `Transfer-Encoding: chunked` is refused; so are heads above 16 KB (431) and bodies that are too large (413).
- **No path traversal, no hidden file**: `assets` and `send_file` refuse `..`, and a served folder never gives a file or a folder whose name starts with a dot (`.env`, `.git/config`), but `.well-known/` (see [Routes](/en/docs/routes#static-files)).
- **Slow clients** block nothing: a request must arrive whole within 30 seconds, an idle connection closes after 75.
- **WebSockets for your own pages**: a handshake goes through the shield and the middlewares like any request, and a page of another site cannot open a socket with your visitors' cookies (the `Origin` is checked; see [WebSocket](/en/docs/websocket)). Messages have a largest size, silent sockets are closed.
- **Safe cookies**: `HttpOnly`, `SameSite=Lax`, and `Secure` in production and whenever the server speaks HTTPS itself. Sessions and logins are signed: a cookie that was changed is ignored.
- **Quiet errors** in production: the details stay in the logs.

## `mw.shield()`

| Protection | Details |
|---|---|
| Web application firewall | SQL injections, XSS, path traversal, Log4Shell, command injections in the path, the query (decoded twice) and the headers (but the secrets: `Authorization`, `Cookie`, `X-Api-Key`) |
| Robots | paths probed by scanners (`/.env`, `/.git`, `/wp-admin`, `*.php`...) and known attack tools |
| Headers | Content-Security-Policy, `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`, `Cross-Origin-Opener-Policy`, HSTS in production |
| CSRF | requests that write, sent by another site (`Sec-Fetch-Site`, `Origin`), are refused, but those of the origins you trust |
| Rate limit | 300 requests a minute per address, counted by all the workers together; or a rate per second with a burst |
| Compression and ids | gzip, `X-Request-Id` |

The default Content-Security-Policy only allows the site's own scripts and `wasm-unsafe-eval` (for the islands): no inline script, no script from another domain. Change it with `mw.shield({csp: "..."})` (or `mw.security_headers({csp: "..."})` without the shield).

### Changing the shield

```rythme
app("Shop") |> middleware(mw.shield({
  without: [:block_bots]      # leave a protection out, by name
  rate_limit: 600             # requests a minute per address
  body_limit: 1000000         # the largest body, in bytes
  csp: "default-src 'self'"   # another Content-Security-Policy
  log: true                   # a line per refused request
  error_format: :problem      # refusals as application/problem+json
}))
```

| Option | Effect |
|---|---|
| `preset` | `:recommended` (the default), `:strict` or `:api`: see below |
| `without` | protections to leave out: `:waf`, `:block_bots`, `:security_headers`, `:csrf`, `:rate_limit`, `:compress`, `:request_id`, and those of the presets: `:https`, `:body_limit`, `:content_type`, `:auto_ban`, `:cookies` |
| `rate_limit` | the number of requests a minute per address, or `{per_second: 20 burst: 100}` (see [below](#a-rate-per-second-with-a-burst)) |
| `body_limit` | refuses larger bodies (`413`) |
| `csp` | the Content-Security-Policy |
| `csrf` | `{trusted_origins: [...] exempt: [...]}`: what the cross-site check lets through (see [below](#a-front-end-on-another-origin)) |
| `error_format` | how refusals are answered: `:json` (the default), `:problem`, `:text` or `:empty` (see [below](#what-a-refusal-looks-like)) |
| `log` | `true`: prints a line for each request the shield refuses |
| `on_event` | a function called with each refusal (see [below](#being-told-of-refusals)) |
| `monitor` | `true`, or a list of protections: they only watch (see [below](#trying-a-protection-without-refusing)) |

With `log: true`, each refusal shows which protection refused, the request, the status and the client's address:

```text
shield: waf refused GET /?q=%3Cscript%3E (403) from 203.0.113.9
shield: rate_limit refused GET / (429) from 203.0.113.9
```

### A front end on another origin

A front end served from another origin (`https://app.example.com` calling `https://api.example.com`) needs two things: the right to **read** the answers, which is CORS, and the right to **write**, which is the cross-site check. They are two decisions: an origin allowed by `mw.cors` is not trusted to write for all that.

```rythme
front = "https://app.example.com"

app("API")
  |> resource("/api/orders" orders)
  |> middleware(mw.shield({csrf: {trusted_origins: [front]}}))
  |> middleware(mw.cors([front]))
```

- `trusted_origins` lists the origins whose pages may send `POST`, `PUT`, `PATCH` and `DELETE`: each with its scheme, without a path. The browser writes the `Origin` of such a request itself; a page cannot choose it.
- `exempt` lists paths that are not checked, with what is below them: `{csrf: {exempt: ["/auth/callback"]}}` for a sign-in or payment provider that sends the visitor back with a form `POST`. Webhooks sent by servers need nothing: a request that does not come from a browser passes the check.
- `mw.cors` answers the preflight requests browsers send before a JSON `POST` or a request with `Authorization`, and names the origin once on every response. `mw.cors(origins {credentials: true})` when the front end sends cookies.
- Without the shield, `mw.csrf({trusted_origins: [...] exempt: [...]})` takes the same two options.

### What a refusal looks like

By default the shield answers like the rest of Facile, `{"error": "..."}`, and tells a robot what it tells anyone who asks for a page that does not exist (`404`). `error_format` changes the body, never the status:

| `error_format` | Body |
|---|---|
| `:json` (the default) | `{"error":"request refused by the firewall"}` |
| `:problem` | `application/problem+json` ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457)), with a `code` for programs and the `request_id` the response carries in `X-Request-Id` |
| `:text` | `403 Forbidden: Request blocked by the web application firewall.` |
| `:empty` | nothing: the status and the headers |

```http
HTTP/1.1 429 Too Many Requests
content-type: application/problem+json
cache-control: no-store
retry-after: 1
x-request-id: 4b1840400b340a19

{"type":"about:blank","title":"Too Many Requests","status":429,"code":"rate_limited","detail":"Too many requests, slow down.","request_id":"4b1840400b340a19"}
```

| Protection | Status | `code` |
|---|---|---|
| `:waf` | `403` | `waf_blocked` |
| `:csrf` | `403` | `csrf_rejected` |
| `:rate_limit` | `429`, with `Retry-After` | `rate_limited` |
| `:auto_ban` | `403`, with `Retry-After` | `banned` |
| `:body_limit` | `413` | `body_too_large` |
| `:content_type` | `415` | `unsupported_media_type` |
| `:block_bots` | `404` | `not_found` in the body (a robot is told nothing more), `bot_blocked` in the events |

The sentences say nothing an attacker could use: which rule matched stays on your side. The security headers are on refusals too.

### Being told of refusals

```rythme
fn note(event) = print("[shield] {event.guard} {event.code} {event.method} {event.path} from {event.ip}")

app("Shop") |> middleware(mw.shield({on_event: note}))
```

`on_event` is called for each request a protection of the shield refuses (or would refuse, in monitor mode), before the answer is sent. What it returns is not read, and an error in it changes nothing to the answer. It runs on the worker that got the request: keep it short, and count in the [key-value store](/en/docs/orm#the-key-value-store) (`kv.incr("refused:{event.code}")`) what all the workers must count together.

| Field | Value |
|---|---|
| `guard` | the protection, as `without` names it: `:waf`, `:block_bots`, `:csrf`, `:rate_limit`, `:auto_ban`, `:body_limit`, `:content_type` |
| `code` | `"waf_blocked"`, `"bot_blocked"`, `"csrf_rejected"`, `"rate_limited"`, `"banned"`, `"body_too_large"`, `"unsupported_media_type"` |
| `status` | the status answered (or that would have been) |
| `enforced` | `true` when the request was refused, `false` when the protection only watched |
| `ip` | the client's address, read where `client_ip` says |
| `method`, `path` | the request: `:get`, `"/cart"` |
| `request_id` | `Some(id)`, the `X-Request-Id` of the response, or `None` without request ids |

With [`metrics(app)`](/en/docs/operations), the refusals are counted too: `facile_refusals_total{guard="waf",mode="refused"}`, and `mode="monitored"` for what was only watched.

### Trying a protection without refusing

Turning a firewall on in front of a site that already has visitors is a risk: one false positive blocks a checkout. In monitor mode a protection reports what it **would** have refused, and lets it through:

```rythme
app("Shop") |> middleware(mw.shield({monitor: [:waf] log: true}))        # the firewall watches, the rest refuses
# app("Shop") |> middleware(mw.shield({monitor: true on_event: note}))   # nothing is refused at all
```

```text
shield: waf would refuse GET /search?q=%3Cscript%3E (403) from 203.0.113.9
```

`monitor: true` is every protection that can refuse (`:waf`, `:block_bots`, `:csrf`, `:rate_limit`, `:body_limit`, `:content_type`, `:auto_ban`); a list names some. What they find is printed (`log`), told (`on_event`, with `enforced` false) and counted (`metrics`), and the request goes on. The security headers, the redirection to HTTPS and the request ids are not concerned. What is only watched does not count for the automatic bans of the strict shield, unless the bans only watch too. Watch for a week or two, read what was found, then take `monitor` away.

### A rate per second, with a burst

```rythme
app("Shop") |> middleware(mw.shield({rate_limit: {per_second: 20 burst: 100}}))
```

`rate_limit: 600` counts 600 requests in each minute, from the first one: simple, but an address may send them all in the first second. `{per_second: 20 burst: 100}` lets an address send 100 requests at once (a page and its images), then 20 a second: after a pause it has its 100 again. `per_minute` works the same (`{per_minute: 600 burst: 50}`), and `burst` is the rate itself when it is not given. A request over the limit gets `429` with `Retry-After`, and does not count. `mw.rate_limit({per_second: 5 burst: 10})` takes the same record, for one route or a group.

### Presets

| Preset | For | Differences with the default shield |
|---|---|---|
| `mw.shield()` | websites and APIs used by browsers | — |
| `mw.shield({preset: :strict})` | sensitive sites | redirects `http://` to `https://` in production; an address refused 20 times within a minute (by the shield, or with `401`, `403`, `429` by your handlers) is refused for 15 minutes; 150 requests a minute; bodies of 1 MiB at most, and only JSON or forms (`415`); `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cross-Origin-Embedder-Policy: require-corp` (images and scripts from other sites must allow it); cookies are `SameSite=Strict` unless `with_cookie` says otherwise |
| `mw.shield({preset: :api})` | JSON APIs used with tokens, not cookies | no CSRF check; JSON bodies only (`415`), of 1 MiB at most; a Content-Security-Policy that allows nothing; `Cache-Control: no-store`; `Referrer-Policy: no-referrer`; `X-Frame-Options: DENY` |

The options change a preset too: `mw.shield({preset: :strict without: [:https] rate_limit: 60})`.

## HTTPS

Behind a proxy or a CDN, HTTPS is theirs: in production cookies are `Secure`, the shield sends HSTS (`Strict-Transport-Security`, one year), and `mw.https()` (part of the strict shield) redirects the requests the proxy says came in plain HTTP (`X-Forwarded-Proto: http`). Nothing is detected: the redirect comes from `mw.https()`, which you add, the `Secure` cookies from production (`facile serve`), and the visitor's address from `client_ip` ([below](#the-client-s-address-behind-a-proxy)). A proxy that does not send `X-Forwarded-Proto` must redirect to HTTPS itself.

Without a proxy, the server speaks HTTPS itself, with TLS 1.2 and 1.3 and HTTP/2: `settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem" redirect: 80}})`, or `TLS_CERT` and `TLS_KEY` (see [Deploying](/en/docs/deploy#https-without-a-proxy)). Then:

- cookies are `Secure` whatever the mode, and a request that came over the server's HTTPS is never redirected, whatever a client writes in `X-Forwarded-Proto`;
- the plain port of `redirect` answers nothing but a redirect to HTTPS (`308`) and the challenge files of a certificate tool: no route of the application is reachable in plain HTTP;
- the private key is read from its file by the server and never leaves it; a certificate or a key that cannot be used stops the server at startup;
- HTTP/2 and HTTP/3 have the limits a server needs (streams, header sizes, floods of resets, pings and settings; over QUIC, an address that must be proved under load and no 0-RTT): see [Deploying](/en/docs/deploy#http-2).

## The client's address behind a proxy

The rate limit counts requests **per address**, and `req.ip()` gives it to your handlers. By default it is the address of the connection: nothing a client writes can change it. Behind a proxy every connection comes from the proxy, and the visitor's address is in a header the proxy sets: say which one.

```rythme
app("Shop") |> settings({client_ip: :forwarded})
```

| `client_ip` | The address is read from |
|---|---|
| `:direct` | the connection (the default) |
| `:forwarded` | the last address of `X-Forwarded-For`, the one the nearest proxy added: your host's proxy, a load balancer, one Nginx |
| `:cloudflare` | `CF-Connecting-IP` |
| `:fly` | `Fly-Client-IP` |
| `"x-real-ip"` | the header of that name, holding one address |

Behind a proxy, always set `client_ip`: Facile does not guess it. Otherwise every visitor shares the proxy's address, and the rate limit counts them all together. When the header is missing or holds no address, the connection's address is used.

> Only name a proxy when the application can be reached **only** through it. Otherwise anyone can send the header and choose their address. This is why `X-Forwarded-For` is not believed by default, and why its first addresses, which the client may have written, are never read.

## The Content-Security-Policy

The Content-Security-Policy (CSP) tells the browser what a page may load and run: even if an attacker slips some HTML into a page, their script does not run. The policy of the shield (or of `mw.security_headers`) is written once, when the application is loaded, and sent with every response. Some responses need a little more, and get it for themselves only:

| Response | Policy |
|---|---|
| JSON, text, files, and the pages that write nothing inline | the policy of the middleware, as it is |
| An HTML file of a served folder (`assets`) that writes scripts itself (`<script>...</script>`) | the same policy, with the SHA-256 hash of each of its scripts in `script-src`, computed once for each version of the file |
| A `page` that writes code itself: `prefetch`, `prerender`, the registration of the service worker of `pwa`, a `<script>` of yours in `head: [...]` | the same policy, with the SHA-256 hash of each of these scripts in `script-src` |
| A response made with `with_csp(res "font-src https://fonts.example.com")` | the same policy, with these sources in their directives |
| A response that carries its own `Content-Security-Policy` header (`with_header`), and the Swagger UI page of `api_docs` | its own policy, in place of the middleware's |

```rythme
fn home(req) = page({title: "Home" prefetch: :hover} [h1("Hello")])  # its speculation rules are allowed, by their hash
fn data(req) = {ok: true}                                            # the policy written once

fn embed(req) = html("<p>Shown in a frame</p>") |> with_csp("frame-ancestors https://partner.example.com")
fn alone(req) = html("<p>Nothing else</p>") |> with_header("content-security-policy" "default-src 'none'")
```

- A hash allows one piece of code, byte for byte: nothing else inline can run, and the policy of the other responses is not weakened.
- A hash is never added to a directive that already says `'unsafe-inline'`: browsers would then ignore `'unsafe-inline'`, and the code is allowed already.
- A directive that your policy does not write starts from its `default-src` (`default-src 'self'` gives `script-src 'self' 'sha256-...'`); a policy that does not restrict scripts at all is left as it is.
- Without a security middleware, no policy is sent, and nothing is added.
- A policy written with `mw.headers({"content-security-policy": "..."})` is treated the same way.

`with_csp` and `page` name their sources in a header of the response, `x-facile-csp`, which the server reads and never sends: a middleware written in Rythme sees it on the response that `next` returns, and may leave it there.

## Authentication

```rythme
admin = app("Admin")
  |> on_get("/" dashboard)
  |> middleware(mw.basic_auth("admin" unwrap_or(env("ADMIN_PASSWORD") "")))

api = app("API")
  |> resource("/orders" orders)
  |> middleware(mw.bearer(unwrap_or(env("API_TOKEN") "")))

app("Site")
  |> mount("/admin" admin)
  |> mount("/api" api)
  |> on_get("/stats" stats [mw.basic_auth("admin" unwrap_or(env("ADMIN_PASSWORD") ""))])
```

Every path under `/admin` now asks for the user name and the password (the browser shows its box), every path under `/api` for the token; `/stats` alone asks too, and the rest of the site stays public. Read secrets from the environment (`env("ADMIN_PASSWORD")`, set by the host or in the `.env` file while you develop) rather than writing them in the code.

Secrets are compared in constant time. For several clients with a key each (`mw.api_key`), for a section kept to some addresses (`mw.ip_filter`) and for webhooks signed by their sender (`mw.signature`), see [Middlewares](/en/docs/middlewares#who-gets-in-addresses-hosts-keys).

### Sessions and accounts

For people rather than programs, `auth.accounts` gives the application its accounts: the pages to sign up, log in and choose a new password, `req.user()` in the handlers, and two middlewares, `auth.login_required` and `auth.admin_required`.

```rythme
app("Site")
  |> auth.accounts({admins: ["me@example.com"]})
  |> on_get("/dashboard" dashboard [auth.login_required])
  |> mount("/admin" admin |> middleware(auth.admin_required))
```

| | What protects it |
|---|---|
| Passwords | hashed with Argon2id (OWASP's parameters); an address without an account takes as long to refuse as a wrong password |
| Guessing | 5 failures per account and address (logins, reset requests, two-factor codes), then `429` with `Retry-After` for 15 minutes, counted by all the workers together, and by all the instances that share the database (the counters are in its [key-value store](/en/docs/authentication#how-it-protects-you)) |
| Sessions and logins | cookies signed with HMAC-SHA256 and `APP_KEY`, `HttpOnly`, `SameSite=Lax`, `Secure` in production and over the server's own HTTPS; a change of password ends every login |
| Reset links | signed, one hour, one use; the page answers the same whether the address has an account or not |
| Two-factor codes | TOTP (RFC 6238), with any authenticator app; the secret is encrypted in the database (XChaCha20-Poly1305), for the row of its user |
| Forms | those sent by another site are refused, as `mw.csrf` does, with or without the shield; `?next=` only takes a path of the site |
| The pages | `noindex`, no script, a Content-Security-Policy of their own |
| The table | `auth.users` never holds the hash of the password nor the two-factor secret |

Set `APP_KEY` in production (`openssl rand -base64 48`): without it a random key is drawn at each start, a warning says so, and sessions end when the server restarts. The whole of it is in [Authentication](/en/docs/authentication).
