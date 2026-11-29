//! The browser side of the islands, as the server sees it: an application
//! in one island whose screens are pages of the server too, records kept in
//! the browser (`browser.*`), values kept in the tab (`{storage: :session}`),
//! and the mistakes of their effects told where they are written. What runs
//! in the browser is tested by `tests/browser/client.cjs`.

mod support;

use std::path::PathBuf;
use std::process::Command;

use support::*;

fn browser_app() -> PathBuf {
    apps().join("browser")
}

/// The message of an error page, as `facile dev` gives it to a request that is not a browser's.
fn told(body: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_else(|_| panic!("not JSON: {body}"));
    json["error"].as_str().unwrap_or_default().to_string()
}

#[test]
fn each_screen_of_an_island_is_a_page_of_the_server() {
    with_folder("browser", None, |rt| {
        let about = get(rt, "/app/about?tab=team");
        assert_eq!(about.status, 200);
        assert!(about.body.contains("<section class=\"about\"><h2>About</h2><p class=\"tab\">team</p>"), "{}", about.body);
        // The island is given the address, and its links are ordinary links.
        assert!(
            about.body.contains("data-props=\"{&quot;path&quot;:&quot;/app/about&quot;,&quot;tab&quot;:&quot;team&quot;}\""),
            "{}",
            about.body
        );
        assert!(about.body.contains("<a href=\"/app/settings\" class=\"to-settings\">Settings</a>"), "{}", about.body);
        assert!(get(rt, "/app/settings").body.contains("<section class=\"settings\"><h2>Settings</h2></section>"));
        assert!(get(rt, "/app").body.contains("<section class=\"home\">"));
        // On the server, the records and the values kept in the browser are not known: the first view is the empty one.
        let notes = get(rt, "/notes");
        assert!(notes.body.contains("<span class=\"pending\">0</span>") && notes.body.contains("<ul></ul>"), "{}", notes.body);
        // Under the service worker, the runtime of the islands is not preloaded:
        // Chromium could not use a preload made before the worker took the page.
        assert!(notes.body.contains("<script type=\"module\" src=\"/_facile/facile.js\"></script>"), "{}", notes.body);
        assert!(!notes.body.contains("modulepreload"), "{}", notes.body);
        // An application installed for offline use keeps the components.
        let worker = get(rt, "/sw.js").body;
        for file in ["notes", "pending", "screens", "draft"] {
            assert!(worker.contains(&format!("\"/_facile/client/{file}.ry\"")), "{worker}");
        }
    });
}

#[test]
fn the_effects_of_the_browser_say_what_to_write() {
    let app = r#"
use client/asks

fn home(req) = page({title: "Asks"} [island(asks.component {})])

app("Asks") |> on_get("/" home)
"#;
    let cases: [(&str, &str); 12] = [
        ("save(\"k\" 1 {storage: :disk})", "save: `storage` is :local (the default: kept until it is deleted) or :session"),
        ("watch(\"k\" Loaded {kept: :session})", "watch: unknown option `kept`; it takes `storage`"),
        ("navigate(\"/b\" {reload: \"no\"})", "navigate: `reload` is `true` or `false`, not \"no\""),
        ("navigate(\"/b\" {push: true})", "navigate: unknown option `push`; it takes `reload`, `replace`"),
        ("browser.save(\"\" {text: \"x\"})", "browser.save: the first argument is the name of a collection, a text of 1 to 128 bytes"),
        ("browser.save(\"notes\" \"x\")", "browser.save: what is kept is a record: `browser.save(\"notes\" {text: \"Milk\"})`, not \"x\""),
        ("browser.save(\"notes\" {id: 1.5})", "browser.save: an id is a whole number or a text, not 1.5"),
        ("browser.find(\"notes\" [1] Loaded)", "browser.find: an id is a whole number or a text"),
        ("browser.all(\"notes\" Loaded {where: :done})", "browser.all: `where` is a record of the values the records must have"),
        (
            "browser.all(\"notes\" Loaded {order_by: [:due :up]})",
            "browser.all: `order_by` is a field, `:title`, or a field and its direction, `[:due :desc]`",
        ),
        ("browser.watch(\"notes\" Loaded {limit: -1})", "browser.watch: `limit` is a whole number, 0 or more"),
        (
            "browser.all(\"notes\" Loaded {sort: :title})",
            "browser.all: unknown option `sort`; it takes `where`, `order_by`, `limit`, `offset`",
        ),
    ];
    for (i, (effect, wanted)) in cases.into_iter().enumerate() {
        let component = format!(
            "type Message = Loaded(result)\n\nfn init(props) = with_effects({{}}, [{effect}])\n\nfn view(state) = p(\"x\")\n\ncomponent = {{name: \"asks\" init view}}\n"
        );
        with_app(&format!("browser-wrong-{i}"), &[("app.ry", app), ("client/asks.ry", &component)], move |rt| {
            let a = get(rt, "/");
            assert_eq!(a.status, 500, "{effect}");
            assert!(told(&a.body).contains(wanted), "{wanted}\n{}", a.body);
        });
    }
    // Written as they should be, the same effects leave the first view alone.
    let right = "type Message = Loaded(result)\n\nfn init(props) = with_effects({}, [save(\"k\" 1 {storage: :session}) load(\"k\" Loaded {storage: :local}) navigate(\"/b\" {reload: false replace: true}) location(Loaded) browser.save(\"notes\" {id: \"a\" text: \"x\"}) browser.find(\"notes\" 7 Loaded) browser.all(\"notes\" Loaded {where: {done: false} order_by: [:due :desc] limit: 5 offset: 5}) browser.delete(\"notes\" 7) browser.clear(\"notes\")])\n\nfn view(state) = p(\"fine\")\n\ncomponent = {name: \"asks\" init view}\n";
    with_app("browser-right", &[("app.ry", app), ("client/asks.ry", right)], |rt| {
        let a = get(rt, "/");
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(a.body.contains("<p>fine</p>"), "{}", a.body);
    });
}

#[test]
fn the_tests_written_in_rythme_of_the_browser_side_pass_and_the_application_is_formatted() {
    let out = Command::new(env!("CARGO_BIN_EXE_facile"))
        .current_dir(browser_app())
        .args(["test", "--lang", "en"])
        .env_remove("DATABASE_URL")
        .env_remove("NUAGE_URL")
        .env_remove("APP_KEY")
        .output()
        .expect("facile runs");
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{said}");
    assert!(said.contains("1 file(s), 4 test(s): 4 passed, 0 failed"), "{said}");

    let out = Command::new(env!("CARGO_BIN_EXE_facile"))
        .current_dir(browser_app())
        .args(["check", "--lang", "en"])
        .output()
        .expect("facile runs");
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("no problems found"), "{said}");
    // The names the browser side adds hide nothing of Rythme: not one warning.
    assert!(!said.contains("warning") && !said.contains("hides"), "{said}");

    let mut stack = vec![browser_app()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "ry") {
                let text = std::fs::read_to_string(&path).unwrap();
                let formatted =
                    facile::rythme::format::format(&text).unwrap_or_else(|_| panic!("{} cannot be read by the formatter", path.display()));
                assert_eq!(formatted, text, "{} is not formatted as `rythme fmt` formats it", path.display());
            }
        }
    }
}
