# Streams and Server-Sent Events

Most responses are whole when the handler returns. Some are not: a live feed of orders, the progress of a long job, the lines of a report sent as they are made. Facile has two ways to send a body over time, on HTTP/1.1, HTTPS, HTTP/2 and HTTP/3 alike: **Server-Sent Events**, the events a browser listens to with `EventSource`, and **streams** of any bytes.

## Server-Sent Events in a room

```rythme
## Who connects joins the room of its shop, and is told so.
fn live(req) = [sse.join("orders:{req.params.shop}") sse.send({event: "hello" data: "connected"})]

## An ordinary route tells the room what happened.
fn pay(req) = do
  order = db.update(orders req.params.id {paid: true})?
  sse.publish("orders:{order.shop}" {event: "paid" data: order id: "{order.id}"})
  json(order)
end

app("Shop")
  |> on_sse("/shops/:shop/live" live)
  |> on_post("/orders/:id/pay" pay)
```

`on_sse(app path handler options)` declares a `GET` route (`facile routes` shows it as `SSE`). Its handler gets the request, with its parameters, headers, cookies and session, and returns the **list of what to do** when a client connects, made with `sse`:

| Action | Effect |
|---|---|
| `sse.join(room)` | puts the client in a room: it gets what is published there |
| `sse.send(event)` | sends an event to this client, now |

The connection then stays open. `sse.publish(room event)`, from any handler of any worker (a route after a `POST`, `on_start`, an `async fn`), sends an event to every client of the room, at once, and returns how many got it; `sse.count(room)` says how many clients a room has.

To refuse a client, the handler returns a response instead of a list: `Err(:forbidden)`, `problem(401 "log in first")`. The middlewares of the application and those of the route (`{middlewares: [auth.login_required]}`) run first, as for any route.

### Events

| Written | Sent |
|---|---|
| `"text"` | `data: text` (a text of several lines is several `data:` lines; the browser joins them) |
| `{event: "paid" data: order id: "42"}` | `event: paid`, `data: {"id":42,...}` (a `data` that is not a text is sent as JSON), `id: 42` |
| `{retry: 5000}` | how long the browser waits before it connects again, in milliseconds |
| `{comment: "hi"}` | `: hi`, which the browser ignores |
| any other value (a list, a record with other fields) | its JSON, as the data |

An `id` is sent back by the browser when it connects again, in the `Last-Event-ID` header: `req.header("last-event-id")` in the handler says where the client stopped, so it can be sent what it missed.

### Options

| Option | Effect |
|---|---|
| `{keep_alive: 15}` | a client that gets nothing for that many seconds gets a comment, so that proxies keep the connection open (15 when not given; `0`: never) |
| `{retry: 5000}` | sent to each client when it connects: the browser waits that long before it connects again |
| `{max_connections: 10000}` | the clients of the route, on every worker; past it, `503` with `Retry-After` |
| `{middlewares: [...]}` | middlewares of this route only |

## In the browser

```js
const source = new EventSource("/shops/7/live");
source.addEventListener("paid", (e) => show(JSON.parse(e.data)));
```

An island listens with the effect `sse_open(url to_message options)`: each event goes to `update` as `to_message({type event data id})`, where `type` is `:open`, `:message` or `:error`. Events without a name always come; those with one, when the options name them:

```rythme
type Message = Live(event)

fn init(props) = with_effects({paid: []} [sse_open("/shops/{props.shop}/live" Live {events: ["paid"]})])

fn update(state message) = match message
  Live(event) -> match event.type
    :message -> {..state paid: state.paid + [event.data]}
    _ -> state
  end
end
```

The browser connects again by itself when the connection drops (`:error` tells it once), sending the `id` of the last event. `sse_close()` stops listening. See [Islands](/en/docs/islands).

## Events made by a function: `sse.stream`

When the events come from the request itself (a countdown, the steps of a job), a function makes them one after the other:

```rythme
fn tick(n) = if n <= 10 then Some([{event: "tick" data: n} n + 1]) else None

fn countdown(req) = sse.stream(1 tick {every: 1000})

app("Clock") |> on_get("/countdown" countdown)
```

`sse.stream(state step options)`: `step(state)` gives `Some([event next_state])`, or `None` to end the response. The worker calls it when the client has taken the event before, and `{every: 1000}` waits at least that many milliseconds between two steps. Any route can return it, after its middlewares, like any response.

## Streams of bytes: `stream`

```rythme
fn row(page) = match db.all(orders |> order_by(:id) |> offset((page - 1) * 500) |> limit(500))
  [] -> None
  rows -> Some([rows.map(fn(r) = to_json(r) + "\n").join("") page + 1])
end

fn export(req) = stream(1 row {content_type: "application/x-ndjson"})
```

`stream(state step options)` is the same for any body: each piece is a text or bytes (a list of whole numbers from 0 to 255). `{content_type: ...}` (text when not given) and `{every: milliseconds}`. Over HTTP/1.1 the body is sent in chunks (`Transfer-Encoding: chunked`); over HTTP/2 and HTTP/3, in frames.

The step runs when the request is over: what it needs goes in the state (`stream({user: req.user() page: 1} step)`). A step that fails ends the body, and the server's log says why; the first step runs before the response leaves, so a function that fails at once gets an error response (`on_error` sees it).

## Limits and resources

- **The client decides the pace.** A step runs only when less than 64 kB wait for the client; an event published to a room waits for the client of each feed. A client that lets more than 4 MiB wait is given up: its connection ends, and `EventSource` connects again.
- **A client that leaves frees all it held**: its place in its rooms, its count in `max_connections`, the function of its stream. `sse.publish` no longer reaches it.
- **Idle connections**: a connection that writes nothing for 75 s is closed, like any connection. The comments of `keep_alive` keep the clients of `on_sse` and `sse.stream` alive; a `stream` that is quiet longer than that should send something.
- **When the server stops** (SIGTERM), every stream ends with its last piece, and the browsers connect again elsewhere.
- **HTTP/1.1**: a browser opens at most six connections to a site, and an `EventSource` keeps one. Over HTTP/2 and HTTP/3, they are streams of one connection, without that limit.
- **Behind a proxy**: Heroku's router passes the events as they come, and closes a connection silent for 55 s: `keep_alive` (15 s) stays below. Nginx needs `proxy_buffering off` (the responses say `X-Accel-Buffering: no`, which Nginx follows).
- **Compression**: `mw.compress` leaves these bodies as they are.

## In tests

```rythme
test "the countdown"
  events = client.get("/countdown").body
  assert(events.contains("event: tick\ndata: 10\n\n") "it reaches 10")
end

test "the room says hello"
  assert_eq(client.get("/shops/7/live").body "event: hello\ndata: connected\n\n")
end
```

In `facile test`, `client.get` on a stream gives its whole body (its function stepped to the end, without waiting for `every`), and on a route of `on_sse`, what the client is sent when it connects.
