# WebSocket

A WebSocket keeps a connection open in both directions, so the server can send messages at any time: chat, notifications, live dashboards, multiplayer games. Facile's engine speaks it itself: `on_ws(app path handler)` declares the route, and the handler says what to do with each event. This page builds an echo server, then a chat room, and covers the browser side, security, limits, deployment and testing.

## An echo server

```rythme
fn echo(event) = match event.type
  :message -> [ws.send("echo: {event.text}")]
  _ -> []
end

app("Echo")
  |> on_ws("/echo" echo)
```

The handler of a socket is a function of one **event**. It changes nothing itself: it returns the **list of what to do**, made with the functions of `ws`, and the server does it, in order. `[]` is nothing to do.

To try it, use [websocat](https://github.com/vi/websocat), a WebSocket client for the terminal:

```sh
facile dev
websocat ws://localhost:3000/echo
```

Type a line: the server answers `echo: ...`.

`on_ws` declares a `GET` route, with parameters like any route (`"/chat/:name"`), and `facile routes` shows it as `WS`. A plain HTTP request on that path (a browser opening the address) gets `426 Upgrade Required`.

## Events and actions

An event is a record:

| Field | Content |
|---|---|
| `event.type` | `:open` (the socket just opened), `:message` (a message arrived) or `:close` (the socket is over) |
| `event.text` | the text of a message (`""` otherwise) |
| `event.json()` | that text read as JSON: `Ok(value)` or `Err(message)` |
| `event.binary`, `event.data` | `true` and the bytes (a list of numbers from 0 to 255) for a binary message |
| `event.req` | the request of the handshake: `event.req.params`, `event.req.query`, `event.req.header("...")`, `event.req.cookie("...")`, `event.req.session()`, `event.req.user()`, `event.req.ip()` |
| `event.id` | the number of the socket: no other socket of the server has it |
| `event.rooms` | the rooms the socket is in |
| `event.code`, `event.reason` | for `:close`, why: the code the client gave (`1000` done, `1001` the page was left, `1005` none given), the one sent to it, or `1006` when the connection was lost |

Every socket gets one `:open`, then its messages, then one `:close`, whoever closed it.

What the handler returns is a list of these:

| Action | Effect |
|---|---|
| `ws.send(message)` | sends a message to the socket of the event: a text as it is, any other value as JSON |
| `ws.send_json(value)` | the same, always as JSON (a text is sent with its quotes) |
| `ws.send_binary(bytes)` | sends a binary message: `bytes("text")`, `[137 80 78 71]` |
| `ws.join(room)`, `ws.leave(room)` | puts the socket in a room, takes it out |
| `ws.broadcast(room message)` | sends a message to every socket of a room |
| `ws.close(code reason)` | closes the socket: `ws.close()`, `ws.close(4001 "kicked")` |

Pings are answered by the server, and messages sent in several frames arrive whole: the handler only sees messages.

### JSON messages

Messages are often JSON. `event.json()` reads one, and a record given to `ws.send` is sent as JSON:

```rythme
fn game(event) = match event.type
  :message -> match event.json()
    Ok(move) -> [ws.send({ok: true x: move.x y: move.y})]
    Err(e) -> [ws.send({ok: false error: e})]
  end
  _ -> []
end
```

## A chat room

Every message sent by one client is sent to all the others. A **room** is a name: sockets join it, and what is broadcast to it reaches them all.

```rythme
fn chat(event)
  name = event.req.params.name
  match event.type
    :open -> [ws.join("chat") ws.broadcast("chat" "* {name} joined")]
    :message -> [ws.broadcast("chat" "{name}: {event.text}")]
    :close -> [ws.broadcast("chat" "* {name} left")]
  end
end

app("Chat")
  |> on_ws("/chat/:name" chat)
```

Try it with two terminals: `websocat ws://localhost:3000/chat/ada` and `websocat ws://localhost:3000/chat/grace`.

How rooms work:

- A room exists as long as a socket is in it; there is nothing to create or delete. Name them as you like: `"chat"`, `"order:42"`, `"user:7"`.
- Actions are done in order: after `ws.join("chat")`, the broadcast of the same list reaches the newcomer too.
- A broadcast reaches the sender when it is in the room. `ws.broadcast("chat" text {except: event.id})` sends to all the others.
- A socket leaves its rooms when it closes. In its `:close` event it is still in them, to say goodbye, but it gets nothing itself.
- **Rooms are shared by the workers.** A socket lives on the worker that accepted it; a broadcast reaches the sockets of every worker, and all the sockets of a room get its messages in the same order.

## From an ordinary route: `ws.publish`

A page was saved, an order was paid: an ordinary route tells the sockets that follow it. `ws.publish(room message)` sends at once, from any handler, and returns how many sockets are in the room:

```rythme
fn follow(event) = match event.type
  :open -> [ws.join("order:{event.req.params.id}")]
  _ -> []
end

fn paid(req)
  ws.publish("order:{req.params.id}" {id: req.params.id state: "paid"})
  {ok: true}
end

app("Shop")
  |> on_ws("/orders/:id" follow)
  |> on_post("/orders/:id/paid" paid)
```

`ws.count(room)` tells how many sockets are in a room, on every worker (`{online: ws.count("chat")}`). A response that publishes or counts is never kept by the cache of pure responses.

`ws.broadcast` and `ws.publish` take the same message and the same options (`{except: id}`, `{binary: true}` for a list of bytes). The first is an action, for the list a socket's handler returns; the second acts at once, for everything else (`on_start`, a task, a route).

## Connecting from a page

### From an island

An [island](/en/docs/islands) lives on a socket with three effects: `ws_open(url to_message)`, `ws_send(message)` and `ws_close()`. Events arrive in `update`, through the function given to `ws_open`:

```rythme
# client/live.ry
type Message = Socket(event) | Typed(text) | Send

fn init(props) = with_effects({lines: [] draft: "" online: false} [ws_open("/chat/{props.name}" Socket)])

fn update(state message) = match message
  Socket(event) -> match event.type
    :open -> {..state online: true}
    :message -> {..state lines: state.lines + [event.text]}
    _ -> {..state online: false}
  end
  Typed(text) -> {..state draft: text}
  Send -> with_effects({..state draft: ""} [ws_send(state.draft)])
end

fn view(state) = div([
  p(if state.online then "online" else "connecting…")
  ul(state.lines.map(fn(line) = li(line)))
  form({on_submit: Send} [
    h("input" {name: "message" value: state.draft on_input: Typed})
    button("Send")
  ])
])

component = {name: "live" init update view}
```

```rythme
use client/live

fn home(req) = page({title: "Chat"} [
  h1("Chat")
  island(live.component {name: "guest"})
])
```

- The event is `{type text code reason}`, with the same three types as on the server.
- `"/chat/guest"` is on the page's own site, with `wss://` when the page came by `https://`; a whole `wss://...` address works too.
- **A connection that drops is opened again**, waiting longer each time (about 1 s, 2 s, 4 s... up to 30 s). The island gets `:close`, then `:open` when it is back: that is the moment to ask again for what it missed. `ws_close()` closes for good.
- `ws_send` takes a text, or any other value sent as JSON (read it on the server with `event.json()`, and in the island with `parse_json(event.text)`). What is sent before the socket is open leaves when it opens.
- An island has one socket; binary messages are for the server and other clients.

### From a script

The browser's own `WebSocket` works as everywhere, from a file of your `public/` folder:

```rythme
fn home(req) = page({title: "Chat" head: [h("script" {type: "module" src: "/chat.js"})]} [
  h1("Chat")
  ul({id: "log"})
  form({id: "send"} [h("input" {name: "message" autocomplete: "off"}) button("Send")])
])

app("Chat")
  |> on_get("/" home)
  |> on_ws("/chat/:name" chat)
  |> assets("/" "public")
```

```js
// public/chat.js
const log = document.querySelector("#log");
const form = document.querySelector("#send");
const scheme = location.protocol === "https:" ? "wss" : "ws";
const socket = new WebSocket(`${scheme}://${location.host}/chat/guest`);

socket.onmessage = (event) => {
  const item = document.createElement("li");
  item.textContent = event.data;
  log.append(item);
};

form.onsubmit = (event) => {
  event.preventDefault();
  socket.send(form.message.value);
  form.message.value = "";
};
```

### The page's policy

With `mw.shield()` or `mw.security_headers()`, the Content-Security-Policy says `connect-src 'self'`: a page may open sockets to its own site, and nothing else is needed. For a socket on another site, add it to the policy of the page that opens it:

```rythme
fn dashboard(req) = page({title: "Prices"} [h1("Prices") p("Live.")])
  |> with_csp("connect-src wss://prices.example.com")
```

(Some old browsers, old versions of Safari among them, do not read `'self'` as the site's own `wss://` address: name it the same way if you must serve them.)

## Security

The handshake is an ordinary `GET` request, so everything that guards requests guards it: the shield (firewall, robots, rate limit, bans), the middlewares of `mw`, your own middlewares, those of a group made with `mount`. A middleware that answers without calling `next` refuses the connection:

```rythme
fn members_only(req next) = match req.user()
  Some(_) -> next(req)
  None -> Err(:unauthorized)
end

live = app("Live")
  |> middleware(members_only)
  |> on_ws("/notifications" notify)

app("Site")
  |> mount("/live" live)      # ws://.../live/notifications
```

For one route, give them in its options: `on_ws(app "/me" mine {middlewares: [auth.login_required mw.rate_limit(30)]})`. What a middleware adds to the request (`next({..req member: m})`) is in `event.req` for every event.

### The page that asks

Browsers send the site's cookies with a handshake **from any page**, and the same-origin rules that protect ordinary requests do not apply to WebSocket. So Facile checks the `Origin` header itself: **by default, only the pages of the application's own address may open a socket** (`403` for the others). Programs that are not browsers (websocat, another server) send no `Origin` and are not concerned.

```rythme
app("Shop")
  |> on_ws("/chat/:name" chat)                                              # the application's own pages
  |> on_ws("/widget" widget {origins: ["https://shop.example.com" :same]})  # a partner's pages too
  |> on_ws("/public" feed {origins: :any})                                  # every site: nothing private there
```

The address compared is the one of the `Host` header: behind a proxy that changes it, name your site in `origins`.

### Who is there

`event.req` is the request of the handshake, read again at each event: with [accounts](/en/docs/authentication), `event.req.user()` is the user who is logged in, and `event.req.session()` the session.

```rythme
fn mine(event) = match event.type
  :open -> match event.req.user()
    Some(user) -> [ws.join("user:{user.id}") ws.send("hello {user.name}")]
    None -> [ws.close(4401 "log in first")]
  end
  _ -> []
end
```

A room per user (`"user:7"`) is how a route sends something to one person, on all their tabs: `ws.publish("user:{id}" notice)`. Browsers cannot add an `Authorization` header to a WebSocket: identify with the session cookie, or with a short-lived token in the query (`/live?token=...`, read with `event.req.query.token`).

### What handlers must still do

Messages come from clients: check them like the body of any request (`event.json()` gives `Err` for what is not JSON; the rules of a [model](/en/docs/orm) check a record). A handler that stops on an error closes its socket with the code `1011`, and the others go on.

## Limits

| Option of `on_ws` | Effect | When not given |
|---|---|---|
| `max_message: 65536` | the largest message, in bytes; a larger one closes the socket with `1009`, without being read | 1 MiB |
| `idle: 120` | a socket from which nothing arrived for that many seconds is closed (`1001`); `0` for never | 90 |
| `ping: 20` | a silent socket is sent a ping this often; browsers answer by themselves, and the answer counts as a sign of life; `0` for never | 30 |
| `max_connections: 500` | the most sockets open at once on the route; `503` beyond | 10,000 |
| `origins: [...]` | the sites whose pages may connect (see above) | the application's own address |
| `protocols: ["chat.v1"]` | the subprotocols the route speaks: the first one the client offers is chosen | none |
| `middlewares: [...]` | middlewares for this route only | none |

```rythme
app("Prices")
  |> on_ws("/prices" ticker {max_message: 65536 idle: 120 ping: 20 max_connections: 500})
```

Also:

- A socket is in at most 256 rooms, each named by at most 200 bytes.
- **A client that does not read** is not read either: its messages wait in its own connection, not in the server's memory. One that lets more than 4 MiB of a room's messages wait is closed.
- What a client may not send (frames that are not masked, texts that are not UTF-8, unknown frames) closes its socket with the code the protocol gives (`1002`, `1007`).

## In production

- **Over the server's own HTTPS** (`settings(app {tls: ...})`, see [Deploying](/en/docs/deploy#https-without-a-proxy)), sockets open with `wss://` on the same port, as they are. A browser that speaks HTTP/2 with the server opens a WebSocket on a second connection, in HTTP/1.1, by itself.
- **Your host's proxy** must support WebSocket (use `wss://` with your application's HTTPS address). Many proxies close a connection that stays silent for a minute: the pings of every 30 seconds keep it open, with nothing to write.
- **Behind Nginx**, the proxy must pass the upgrade, and the `Host` header for the origin check: `proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade"; proxy_set_header Host $host;`. Caddy does it by itself.
- **Restarts**: when the server stops (a deployment, `SIGTERM`), every socket gets its `:close` event and is closed with the code `1001`. Islands connect again by themselves; make your own scripts do the same, which they need anyway for network drops.
- **Several servers**: rooms live in the memory of one server, shared by its workers. With several containers or machines, a broadcast reaches the sockets of the server where it was made: keep such an application on one server, or send what must reach everyone through each server (a route called on each, a queue they all read).
- A WebSocket uses HTTP/1.1.

## Testing

A handler is a function, and actions are values: what it returns for an event can be read and compared (`echo({type: :message text: "hi"}) == [ws.send("echo: hi")]`). A test written in Rythme, run by `facile test` (see [Testing](/en/docs/testing)), does exactly that:

```rythme
# tests/echo_test.ry
use ../app as chat

test "the echo answers a message"
  assert_eq(chat.echo({type: :message text: "hi"}) [ws.send("echo: hi")])
  assert_eq(chat.echo({type: :open}) [])
end

test "a plain request is told to upgrade" = assert_eq(client.get("/echo").status 426)
```

`client` sends requests, not frames: it sees the handshake refused (`426`), and what a route answers after `ws.publish`.

For a whole conversation, start the application and talk to it:

```sh
facile dev
websocat ws://localhost:3000/chat/ada              # a socket in the terminal
curl -i http://localhost:3000/chat/ada             # 426: not a handshake
curl -i -H "Origin: https://evil.example" -H "Connection: Upgrade" -H "Upgrade: websocket" \
  -H "Sec-WebSocket-Version: 13" -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" \
  http://localhost:3000/chat/ada                   # 403: a page of another site
```

In a browser, the console does it too: `new WebSocket("ws://localhost:3000/echo")`.

## Next steps

- [WebAssembly islands](/en/docs/islands): the effects of a component.
- [Authentication](/en/docs/authentication): `req.user()`, `auth.login_required`.
- [Security](/en/docs/security): the shield in front of every handshake.
- [Deploying](/en/docs/deploy): Docker, a server of yours, a proxy in front.
