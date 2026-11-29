# WebAssembly islands

An **island** is an interactive component written in Rythme. The server computes its first view and sends it as HTML (fast to show, readable by search engines); then the Rythme interpreter, **compiled to WebAssembly**, brings it to life in the browser. The rest of the page sends no code.

## A component

A component is a file of `client/` that ends with `component = {name init update view}`:

```rythme
# client/compteur.ry

fn init(props) = {n: props.depart}

fn update(state message) = match message
  :plus -> {..state n: state.n + 1}
  :minus -> {..state n: state.n - 1}
end

fn view(state) = div({class: "counter"} [
  button({on_click: :minus} "−")
  strong([state.n])
  button({on_click: :plus} "+")
])

component = {name: "compteur" init update view}
```

This is the Elm architecture: a **state** (a value), **messages**, `update` that computes the new state, `view` that shows it. Nothing changes in place.

Rythme has a function `update` of its own (`update(record key default function)`, for records and dicts). In the file of a component, `update` is the component's: `facile check` says nothing about it.

## Putting it in a page

```rythme
use client/compteur

fn home(req) = page({title: "Counter"} [
  h1("A counter")
  island(compteur.component {depart: 10})
])
```

`island(component props)` calls `init(props)` and `view` on the server, and puts a `<facile-island>` element with the props as JSON. In the browser, `facile.js` loads `facile.wasm` (once for the whole page, cached), the component's file, and takes over when the island is about to be seen.

## Events

| Attribute | Message given to `update` |
|---|---|
| `on_click: :plus` | `:plus` |
| `on_input: Typed` | `Typed(text)`: the function gets the value of the field |
| `on_change: Picked` | `Picked(value)` (a checkbox gives `"true"` or `"false"`) |
| `on_submit: Send` | `Send`; with a function, it gets the fields of the form as a record |
| `on_keydown: Key` | `Key("Enter")` |

Messages can be symbols, lists, or the values of a type of yours:

```rythme
type Message = Typed(text) | Add | Remove(id)
```

After each message, Facile compares the new view with the old one and changes only what changed in the page.

## Effects

`init` and `update` can ask the browser for effects with `with_effects(state effects)`, where `effects` is a list. The result of an effect comes back to `update` as a message.

```rythme
type Message = Loaded(result) | Add | Added(result) | Tick

fn init(props) = with_effects({tasks: [] error: None} [fetch_json("/api/tasks" Loaded)])

fn update(state message) = match message
  Loaded(Ok(tasks)) -> {..state tasks: tasks}
  Loaded(Err(e)) -> {..state error: Some(e)}
  Add -> with_effects(state [send_json(:post "/api/tasks" {title: "New"} Added)])
  Added(Ok(t)) -> {..state tasks: [t] + state.tasks}
  Added(Err(e)) -> {..state error: Some(e)}
  Tick -> with_effects(state [after(1000 Tick)])
end
```

| Effect | What it does |
|---|---|
| `fetch_json(url F)` | `GET`; then `F(Ok(value))` or `F(Err(message))` |
| `send_json(:post url body F)` | `POST`, `PUT`, `PATCH`, `DELETE` with a JSON body |
| `after(ms message)` | the message after that delay |
| `save(key value)` | keeps a value in the browser (`localStorage`) |
| `load(key F)` | `F(Some(value))` or `F(None)` |
| `navigate(url)` | goes to another page |
| `focus("#field")` | puts the focus on an element |
| `ws_open(url F)` | opens the island's WebSocket; then `F({type text code reason})` at each event |
| `ws_send(message)` | sends a message on that socket: a text as it is, any other value as JSON |
| `ws_close()` | closes it for good |
| `query(key url F options)` | data shared by the islands of the page, under a key: `F(Ok(value))` now when the page has it, and again each time it changes (see [Sharing data](#sharing-data-between-islands)) |
| `mutate(:post url body F options)` | sends a change like `send_json`, then fetches again the queries named by `{invalidates: [...]}` |
| `invalidate(keys)` | fetches again the queries whose key starts with a key (or one of a list) |
| `set_query(key value)` | replaces the data of a query at once, in every island that shows it |
| `drop_query(key)` | the island stops showing the data of a key |
| `watch(key F)` | follows a value kept by `save`: `F(Some(value))` or `F(None)` now, and each time it is saved (see [A state kept in the browser](#a-state-kept-in-the-browser)) |
| `push3d(id impulse)` | pushes a body of the island's 3D scene (see [3D in an island](/en/docs/3d)) |

On the server, for the first view, effects are left out: only the state counts.

A list of one effect that takes one argument needs a comma before it: `with_effects(state, [navigate("/done")])`. Without the comma, Rythme reads `state [x]` as the element `x` of `state`; `facile check` says so (`with_effects` takes 2 arguments).

## Sharing data between islands

Each island has its own state. When two of them show the same data (a list and the number of its lines, a cart and its badge), `query` gives them one copy of it, kept in the page under a **key**: one request for all the islands that ask for that key, and the same value everywhere.

```rythme
# client/tasks.ry
type Message = Loaded(result) | Typed(text) | Add | Added(result)

fn init(props) = with_effects({tasks: [] draft: "" error: ""} [query("tasks" "/api/tasks" Loaded)])

fn update(state message) = match message
  Loaded(Ok(tasks)) -> {..state tasks: tasks error: ""}
  Loaded(Err(e)) -> {..state error: e}
  Typed(text) -> {..state draft: text}
  Add -> with_effects({..state draft: ""} [mutate(:post "/api/tasks" {title: state.draft} Added {invalidates: ["tasks"]})])
  Added(Ok(_)) -> state
  Added(Err(e)) -> {..state error: e}
end

fn view(state) = section([
  form({on_submit: Add} [
    h("input" {name: "title" value: state.draft on_input: Typed})
    button("Add")
  ])
  p({class: "error"} state.error)
  ul(state.tasks.map(fn(task) = li(task.title)))
])

component = {name: "tasks" init update view}
```

```rythme
# client/count.ry: the same data, under the same key, in another island.
type Message = Loaded(result)

fn init(props) = with_effects({count: "…"} [query("tasks" "/api/tasks" Loaded {stale: 30})])

fn update(state message) = match message
  Loaded(Ok(tasks)) -> {count: "{tasks.size}"}
  Loaded(Err(_)) -> {count: "?"}
end

fn view(state) = span({class: "badge"} state.count)

component = {name: "count" init update view}
```

Both islands are on the page; the browser sends **one** `GET /api/tasks`, and both get `Loaded(Ok(tasks))`. When the form adds a task, `mutate` sends it; once the server accepted it, the queries whose key starts with `"tasks"` are fetched again, and both islands get the new list. Nothing to pass from one island to the other.

- **The function stays.** `Loaded` is called each time the data of the key changes: the first answer, a new answer after a change, `set_query`. A request that fails gives `Loaded(Err(message))` to every island that shows the key; the data already there is kept.
- **From the cache first.** An island that asks for a key the page already has (it woke up later, or another island asked first) gets the data at once, then the page fetches it again behind and tells everyone. With `{stale: 30}`, data less than 30 seconds old is good enough: no request.
- **Keys are written like paths**: `"tasks"`, `"tasks/7"`, `"users/7/posts"`. `invalidate("tasks")` and `{invalidates: ["tasks"]}` reach every key that starts with `"tasks"`: a prefix names a family. Only the queries an island still shows are fetched again; the others are fetched the next time they are asked for.
- **The address goes with the key**: one key, one address. Two lists filtered differently are two keys (`"tasks?done=true"`).
- **An island shows a key until it says otherwise.** An island that goes from one key to another (the pages of a list, a filter) drops the first one, so that it is no longer told about it, nor fetched again for it: `[drop_query("tasks?page=1") query("tasks?page=2" "/api/tasks?page=2" Loaded)]`.

| Effect | Use it to |
|---|---|
| `query(key url F)` | show shared data; `{stale: seconds}` as a fourth argument keeps it that long without asking again |
| `mutate(method url body F {invalidates: [keys]})` | send a change (`:post`, `:put`, `:patch`, `:delete`); `F(Ok(answer))` or `F(Err(message))`, then the stale queries are fetched again. A change that fails invalidates nothing |
| `invalidate(keys)` | fetch again now: a "Refresh" button, a message from a [socket](#living-on-a-socket) that says the data changed |
| `set_query(key value)` | put data in place at once everywhere, before the server answered: an optimistic update, followed by the `mutate` that makes it true |
| `drop_query(key)` | stop showing a key: this island is no longer told when its data changes |

```rythme
  Refresh -> with_effects(state, [invalidate("tasks")])
  Add -> with_effects({..state draft: ""} [
    set_query("tasks" state.tasks + [{id: 0 title: state.draft}])
    mutate(:post "/api/tasks" {title: state.draft} Added {invalidates: ["tasks"]})
  ])
```

The data lives in the page: it is gone when the visitor leaves it. `fetch_json` and `send_json` stay what they were, for data only one island reads.

## A state kept in the browser

`save(key value)` keeps a value in the browser (`localStorage`, as JSON); `load(key F)` reads it once. `watch(key F)` **follows** it: `F(Some(value))` or `F(None)` now, then again each time an island of the page saves that key, and each time another tab of the same site does. A cart, a theme, a draft: a state shared by several islands, which survives the page.

```rythme
# client/basket.ry: the button of a product page.
type Message = Cart(saved) | Add

fn init(props) = with_effects({items: [] product: props.product} [watch("cart" Cart)])

fn update(state message) = match message
  Cart(Some(items)) -> {..state items: items}
  Cart(None) -> {..state items: []}
  Add -> with_effects(state [save("cart" state.items + [state.product])])
end

fn view(state) = button({on_click: Add} "Add to cart")

component = {name: "basket" init update view}
```

```rythme
# client/badge.ry: the number of things in the cart, in the menu.
type Message = Cart(saved)

fn init(props) = with_effects({count: 0} [watch("cart" Cart)])

fn update(state message) = match message
  Cart(Some(items)) -> {count: items.size}
  Cart(None) -> {count: 0}
end

fn view(state) = span({class: "badge"} "{state.count}")

component = {name: "badge" init update view}
```

The island that saves does not change its own state: `save` writes, and `watch` tells every island that follows the key, this one included. The value stays in the browser: the server never sees it unless an island sends it (`send_json`, `mutate`). On the server, for the first view, the cart is what `init` says (empty here): a value kept in the browser is only known there.

## 3D

The view of an island can hold a `scene3d({camera lights meshes})`: a 3D scene described as data, drawn in a `<canvas>` with WebGL 2, with physics for the meshes that have a mass. It has its own page: [3D in an island](/en/docs/3d).

## Living on a socket

With `ws_open`, an island gets what the server sends, when it sends it: the messages of a chat, a price that moves, a notification. Each event of the socket goes to `update` through the function given to `ws_open`, as a record `{type text code reason}` where `type` is `:open`, `:message` or `:close`:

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

- The address is a path of the site (`"/chat/ada"`, opened with `wss://` when the page came by `https://`) or a whole `ws://` or `wss://` address.
- A connection that drops is **opened again by itself**, waiting longer each time (about 1 s, 2 s, 4 s... up to 30 s): the island gets `:close` (with the `code` and the `reason`), then `:open` when it is back. `ws_close()` closes for good.
- `ws_send` before the socket is open is not lost: the message leaves when it opens. A JSON message is read with `parse_json(event.text)`.
- An island has one socket: `ws_open` again closes the first one.

The server side (`on_ws`, rooms, who may connect) is on the [WebSocket](/en/docs/websocket) page.

## What runs in the browser

A component runs in the same Rythme as the server: the same library, views, effects, and `evaluate(code)` (which runs a Rythme program apart: that is how the try-it box of the home page works). What only makes sense on the server (`db`, routes) is not there: `facile check` says so before anything runs.

A component fits in one file. The WebAssembly module weighs about 1.8 MB compressed (5.3 MB before compression; less when it is built with `wasm-opt`, which `scripts/build-wasm.sh` uses when it is installed): it is the whole Rythme interpreter, with its error messages in six languages, loaded once and kept in the cache. The 3D of `scene3d` is a second module (about 0.7 MB compressed), loaded only by the pages that have a scene.
