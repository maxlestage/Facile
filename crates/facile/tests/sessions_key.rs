//! The key that signs sessions and logins, from the environment: `APP_KEY`,
//! `APP_KEY_PREVIOUS`, and the random key of a server that has none. One
//! test, in a program of its own: the environment belongs to the whole program.

mod support;

use support::{send, with_app, with_service};

const APP: &str = "fn write(req) = \"ok\" |> with_session({n: req.query.n})\n\nfn read(req) = json(req.session())\n\n\
                   app(\"Essai\")\n  |> on_get(\"/write\" write)\n  |> on_get(\"/read\" read)\n";

/// The cookie an application writes for `n`, read back by `reader`: the session it finds.
fn session_through(name: &'static str, writer: String, reader: String) -> String {
    let (send_cookie, cookie) = std::sync::mpsc::channel();
    with_app(name, &[("app.ry", &writer)], move |rt| {
        let a = send(rt, "GET", "/write?n=7", &[], "");
        assert_eq!(a.status, 200, "{}", a.body);
        send_cookie.send(a.header("set-cookie").unwrap().split(';').next().unwrap().to_string()).unwrap();
    });
    let cookie = cookie.recv().unwrap();
    let (send_body, body) = std::sync::mpsc::channel();
    with_app(name, &[("app.ry", &reader)], move |rt| {
        send_body.send(send(rt, "GET", "/read", &[("cookie", &cookie)], "").body).unwrap();
    });
    body.recv().unwrap()
}

fn with_secret(key: &str) -> String {
    format!("{APP}  |> settings({{secret: \"{key}\"}})\n")
}

#[test]
fn the_key_of_the_environment() {
    let first = "the first key of the application - long enough";
    let second = "the second key of the application - as long";
    let read = "{\"n\":\"7\"}";

    // No key at all: one is drawn for the whole server, and a warning says so, once.
    std::env::remove_var("APP_KEY");
    std::env::remove_var("APP_KEY_PREVIOUS");
    let (send_shown, shown) = std::sync::mpsc::channel();
    with_app("key-random", &[("app.ry", APP)], move |rt| {
        facile::rythme::io::capture();
        let a = send(rt, "GET", "/write?n=1", &[], "");
        let again = send(rt, "GET", "/write?n=2", &[], "");
        let shown = facile::rythme::io::take_captured();
        assert_eq!((a.status, again.status), (200, 200));
        send_shown.send(shown).unwrap();
    });
    let shown = shown.recv().unwrap();
    assert_eq!(shown.matches("no APP_KEY").count(), 1, "{shown}");
    assert!(shown.contains("openssl rand -base64 48"), "{shown}");
    // Every worker of the server has the same one: a session written by one is read by another.
    assert_eq!(session_through("key-shared", APP.into(), APP.into()), read);
    // An application with a key of its own does not read them.
    assert_eq!(session_through("key-own", APP.into(), with_secret(first)), "{}");

    // `APP_KEY`: the same key as the setting `secret`.
    std::env::set_var("APP_KEY", first);
    assert_eq!(session_through("key-env", APP.into(), with_secret(first)), read);
    assert_eq!(session_through("key-env-back", with_secret(first), APP.into()), read);
    assert_eq!(session_through("key-env-other", APP.into(), with_secret(second)), "{}");
    // The setting wins over the variable.
    assert_eq!(session_through("key-setting-wins", with_secret(second), APP.into()), "{}");

    // A change of key: the old one in `APP_KEY_PREVIOUS` (several: separated by commas).
    std::env::set_var("APP_KEY", second);
    assert_eq!(session_through("key-rotated", with_secret(first), APP.into()), "{}");
    std::env::set_var("APP_KEY_PREVIOUS", format!("yet another key that was used long ago, {first}"));
    assert_eq!(session_through("key-previous", with_secret(first), APP.into()), read);
    assert_eq!(session_through("key-new-signs", APP.into(), with_secret(second)), read);

    // A key too short is said, not used.
    std::env::set_var("APP_KEY_PREVIOUS", "short");
    with_app("key-previous-short", &[("app.ry", APP)], |rt| {
        let a = send(rt, "GET", "/write?n=1", &[], "");
        assert!(a.status == 500 && a.body.contains("each key of APP_KEY_PREVIOUS must be at least 32 bytes long"), "{}", a.body);
    });
    std::env::remove_var("APP_KEY_PREVIOUS");
    std::env::set_var("APP_KEY", "too short");
    with_app("key-short", &[("app.ry", APP)], |rt| {
        let a = send(rt, "GET", "/write?n=1", &[], "");
        assert!(
            a.status == 500 && a.body.contains("APP_KEY must be at least 32 bytes long: make one with `openssl rand -base64 48`"),
            "{}",
            a.body
        );
        // An application that reads no session is not concerned.
        assert_eq!(send(rt, "GET", "/nowhere", &[], "").status, 404);
    });
    // With accounts, the server does not start with such a key.
    let files = [("app.ry", "app(\"Essai\") |> auth.accounts()\n")];
    let dir = std::env::temp_dir().join(format!("facile-test-key-accounts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.ry"), files[0].1).unwrap();
    let entry = dir.join("app.ry");
    let said = std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            facile::runtime::prepare_thread();
            let mut rt = facile::runtime::Runtime::load(&entry, false).expect("the application loads");
            rt.start(true).expect_err("it does not start")
        })
        .unwrap()
        .join()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(said.contains("APP_KEY must be at least 32 bytes long"), "{said}");

    // As the engine runs it (`into_service`), a session is read the same.
    std::env::set_var("APP_KEY", first);
    with_service("key-service", &[("app.ry", APP)], |service| {
        let mut out = Vec::new();
        service.handle(&facile::testing::request("GET", "/write?n=3", &[], ""), &mut out);
        let (status, headers, _) = facile::testing::parse_response(&out);
        assert_eq!(status, 200);
        let cookie = headers.iter().find(|(k, _)| k == "set-cookie").unwrap().1.split(';').next().unwrap().to_string();
        let mut out = Vec::new();
        service.handle(&facile::testing::request("GET", "/read", &[("cookie", &cookie)], ""), &mut out);
        assert_eq!(facile::testing::parse_response(&out).2, "{\"n\":\"3\"}");
    });
    std::env::remove_var("APP_KEY");
}
