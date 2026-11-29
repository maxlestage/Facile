//! The components' runtime as the page drives it, without a browser: a
//! component is loaded and mounted, its effects are read as the page reads
//! them, and their results come back as messages. Here: the effects whose
//! function stays (shared data, a value followed, the address, a collection
//! watched), the records kept in the browser, and the 3D scenes.

use facile_client::*;
use serde_json::{json, Value as Json};

/// A text written in the module's memory, as the page does: `(pointer, length)`.
fn put(text: &str) -> (*mut u8, usize) {
    let ptr = facile_alloc(text.len());
    // SAFETY: `facile_alloc` gave room for `text.len()` bytes.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len()) };
    (ptr, text.len())
}

/// The JSON answer of the last call.
fn out() -> Json {
    // SAFETY: the pointer and the length of the buffer the last call wrote.
    let bytes = unsafe { std::slice::from_raw_parts(facile_out_ptr(), facile_out_len()) };
    serde_json::from_slice(bytes).unwrap()
}

fn load(name: &str, source: &str) {
    let (n, nl) = put(name);
    let (s, sl) = put(source);
    // SAFETY: both buffers come from `facile_alloc`.
    unsafe { facile_load(n, nl, s, sl, 0) };
    let answer = out();
    assert_eq!(answer["ok"], true, "{answer}");
    // Nothing for the console of the browser: the `update` of a component hides nothing.
    assert!(answer.get("log").is_none(), "{answer}");
}

fn mount(name: &str, props: &str) -> Json {
    let (n, nl) = put(name);
    let (p, pl) = put(props);
    // SAFETY: both buffers come from `facile_alloc`.
    unsafe { facile_mount(n, nl, p, pl) };
    out()
}

fn callback(id: u64, cb: u64, result: Json) -> Json {
    let (v, vl) = put(&result.to_string());
    // SAFETY: the buffer comes from `facile_alloc`.
    unsafe { facile_callback(id as usize, cb as u32, v, vl) };
    out()
}

fn event(id: u64, handler: u64, value: &str, kind: u32) -> Json {
    let (v, vl) = put(value);
    // SAFETY: the buffer comes from `facile_alloc`.
    unsafe { facile_event(id as usize, handler as usize, v, vl, kind) };
    out()
}

/// The text of the first element of a view.
fn shown(answer: &Json) -> String {
    answer["vdom"]["c"][0].as_str().unwrap_or_default().to_string()
}

const TASKS: &str = r#"
type Message = Loaded(result) | Kept(saved) | Again | Stop

fn init(props) = with_effects({said: "waiting" kept: "?"} [
  query("tasks" "/api/tasks" Loaded {stale: 30})
  watch("cart" Kept)
])

fn update(state message) = match message
  Loaded(Ok(tasks)) -> {..state said: "{tasks.size} task(s)"}
  Loaded(Err(e)) -> {..state said: "error: {e}"}
  Kept(Some(items)) -> {..state kept: "{items.size}"}
  Kept(None) -> {..state kept: "nothing"}
  Again -> with_effects(state [query("tasks" "/api/tasks?page=2" Loaded)])
  Stop -> with_effects(state, [drop_query("tasks")])
end

fn view(state) = p({on_click: Again on_dblclick: Stop} "{state.said}, cart: {state.kept}")

component = {name: "tasks" init update view}
"#;

#[test]
fn shared_data_and_followed_values_keep_their_function() {
    load("tasks", TASKS);
    let first = mount("tasks", "{}");
    let id = first["id"].as_u64().unwrap();
    assert_eq!(shown(&first), "waiting, cart: ?");
    // What the page is asked: the key, the address, how long the data stays fresh.
    let effects = first["effects"].as_array().unwrap();
    assert_eq!(effects[0], json!({ "effect": "query", "url": "/api/tasks", "stale": 30.0, "key": "tasks", "cb": 0 }));
    assert_eq!(effects[1], json!({ "effect": "watch", "key": "cart", "storage": "local", "cb": 1 }));

    // The data comes, then changes: the same function is called each time.
    assert_eq!(shown(&callback(id, 0, json!({ "ok": [{ "title": "a" }] }))), "1 task(s), cart: ?");
    assert_eq!(shown(&callback(id, 0, json!({ "ok": [{ "title": "a" }, { "title": "b" }] }))), "2 task(s), cart: ?");
    assert_eq!(shown(&callback(id, 0, json!({ "err": "offline" }))), "error: offline, cart: ?");
    // So does the function of a value followed.
    assert_eq!(shown(&callback(id, 1, json!({ "none": true }))), "error: offline, cart: nothing");
    assert_eq!(shown(&callback(id, 1, json!({ "some": ["apple", "pear"] }))), "error: offline, cart: 2");
    assert_eq!(shown(&callback(id, 1, json!({ "some": [] }))), "error: offline, cart: 0");

    // Asked again under the same key: the new function takes the place of the first.
    let again = event(id, first["vdom"]["e"]["click"].as_u64().unwrap(), "", 0);
    assert_eq!(again["effects"][0], json!({ "effect": "query", "url": "/api/tasks?page=2", "stale": 0.0, "key": "tasks", "cb": 2 }));
    assert_eq!(shown(&callback(id, 2, json!({ "ok": [] }))), "0 task(s), cart: 0");
    assert_eq!(callback(id, 0, json!({ "ok": [] }))["error"], "no such callback");
    // The value followed still has its own.
    assert_eq!(shown(&callback(id, 1, json!({ "none": true }))), "0 task(s), cart: nothing");

    // The island stops showing the key: its function is forgotten, an answer on its way finds no one.
    let stop = event(id, again["vdom"]["e"]["dblclick"].as_u64().unwrap(), "", 0);
    assert_eq!(stop["effects"][0], json!({ "effect": "drop_query", "key": "tasks" }));
    assert_eq!(callback(id, 2, json!({ "ok": [] }))["error"], "no such callback");
    assert_eq!(shown(&callback(id, 1, json!({ "some": [1] }))), "0 task(s), cart: 1");
}

const BUTTONS: &str = r#"
type Message = Add | Added(result) | Guess | Refresh | Push

fn init(props) = {said: "ready"}

fn update(state message) = match message
  Add -> with_effects(state [mutate(:post "/api/tasks" {title: "Milk"} Added {invalidates: ["tasks" "stats"]})])
  Added(Ok(task)) -> {said: "added {task.title}"}
  Added(Err(e)) -> {said: "refused: {e}"}
  Guess -> with_effects(state, [set_query("tasks", [{title: "Milk"}])])
  Refresh -> with_effects(state, [invalidate("tasks")])
  Push -> with_effects(state [push3d("ball" [0 2.5 0])])
end

fn view(state) = div([
  p(state.said)
  button({on_click: Add} "add")
  button({on_click: Guess} "guess")
  button({on_click: Refresh} "refresh")
  button({on_click: Push} "push")
])

component = {name: "buttons" init update view}
"#;

#[test]
fn a_change_names_what_it_makes_stale_and_is_answered_once() {
    load("buttons", BUTTONS);
    let first = mount("buttons", "{}");
    let id = first["id"].as_u64().unwrap();
    let click = |n: usize| event(id, first["vdom"]["c"][n]["e"]["click"].as_u64().unwrap(), "", 0);

    let add = click(1);
    assert_eq!(
        add["effects"][0],
        json!({ "effect": "mutate", "method": "POST", "url": "/api/tasks", "body": { "title": "Milk" }, "invalidates": ["tasks", "stats"], "cb": 0 })
    );
    let added = callback(id, 0, json!({ "ok": { "id": 3, "title": "Milk" } }));
    assert_eq!(added["vdom"]["c"][0]["c"][0], "added Milk");
    // The answer of a change is given once.
    assert_eq!(callback(id, 0, json!({ "ok": {} }))["error"], "no such callback");

    assert_eq!(click(2)["effects"][0], json!({ "effect": "set_query", "key": "tasks", "value": [{ "title": "Milk" }] }));
    assert_eq!(click(3)["effects"][0], json!({ "effect": "invalidate", "keys": ["tasks"] }));
    assert_eq!(click(4)["effects"][0], json!({ "effect": "push3d", "id": "ball", "impulse": [0, 2.5, 0] }));
}

const SCENE: &str = r##"
type Message = Frame(info) | Pointer(event) | Hit(event)

fn init(props) = {y: props.height said: "nothing yet"}

fn update(state message) = match message
  Frame(info) -> {..state y: info.bodies.ball.position[1] said: "frame at {info.time}"}
  Pointer(event) -> match event.hit
    Some(hit) -> {..state said: "{event.type} on {hit.id}"}
    None -> {..state said: "{event.type} on nothing"}
  end
  Hit(event) -> {..state said: "{event.a} and {event.b}: {event.type}"}
end

fn view(state) = div([
  scene3d({
    class: "stage"
    camera: {position: [0 2 6]}
    meshes: [{id: "ball" geometry: {type: :sphere radius: 0.5} position: [0 state.y 0] body: {mass: 1}}]
    report: ["ball"]
    on_frame: Frame
    on_pointer: Pointer
    on_collision: Hit
    on_key: :key
  })
  p(state.said)
])

component = {name: "scene" init update view}
"##;

#[test]
fn a_scene_goes_to_the_page_as_data_and_what_happens_in_it_comes_back_as_messages() {
    load("scene", SCENE);
    let first = mount("scene", r#"{"height": 3}"#);
    let id = first["id"].as_u64().unwrap();
    let canvas = &first["vdom"]["c"][0];
    assert_eq!(canvas["t"], "canvas");
    assert_eq!(canvas["a"], json!({ "class": "stage", "tabindex": "0", "data-scene3d": "" }));
    // The description, as data; its handlers, by number.
    assert_eq!(
        canvas["s"],
        json!({
            "camera": { "position": [0, 2, 6] },
            "meshes": [{ "id": "ball", "geometry": { "type": "sphere", "radius": 0.5 }, "position": [0, 3, 0], "body": { "mass": 1 } }],
            "report": ["ball"],
        })
    );
    assert_eq!(canvas["se"], json!({ "frame": 0, "pointer": 1, "collision": 2, "key": 3 }));
    assert!(canvas.get("e").is_none(), "{canvas}");

    // A frame: the state follows the ball, and the next description says where the island puts it.
    let told = event(id, 0, r#"{"time": 0.5, "dt": 0.016, "bodies": {"ball": {"position": [0, 1.75, 0]}}}"#, 2);
    assert_eq!(told["vdom"]["c"][1]["c"][0], "frame at 0.5");
    assert_eq!(told["vdom"]["c"][0]["s"]["meshes"][0]["position"], json!([0, 1.75, 0]));
    // The pointer: `type` is a symbol, `hit` an option.
    let hit = event(
        id,
        1,
        r#"{"type": "down", "x": 0.1, "y": -0.2, "button": 0, "pressed": true, "hit": {"id": "ball", "point": [0, 1, 0.5], "distance": 5.5}}"#,
        2,
    );
    assert_eq!(hit["vdom"]["c"][1]["c"][0], ":down on ball");
    let missed = event(id, 1, r#"{"type": "move", "x": 0.9, "y": 0.9, "button": -1, "pressed": false, "hit": null}"#, 2);
    assert_eq!(missed["vdom"]["c"][1]["c"][0], ":move on nothing");
    let touched = event(id, 2, r#"{"type": "start", "a": "ball", "b": "floor"}"#, 2);
    assert_eq!(touched["vdom"]["c"][1]["c"][0], "ball and floor: :start");
    // A handler that is a message is given as it is; this component has no case for it.
    let key = event(id, 3, r#"{"type": "down", "key": "ArrowUp"}"#, 2);
    assert!(key["error"].as_str().is_some_and(|e| e.contains(":key")), "{key}");
}

const SCREENS: &str = r#"
type Message = Moved(where) | Go | Listed(result) | Saved(result) | Found(note) | Draft(saved)

fn init(props) = with_effects({path: "?" count: 0 said: ""} [
  location(Moved)
  browser.watch("notes" Listed {where: {done: false} order_by: [:id :desc] limit: 10})
  watch("draft" Draft {storage: :session})
])

fn update(state message) = match message
  Moved(where) -> {..state path: "{where.path} {unwrap_or(get(where.query "tab") "-")}"}
  Go -> with_effects(state [navigate("/b?tab=2" {reload: false}) browser.save("notes" {text: "x"} Saved) browser.find("notes" 1 Found) browser.delete("notes" 1)])
  Listed(Ok(notes)) -> {..state count: notes.size}
  Listed(Err(e)) -> {..state said: e}
  Saved(Ok(note)) -> {..state said: "saved {note.id}"}
  Saved(Err(e)) -> {..state said: e}
  Found(Some(note)) -> {..state said: note.text}
  Found(None) -> {..state said: "none"}
  Draft(_) -> state
end

fn view(state) = p({on_click: Go} "{state.path}, {state.count}, {state.said}")

component = {name: "screens" init update view}
"#;

#[test]
fn the_address_and_the_records_of_the_browser_come_back_as_messages() {
    load("screens", SCREENS);
    let first = mount("screens", "{}");
    let id = first["id"].as_u64().unwrap();
    let effects = first["effects"].as_array().unwrap();
    assert_eq!(effects[0], json!({ "effect": "location", "cb": 0 }));
    assert_eq!(
        effects[1],
        json!({ "effect": "browser_watch", "collection": "notes", "where": { "done": false }, "order_by": "id", "desc": true, "limit": 10, "cb": 1 })
    );
    assert_eq!(effects[2], json!({ "effect": "watch", "key": "draft", "storage": "session", "cb": 2 }));
    // The address comes as it is, each time it changes: the function stays.
    let at = |path: &str, tab: Json| json!({ "value": { "path": path, "query": tab, "hash": "", "url": path } });
    assert_eq!(shown(&callback(id, 0, at("/a", json!({})))), "/a -, 0, ");
    assert_eq!(shown(&callback(id, 0, at("/b", json!({ "tab": "2" })))), "/b 2, 0, ");
    // So do the records of a collection watched.
    assert_eq!(shown(&callback(id, 1, json!({ "ok": [{ "id": 1 }, { "id": 2 }] }))), "/b 2, 2, ");
    assert_eq!(shown(&callback(id, 1, json!({ "ok": [] }))), "/b 2, 0, ");
    // The other effects of the browser: their functions are called once.
    let go = event(id, first["vdom"]["e"]["click"].as_u64().unwrap(), "", 0);
    let asked = go["effects"].as_array().unwrap();
    assert_eq!(asked[0], json!({ "effect": "navigate", "url": "/b?tab=2", "reload": false, "replace": false }));
    assert_eq!(asked[1], json!({ "effect": "browser_save", "collection": "notes", "record": { "text": "x" }, "cb": 3 }));
    assert_eq!(asked[2], json!({ "effect": "browser_find", "collection": "notes", "id": 1, "cb": 4 }));
    // Without a function, nothing is told back.
    assert_eq!(asked[3], json!({ "effect": "browser_delete", "collection": "notes", "id": 1 }));
    assert_eq!(shown(&callback(id, 3, json!({ "ok": { "id": 7, "text": "x" } }))), "/b 2, 0, saved 7");
    assert_eq!(callback(id, 3, json!({ "ok": {} }))["error"], "no such callback");
    assert_eq!(shown(&callback(id, 4, json!({ "some": { "id": 1, "text": "first" } }))), "/b 2, 0, first");
    assert_eq!(shown(&callback(id, 1, json!({ "err": "no IndexedDB" }))), "/b 2, 0, no IndexedDB");
}
