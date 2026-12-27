//! The channels of Rythme in an application: a task gives its values one by
//! one while a page waits for them.

mod support;

use support::sockets::*;

const APP: &str = r#"
async fn count_to(n out) = do
  for i in 1..n do send(out i)
  close(out)
end

fn added(req) = do
  numbers = channel(2)
  count_to(100 numbers)
  total = 0
  for n in numbers do total += n
  {total: total}
end

# A channel of the application itself: what it holds is given once.
waiting = channel()
send(waiting "first")
close(waiting)

fn next(req) = do
  found = []
  for x in waiting do found = push(found x)
  {found: found}
end

# Nothing can send in it any more: an error, not a page that never comes.
fn stuck(req) = {got: receive(channel())}

app("Channels")
  |> on_get("/added" added)
  |> on_get("/next" next)
  |> on_get("/stuck" stuck)
"#;

#[test]
fn a_task_gives_its_values_through_a_channel() {
    // (One worker: each one has its own copy of the application.)
    let server = serve("channel-tasks", APP, 1);
    for _ in 0..3 {
        assert_eq!(http(server.port, "GET", "/added", &[], "").body, r#"{"total":5050}"#);
    }
    assert_eq!(http(server.port, "GET", "/next", &[], "").body, r#"{"found":["first"]}"#);
    assert_eq!(http(server.port, "GET", "/next", &[], "").body, r#"{"found":[]}"#);
    assert_eq!(http(server.port, "GET", "/stuck", &[], "").status, 500);
}
