//! A task of Rythme (`async fn`) runs on a thread that loaded no
//! application: what it publishes goes to the rooms of the process's
//! application. (A test program of its own: one application in the process.)

mod support;

use support::sockets::*;

const APP: &str = r#"
fn listen(event) = match event.type
  :open -> [ws.join("news")]
  _ -> []
end

async fn later(text) = ws.publish("news" text)

fn tell(req) = {reached: await(later(req.query.text))}

fn both(req) = {reached: await_all([later("one") later("two")])}

app("Tasks")
  |> on_ws("/news" listen)
  |> on_get("/tell" tell)
  |> on_get("/both" both)
"#;

#[test]
fn a_task_publishes_to_the_rooms_of_the_application() {
    let server = serve("ws-tasks", APP, 2);
    let mut clients: Vec<Client> = (0..6).map(|_| Client::connect(server.port, "/news")).collect();
    eventually("the sockets are in the room", || http(server.port, "GET", "/tell?text=ready", &[], "").body == r#"{"reached":6}"#);
    // A request never answered from the cache: each one starts its task again.
    for round in 0..3 {
        assert_eq!(http(server.port, "GET", "/tell?text=again", &[], "").body, r#"{"reached":6}"#, "{round}");
    }
    assert_eq!(http(server.port, "GET", "/both", &[], "").body, r#"{"reached":[6,6]}"#);
    for c in clients.iter_mut() {
        // "ready" was told until everyone was there: some heard it more than once.
        let mut heard = Vec::new();
        while heard.len() < 5 {
            match c.read_text() {
                t if t == "ready" => {}
                t => heard.push(t),
            }
        }
        heard.sort();
        assert_eq!(heard, ["again", "again", "again", "one", "two"]);
    }
}
