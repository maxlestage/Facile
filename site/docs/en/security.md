# Security

Facile is safe by default where it can be, and gives the rest in one line: `middleware(app mw.shield())`.

## What is always true

- **No SQL injection**: values are always parameters; table and field names are checked when the model is made.
- **No HTML injection**: every text of a view is escaped; `raw` is explicit, and `markdown` shows HTML as text and refuses `javascript:` links.
- **No response splitting**: a header holding a line break is refused.
- **No request smuggling**: a request with both `Content-Length` and `Transfer-Encoding: chunked` is refused; so are heads above 16 KB (431) and bodies that are too large (413).
- **No path traversal**: `assets` and `send_file` refuse `..`.
- **Slow clients** block nothing: a request must arrive whole within 30 seconds, an idle connection closes after 75.
- **WebSockets for your own pages**: a handshake goes through the shield and the middlewares like any request, and a page of another site cannot open a socket with your visitors' cookies (the `Origin` is checked; see [WebSocket](/en/docs/websocket)). Messages have a largest size, silent sockets are closed.
- **Safe cookies**: `HttpOnly`, `SameSite=Lax`, and `Secure` in production and whenever the server speaks HTTPS itself. Sessions and logins are signed: a cookie that was changed is ignored.
- **Quiet errors** in production: the details stay in the logs.

## `mw.shield()`

| Protection | Details |
|---|---|
| Web application firewall | SQL injections, XSS, path traversal, Log4Shell, command injections in the path and the query (decoded twice) |
| Robots | paths probed by scanners (`/.env`, `/.git`, `/wp-admin`, `*.php`...) and known attack tools |
| Headers | Content-Security-Policy, `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`, `Cross-Origin-Opener-Policy`, HSTS in production |
| CSRF | requests that write, sent by another site (`Sec-Fetch-Site`, `Origin`), are refused |
| Rate limit | 300 requests a minute per address, counted by all the workers together |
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
}))
```

| Option | Effect |
|---|---|
| `preset` | `:recommended` (the default), `:strict` or `:api`: see below |
| `without` | protections to leave out: `:waf`, `:block_bots`, `:security_headers`, `:csrf`, `:rate_limit`, `:compress`, `:request_id`, and those of the presets: `:https`, `:body_limit`, `:content_type`, `:auto_ban`, `:cookies` |
| `rate_limit` | the number of requests a minute per address |
| `body_limit` | refuses larger bodies (`413`) |
| `csp` | the Content-Security-Policy |
| `log` | `true`: prints a line for each request the shield refuses |

`mw.shield()` without options is unchanged. With `log: true`, each refusal shows which protection refused, the request, the status and the client's address:

```text
shield: waf refused GET /?q=%3Cscript%3E (403) from 203.0.113.9
shield: rate_limit refused GET / (429) from 203.0.113.9
```

### Presets

| Preset | For | Differences with the default shield |
|---|---|---|
| `mw.shield()` | websites and APIs used by browsers | — |
| `mw.shield({preset: :strict})` | sensitive sites | redirects `http://` to `https://` in production; an address refused 20 times within a minute (by the shield, or with `401`, `403`, `429` by your handlers) is refused for 15 minutes; 150 requests a minute; bodies of 1 MiB at most, and only JSON or forms (`415`); the firewall reads the headers too; `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cross-Origin-Embedder-Policy: require-corp` (images and scripts from other sites must allow it); cookies are `SameSite=Strict` unless `with_cookie` says otherwise |
| `mw.shield({preset: :api})` | JSON APIs used with tokens, not cookies | no CSRF check; JSON bodies only (`415`), of 1 MiB at most; a Content-Security-Policy that allows nothing; `Cache-Control: no-store`; `Referrer-Policy: no-referrer`; `X-Frame-Options: DENY` |

The options change a preset too: `mw.shield({preset: :strict without: [:https] rate_limit: 60})`.

## HTTPS

Behind Heroku's router, a proxy or a CDN, HTTPS is theirs: in production cookies are `Secure`, the shield sends HSTS (`Strict-Transport-Security`, one year), and `mw.https()` (part of the strict shield) redirects the requests the proxy says came in plain HTTP (`X-Forwarded-Proto: http`).

Without a proxy, the server speaks HTTPS itself, with TLS 1.2 and 1.3 and HTTP/2: `settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem" redirect: 80}})`, or `TLS_CERT` and `TLS_KEY` (see [Deploying](/en/docs/deploy#https-without-a-proxy)). Then:

- cookies are `Secure` whatever the mode, and a request that came over the server's HTTPS is never redirected, whatever a client writes in `X-Forwarded-Proto`;
- the plain port of `redirect` answers nothing but a redirect to HTTPS (`308`) and the challenge files of a certificate tool: no route of the application is reachable in plain HTTP;
- the private key is read from its file by the server and never leaves it; a certificate or a key that cannot be used stops the server at startup;
- HTTP/2 and HTTP/3 have the limits a server needs (streams, header sizes, floods of resets, pings and settings; over QUIC, an address that must be proved under load and no 0-RTT): see [Deploying](/en/docs/deploy#http-2).

## The client's address behind a proxy

The rate limit counts requests **per address**, and `req.ip()` gives it to your handlers. By default it is the address of the connection: nothing a client writes can change it. Behind a proxy every connection comes from the proxy, and the visitor's address is in a header the proxy sets: say which one.

```rythme
app("Shop") |> settings({client_ip: :heroku})
```

| `client_ip` | The address is read from |
|---|---|
| `:direct` | the connection (the default) |
| `:forwarded`, `:heroku` | the last address of `X-Forwarded-For`, the one the nearest proxy added: Heroku, Render, an AWS load balancer, one Nginx |
| `:cloudflare` | `CF-Connecting-IP` |
| `:fly` | `Fly-Client-IP` |
| `"x-real-ip"` | the header of that name, holding one address |

On **Heroku** nothing is to write: Facile sees it runs there (the `DYNO` variable) and reads the address the router adds. Elsewhere behind a proxy, set `client_ip`: otherwise every visitor shares the proxy's address, and the rate limit counts them all together. When the header is missing or holds no address, the connection's address is used.

> Only name a proxy when the application can be reached **only** through it. Otherwise anyone can send the header and choose their address. This is why `X-Forwarded-For` is not believed by default, and why its first addresses, which the client may have written, are never read.

## The Content-Security-Policy

The Content-Security-Policy (CSP) tells the browser what a page may load and run: even if an attacker slips some HTML into a page, their script does not run. The policy of the shield (or of `mw.security_headers`) is written once, when the application is loaded, and sent with every response. Some responses need a little more, and get it for themselves only:

| Response | Policy |
|---|---|
| JSON, text, files, and the pages that write nothing inline | the policy of the middleware, as it is |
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

Secrets are compared in constant time.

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
