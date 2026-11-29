# Requests and responses

## The request

A handler gets a record:

| Field | Value |
|---|---|
| `req.method` | `:get`, `:post`, `:put`, `:patch`, `:delete`... |
| `req.path` | the path, without the query (`/products/42`) |
| `req.params` | the path parameters: `req.params.id` |
| `req.query` | the URL parameters: `?page=2` gives `req.query.page`, a text |

And functions to read the rest:

```rythme
fn info(req) = {
  agent: req.header("user-agent")        # Some(text) or None
  theme: req.cookie("theme")             # Some(text) or None
  ip: req.ip()                           # the client's address
}

fn create(req) = match req.json()         # Ok(value) or Err(message)
  Ok(data) -> json(data 201)
  Err(e) -> problem(400 e)
end

fn form_sent(req) = do
  fields = req.form()                     # a record: fields.email
  "Thanks, {unwrap_or(get(fields "name") "stranger")}!"
end
```

`req.body()` gives the body as text. JSON is read straight into Rythme values: objects become records, `null` becomes `None`.

`req.session()` is the visitor's session, a record kept in a signed cookie (or on the server, with `settings(app {session: {store: :kv}})`), and `req.user()` the user who is logged in, once the application has accounts: see [Authentication](/en/docs/authentication).

`req.ip()` is the address of the connection. Behind a proxy that is the proxy's address: name the proxy with `settings(app {client_ip: :heroku})` (or `:forwarded`, `:cloudflare`, `:fly`) and `req.ip()` is the visitor's, read from the header that proxy sets. On Heroku this is done for you. See [Security](/en/docs/security).

As any `value.name()` of Rythme, these are also functions of their name: `req.ip()` is `ip(req)`, `req.cookie("theme")` is `cookie(req "theme")`. `facile check` knows them all, inside a text too (`"Hello {req.ip()}"`); a name it does not know after the dot is a warning (`W005`), with the closest name it knows.

## What a handler returns

| Returned value | Response |
|---|---|
| a text | `200`, `text/plain` |
| a view (`div(...)`) | `200`, HTML |
| `page(...)` | a whole HTML document |
| a record, a list, a number | `200`, JSON |
| `Ok(x)`, `Some(x)` | the response of `x` |
| `None` | `404` |
| `Err(:not_found)`, `Err(:forbidden)`... | the matching status, as JSON |
| `Err({status: 422 ...})` | that status, and the record as JSON |
| `Err("message")` | `400` and `{"error": "message"}` |
| `()` | `204`, without a body |

Errors are values: Rythme's `?` operator carries an `Err` up to the response.

```rythme
fn finish(req) = do
  task = db.update(tasks req.params.id {done: true})?   # Err(:not_found) becomes 404
  json(task)
end
```

## Building a response

```rythme
html("<p>Hello</p>")                         # HTML, or a view
json({ok: true} 201)                        # JSON, with a status
"Not here" |> status(404)                    # any response, another status
redirect("/login")                           # 303 See Other (301, 302, 307, 308 too)
send_file("reports/march.pdf")               # a file, with its media type
send_file("files/invoice-42.pdf" {download: "invoice.pdf"})   # saved by the browser under that name
send_file(req.params.path {root: "uploads"})  # a path from the request, kept inside a folder (404 otherwise)
no_content()                                 # 204
problem(422 "the title is missing")         # {"error": "the title is missing"} and 422

json(products)
  |> with_header("cache-control" "public, max-age=60")
  |> with_cookie("seen" "yes" {max_age: 86400 same_site: "lax"})
```

`with_cookie` sets `HttpOnly` and `SameSite=Lax` by default, and `Secure` in production and over the server's own HTTPS; `with_cookie(res "session" "" {max_age: 0})` deletes a cookie. A header cannot hold a line break: Facile refuses it.

| Response | Written |
|---|---|
| text, with a status | `"queued" \|> status(202)` |
| JSON | a record or a list, or `json(value 201)` |
| HTML | a view, `page(...)`, or `html(text)` |
| only a status | `no_content()`, `"" \|> status(202)` |
| an error | `problem(422 "the title is missing")`, `Err(:forbidden)` |
| a redirection | `redirect(url)`, `redirect(url 301)` |
| a file | `send_file(path)` |
| a download | `send_file(path {download: "name.pdf"})` |
| a header, a cookie | `with_header(res name value)`, `with_cookie(res name value options)` |
| a session | `with_session(res {cart: [1 2]})`, `clear_session(res)` (see [Authentication](/en/docs/authentication)) |

| Redirection | Status | Use it |
|---|---|---|
| `redirect(url)` | `303 See Other` | after a form |
| `redirect(url 302)` | `302 Found` | a temporary redirection |
| `redirect(url 307)` | `307 Temporary Redirect` | temporary, the method and the body are kept |
| `redirect(url 301)` | `301 Moved Permanently` | a page that moved for good |
| `redirect(url 308)` | `308 Permanent Redirect` | for good, the method and the body are kept |

There is one function for every code: Paquets' `Redirect::to` is `redirect(url 302)`, `Redirect::see_other` is `redirect(url)`, `Redirect::temporary` is `redirect(url 307)` and `Redirect::permanent` is `redirect(url 301)`. Another code is an error that says which ones exist (`a redirection is 301, 302, 303, 307 or 308`).

## The cache of purity

Rythme is **purely functional**: a function always gives the same result for the same arguments. Facile builds on it: when the response to a `GET` read nothing but its path and its query — no header, no cookie, no database, no clock, no file — it is kept and given again as it is to the next requests, in tens of nanoseconds.

Nothing to declare: Facile watches what the handler reads. As soon as it calls `req.header`, `req.session`, `req.user`, `db.all`, `now()`, `random()`, `uuid()`, `read` (a file or a web address, as in REBOL), `read_file`, `http_get`..., its response is not kept. To do without it entirely:

```rythme
app("Site") |> settings({cache: false})
```

## At the same time: `async fn` and `await`

A handler that needs several slow things (web services, queries) can start them all at once and wait for all of them: each `async fn` runs on another core, so the response takes about as long as the slowest one, not their sum.

```rythme
async fn weather(city) = http_get("https://wttr.in/{city}?format=3")

fn home(req) = do
  [paris lyon] = await_all([weather("Paris") weather("Lyon")])
  {paris: paris lyon: lyon}
end
```

A task gets copies of its arguments and can use Facile's functions and the database, like the handler. A response that awaited a task is never kept by the cache of purity: Facile cannot see what the task read.
