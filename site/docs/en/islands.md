# WebAssembly islands

An **island** is an interactive component written in Rythme. The server computes its first view and sends it as HTML (fast to show, readable by search engines); then the Rythme interpreter, **compiled to WebAssembly**, brings it to life in the browser. The rest of the page sends no code.

## A component

A component is a file of `client/` that ends with `component = {name init update view}`:

```rythme
# client/counter.ry

fn init(props) = {n: props.start}

fn update(state message) = match message
  :plus -> {..state n: state.n + 1}
  :minus -> {..state n: state.n - 1}
end

fn view(state) = div({class: "counter"} [
  button({on_click: :minus} "−")
  strong([state.n])
  button({on_click: :plus} "+")
])

component = {name: "counter" init update view}
```

This is the Elm architecture: a **state** (a value), **messages**, `update` that computes the new state, `view` that shows it. Nothing changes in place.

Rythme has a function `update` of its own (`update(record key default function)`, for records and dicts). In the file of a component, `update` is the component's: `facile check` says nothing about it.

## Putting it in a page

```rythme
use client/counter

fn home(req) = page({title: "Counter"} [
  h1("A counter")
  island(counter.component {start: 10})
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
| `save(key value)` | keeps a value in the browser (`localStorage`; `{storage: :session}` for the tab's `sessionStorage`) |
| `load(key F)` | `F(Some(value))` or `F(None)` |
| `navigate(url)` | goes to another page; `navigate(url {reload: false})` changes the address without loading one (see [An application in one island](#an-application-in-one-island)) |
| `location(F)` | follows the address of the page: `F({path query hash url})` now, and at each change made without loading a page |
| `focus("#field")` | puts the focus on an element |
| `ws_open(url F)` | opens the island's WebSocket; then `F({type text code reason})` at each event |
| `ws_send(message)` | sends a message on that socket: a text as it is, any other value as JSON |
| `ws_close()` | closes it for good |
| `sse_open(url F options)` | listens to Server-Sent Events; then `F({type event data id})` at each event (`{events: ["paid"]}` for the events with a name) |
| `sse_close()` | stops listening |
| `query(key url F options)` | data shared by the islands of the page, under a key: `F(Ok(value))` now when the page has it, and again each time it changes (see [Sharing data](#sharing-data-between-islands)) |
| `mutate(:post url body F options)` | sends a change like `send_json`, then fetches again the queries named by `{invalidates: [...]}` |
| `invalidate(keys)` | fetches again the queries whose key starts with a key (or one of a list) |
| `set_query(key value)` | replaces the data of a query at once, in every island that shows it |
| `drop_query(key)` | the island stops showing the data of a key |
| `watch(key F)` | follows a value kept by `save`: `F(Some(value))` or `F(None)` now, and each time it is saved (see [A state kept in the browser](#a-state-kept-in-the-browser)) |
| `browser.save(collection record F)`, `browser.find`, `browser.all`, `browser.watch`, `browser.delete`, `browser.clear` | records kept in the browser, in IndexedDB (see [Records kept in the browser](#records-kept-in-the-browser)) |
| `push3d(id impulse)` | pushes a body of the island's 3D scene (see [3D in an island](/en/docs/3d)) |

On the server, for the first view, effects are left out: only the state counts.

Rythme first reads what is inside brackets as if it had commas: there, a list of one element right after a value is an index of that value (`state [x]` is `state[x]`). As soon as something else in the same brackets is written without commas (`f(a b)`, a record of two fields), it reads them all without commas, and the list is the next argument. So `with_effects(state, [navigate("/done")])` needs its comma, and `with_effects(state [after(500 Tick)])` does not: `rythme fmt` keeps the comma where it is needed and removes it elsewhere. `facile check` says when a list is read as an index (here also because `with_effects` would get 1 argument instead of 2).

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

**For the tab only.** With `{storage: :session}` as their last argument, `save`, `load` and `watch` use the tab's `sessionStorage`: the value survives a reload, and goes when the tab is closed; another tab of the site starts without it. A draft, a step of a form, a filter:

```rythme
# client/draft.ry
type Message = Kept(saved) | Typed(text)

fn init(props) = with_effects({text: ""} [watch("draft" Kept {storage: :session})])

fn update(state message) = match message
  Kept(Some(text)) -> {text: text}
  Kept(None) -> {text: ""}
  Typed(text) -> with_effects({text: text} [save("draft" text {storage: :session})])
end

fn view(state) = h("input" {name: "draft" value: state.text on_input: Typed})

component = {name: "draft" init update view}
```

The key `"draft"` of the tab and the key `"draft"` of the site (`localStorage`, the default, `{storage: :local}`) are two different values.

## Records kept in the browser

For more than a few values (notes, a list to read offline, a basket of hundreds of lines), `browser` keeps **records** in **collections**, in the browser's IndexedDB: a database of the visitor, far larger than `localStorage`, that works without the network. Each record of a collection has an `id`, given by the browser when it has none: 1, 2, 3... in each collection.

```rythme
# client/notes.ry
type Message = Typed(text) | Add | Saved(result) | Listed(result) | Toggle(note) | Remove(id)

fn init(props) = with_effects({notes: [] draft: "" error: ""} [browser.watch("notes" Listed {order_by: [:id :desc]})])

fn update(state message) = match message
  Typed(text) -> {..state draft: text}
  Add -> with_effects({..state draft: ""} [browser.save("notes" {text: state.draft done: false} Saved)])
  Saved(Ok(_)) -> state
  Saved(Err(e)) -> {..state error: e}
  Listed(Ok(notes)) -> {..state notes: notes}
  Listed(Err(e)) -> {..state error: e}
  Toggle(note) -> with_effects(state [browser.save("notes" {..note done: not note.done})])
  Remove(id) -> with_effects(state [browser.delete("notes" id)])
end

fn line(note) = li({class: if note.done then "done" else "open"} [
  span(note.text)
  button({on_click: Toggle(note)} "Done")
  button({on_click: Remove(note.id)} "Delete")
])

fn view(state) = section([
  form({on_submit: Add} [
    h("input" {name: "text" value: state.draft on_input: Typed})
    button("Add")
  ])
  p({class: "error"} state.error)
  ul(state.notes.map(line))
])

component = {name: "notes" init update view}
```

```rythme
# client/pending.ry: how many are not done, in another island.
type Message = Listed(result)

fn init(props) = with_effects({count: 0} [browser.watch("notes" Listed {where: {done: false}})])

fn update(state message) = match message
  Listed(Ok(notes)) -> {count: notes.size}
  Listed(Err(_)) -> state
end

fn view(state) = span({class: "badge"} "{state.count}")

component = {name: "pending" init update view}
```

| Effect | What it does |
|---|---|
| `browser.save(collection record F)` | keeps a record: a new one without `id` (it gets the next one), the one of its `id` replaced otherwise. Then `F(Ok(record with its id))` or `F(Err(message))`; `F` is optional |
| `browser.find(collection id F)` | `F(Some(record))` or `F(None)` |
| `browser.all(collection F options)` | `F(Ok(list))` or `F(Err(message))`, once |
| `browser.watch(collection F options)` | the same, now and again each time the collection changes, in this page or in another tab of the site |
| `browser.delete(collection id F)` | deletes a record; then `F(Ok(true))`, or `F(Ok(false))` when it was not there; `F` is optional |
| `browser.clear(collection F)` | deletes every record of the collection; then `F(Ok(how many))`; `F` is optional |

- **Options** of `all` and `watch`: `{where: {done: false}}` keeps the records that have these values, `order_by: :title` or `order_by: [:due :desc]` sorts them (empty fields last), `limit: 20` and `offset: 40` cut the list.
- **Shared.** Every island that watches a collection is told when it changes, whoever changed it: the two islands above, and another tab of the same site (the browser tells them, with a `BroadcastChannel`). One `watch` per collection and per island: asking again replaces the options.
- **Offline.** Nothing goes to the server: with [`pwa`](/en/docs/views) the application installs, its page and its components are kept by the service worker, and the notes are still there, and still written, without the network.
- **Ids** are whole numbers or texts (`{id: "2024-05-01"}`): a record saved with its own id keeps it, and the numbers given next come after the largest one given.
- **What is kept** is what JSON holds, like `save`. The records belong to the visitor's browser and to the site: the server never sees them unless an island sends them (`send_json`, `mutate`), and on the server, for the first view, the collection is unknown (`init` says what to show meanwhile).
- **When the browser refuses** (a private window of some browsers, a disk that is full), `F(Err(message))` says why; `browser.find` gives `F(None)`, and the reason is written in the console.

## An application in one island

An island can be a whole small application, whose screens change without loading a page: `location(F)` follows the address, and the links of the island change it.

```rythme
# client/screens.ry
type Message = Moved(where) | Open(tab)

fn screen(path) = match path
  "/app/settings" -> "settings"
  "/app/about" -> "about"
  _ -> "home"
end

fn init(props) = with_effects({screen: screen(props.path) tab: props.tab} [location(Moved)])

fn update(state message) = match message
  Moved(where) -> {screen: screen(where.path) tab: unwrap_or(get(where.query "tab") "")}
  Open(tab) -> with_effects(state [navigate("/app/about?tab={tab}" {reload: false})])
end

fn body(state) = match state.screen
  "settings" -> section(h2("Settings"))
  "about" -> section([h2("About") p(state.tab) button({on_click: Open("team")} "The team")])
  _ -> section(h2("Home"))
end

fn view(state) = div([
  nav([
    a({href: "/app"} "Home")
    a({href: "/app/settings"} "Settings")
    a({href: "/app/about"} "About")
  ])
  body(state)
])

component = {name: "screens" init update view}
```

```rythme
use client/screens

# The same page for every screen: the server shows the one of the address.
fn shell(req) = page({title: "My app"} [
  island(screens.component {path: req.path tab: unwrap_or(get(req.query "tab") "")})
])

app("My app")
  |> on_get("/app" shell)
  |> on_get("/app/*rest" shell)
```

- **`location(F)`** gives `F({path query hash url})` at once, then at each change of address made without loading a page. `query` is a record of texts (`get(where.query "tab")` gives `Some("team")` or `None`), `hash` is `"#part"` or `""`, `url` is the path, the query and the hash.
- **The links of the island** (a plain `a({href: ...})`) change the address without loading a page, once the island follows it. These are left to the browser: a link to another site, one with `target`, `download` or `rel: "external"` (a page that the server makes itself, a file), an anchor of the same page, and a click with a key held (Ctrl, ⌘, Shift, Alt) or another button than the first.
- **`navigate(url {reload: false})`** does the same from `update`: after a form is sent, a choice made. `{replace: true}` replaces the current address in the history instead of adding one (after a redirection, or to keep a filter in the address without filling the history). Without `{reload: false}`, `navigate` loads the page, as before; an address of another site is always loaded.
- **Back and forward** give the island the address they go to: the screens follow the history.
- **The page is a page of the server.** Each address the island shows must be served (here `/app/*rest`): a reload, a link shared, a search engine gets it from the server, computed with the screen of the address (the props), and the island takes over. Each new address scrolls to the top, or to the element of its `#part`.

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

When the island only listens, Server-Sent Events are simpler: `sse_open("/news" Got)` gets each event the server publishes as `Got({type event data id})`, the browser connecting again by itself, over HTTP/2 and HTTP/3 too (see [Streams and Server-Sent Events](/en/docs/streaming#in-the-browser)).

## What runs in the browser

A component runs in the same Rythme as the server: the same library, views, effects, and `evaluate(code)` (which runs a Rythme program apart: that is how the try-it box of the home page works). What only makes sense on the server (`db`, routes) is not there: `facile check` says so before anything runs.

A component fits in one file. The WebAssembly module weighs about 2.0 MB compressed with gzip, 1.5 MB with Brotli, which current browsers get (5.4 MB before compression; less when it is built with `wasm-opt`, which `scripts/build-wasm.sh` uses when it is installed): it is the whole Rythme interpreter, with its error messages in eight languages, loaded once and kept in the cache. The 3D of `scene3d` is a second module (about 0.7 MB compressed with gzip, 0.6 MB with Brotli), loaded only by the pages that have a scene.
