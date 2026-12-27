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

`req.ip()` is the address of the connection. Behind a proxy that is the proxy's address: name the proxy with `settings(app {client_ip: :forwarded})` (or `:cloudflare`, `:fly`) and `req.ip()` is the visitor's, read from the header that proxy sets. See [Security](/en/docs/security).

As any `value.name()` of Rythme, these are also functions of their name: `req.ip()` is `ip(req)`, `req.cookie("theme")` is `cookie(req "theme")`. `facile check` knows them all, inside a text too (`"Hello {req.ip()}"`); a name it does not know after the dot is a warning (`W005`), with the closest name it knows.

## Bytes and files

`req.body()` is the body read as text. `req.bytes()` is the body as it came, whatever it holds (an image, a PDF, a signed webhook): a list of bytes, whole numbers from 0 to 255, the same value Rythme's `bytes("text")` gives and WebSocket's `ws.send_binary` takes. `binary(bytes type)` sends bytes back as they are:

```rythme
fn thumbnail(req) = binary(req.bytes() "image/png")
```

A form that carries files is sent by the browser with `enctype="multipart/form-data"`. `req.multipart()` reads it: `Ok({fields files})`, where `fields` is a record of the fields that are not files (as `req.form()` gives them) and `files` the list of the files.

| Field of a file | Value |
|---|---|
| `file.name` | the name of the field of the form (`<input type="file" name="photo">`) |
| `file.filename` | the name the browser gave, without any folder (`plage.png`): the visitor's, never a path to trust |
| `file.content_type` | its media type, as the browser said it (`image/png`), or guessed from its name |
| `file.size` | its size, in bytes |
| `file.save(path)` | writes it under a path of the application's folder (its folders are made): `Ok(path)` or `Err(message)` |
| `file.bytes()` | its bytes; `file.body()` its content as text |

```rythme
fn upload_page(req) = page({title: "A photo"} [
  form({method: "post" action: "/photos" enctype: "multipart/form-data"} [
    h("input" {type: "text" name: "caption"})
    h("input" {type: "file" name: "photo" accept: "image/*"})
    button("Send")
  ])
])

fn add_photo(req)
  sent = req.multipart({max_file: 5000000 max_files: 1})?
  match sent.files
    [photo] -> do
      # A name of ours: the browser's is the visitor's.
      path = photo.save("uploads/{uuid()}.png")?
      send_file(path) |> with_header("content-type" photo.content_type)
    end
    _ -> problem(422 "choose a photo")
  end
end

app("Photos")
  |> on_get("/photos/new" upload_page)
  |> on_post("/photos" add_photo)
```

What does not fit is refused before the handler goes further, with `?`: `415` when the request is not such a form, `400` when it cannot be read (no boundary, a part cut short or without a name), `413` past a limit. The limits are options, under the body limit of the application (8 MiB by default, `settings(app {body_limit: 20000000})` to raise it): `{max_file: 5000000}` (the largest file, in bytes; the body limit when not given), `{max_files: 20}`, `{max_parts: 100}` and `{max_field: 1048576}` (the largest field that is not a file). A file is read where it is in the body of its request: `save` copies it once, and is only possible while that request is answered. `file.bytes()` makes a list of numbers, one per byte: for a large file, prefer `save`. To keep the bytes in the database, a field of kind `:binary` takes them, the file itself too: `db.insert(photos {caption: sent.fields.caption image: photo})`; `binary(row.image "image/png")` sends them back. `binary(photo photo.content_type)` sends a file of the form back as it came.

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
binary(req.bytes() "image/png")              # bytes, as they are
no_content()                                 # 204
problem(422 "the title is missing")         # {"error": "the title is missing"} and 422

json(products)
  |> with_header("cache-control" "public, max-age=60")
  |> with_cookie("seen" "yes" {max_age: 86400 same_site: "lax"})
```

`send_file` reads a large file in pieces as the client takes them, answers `Range` requests (`206`) and `If-Modified-Since` (`304`), and gives its `Last-Modified`, its `ETag` and `Accept-Ranges` (see [Static files](/en/docs/routes#static-files)).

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
| bytes | `binary(bytes "image/png")` |
| a body made over time | `stream(state step)`, `sse.stream(state step)`, a route of `on_sse` (see [Streams and Server-Sent Events](/en/docs/streaming)) |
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

## A program in another language

`ask` sends a value to a program in any language and reads its answer, both in JSON; `run` starts a program and gives what it writes. The program starts in the application's folder:

```rythme
fn mean(req)
  numbers = req.json()?
  ask("mean.py" numbers {seconds: 5})
end
```

```python
# mean.py
import json, sys
numbers = json.load(sys.stdin)
print(json.dumps(sum(numbers) / len(numbers)))
```

No shell reads the command: what a visitor sends cannot start anything else. Give `seconds`: the worker waits for the program, and without a limit a program that never ends holds it.

## The cache of purity

A Rythme function **changes nothing outside of it**: for the same arguments, it gives the same result as long as it reads nothing of the world. Facile builds on it: when the response to a `GET` read nothing but its path and its query — no header, no cookie, no database, no clock, no file — it is kept and given again as it is to the next requests, in tens of nanoseconds.

Nothing to declare: Facile watches what the handler reads. As soon as it calls `req.header`, `req.session`, `req.user`, `db.all`, `now()`, `random()`, `uuid()`, `read` (a file or a web address, as in REBOL), `read_file`, `http_get`, `run`, `ask`..., its response is not kept. To do without it entirely:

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

A service may be slow, or never answer. `await_for(task seconds)` waits at most this long, then stops the task and gives `Err(message)`; `await_first(tasks)` takes the first answer and stops the others:

```rythme
fn home(req) = match await_for(weather("Paris") 2)
  Ok(Ok(report)) -> {paris: report}
  _ -> {paris: "unavailable"}
end
```

A task can also give its values one by one, through a channel: `send` puts one in it, `for ... in` takes them while the task works, and `close` says that it is over:

```rythme
async fn reports(cities out) = do
  for city in cities do send(out await(weather(city)))
  close(out)
end

fn home(req) = do
  out = channel()
  reports(["Paris" "Lyon"] out)
  good = 0
  for report in out do if is_ok(report) then good += 1
  {received: good}
end
```

A task gets copies of its arguments and can use Facile's functions and the database, like the handler. A response that awaited a task or used a channel is never kept by the cache of purity: Facile cannot see what the task read.
