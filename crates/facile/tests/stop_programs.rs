//! A handler started another program, with a time limit: the server told to
//! stop (SIGTERM) still finishes the answer it is writing. A program of its
//! own: signals are for the whole program.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use facile::runtime::Runtime;
use facile::server;
use support::sockets;

const APP: &str = r#"
fn compte(req) = run("echo bonjour" {seconds: 20})

fn lent(req) = do
  sleep(1)
  "fini"
end

app("Programmes") |> on_get("/compte" compte) |> on_get("/lent" lent)
"#;

#[test]
fn a_server_that_ran_a_program_still_stops_cleanly() {
    let entry = sockets::write_app("stop-programs", APP);
    let port = sockets::free_port();
    let config = server::Config { workers: 2, addr: SocketAddr::from(([127, 0, 0, 1], port)), ..server::Config::default() };
    let first = entry.clone();
    support::on_worker(move || {
        let mut rt = Runtime::load(&first, false).expect("the application loads");
        rt.start(true).expect("it starts");
    });
    let serving = std::thread::spawn(move || {
        server::serve(config, move |_| {
            let mut rt = Runtime::load(&entry, true).expect("the application loads");
            rt.start(false).expect("it starts");
            rt.into_service()
        })
        .expect("the server listens");
    });
    sockets::wait_for(port);
    let get = move |path: &str| {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut text = String::new();
        let _ = s.read_to_string(&mut text);
        text
    };
    assert!(get("/compte").ends_with("bonjour"));
    let slow = std::thread::spawn(move || get("/lent"));
    std::thread::sleep(Duration::from_millis(300));
    // SAFETY: a signal sent to this program, which the server watches.
    unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    assert!(slow.join().unwrap().ends_with("fini"));
    serving.join().unwrap();
}
