//! Templates in files: `template(name values)` renders a file of the
//! application's `templates/` folder with minijinja (inheritance, includes,
//! macros, loops, filters, values escaped in HTML), as `tests/apps/templates`
//! uses them; what a page made from a template read decides whether it is
//! kept; and the mistakes, told with the file and the line.

#![cfg(feature = "templates")]

mod support;

use support::*;

/// The message of an error page, as `facile dev` gives it to a request that is not a browser's.
fn told(body: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_else(|_| panic!("not JSON: {body}"));
    json["error"].as_str().unwrap_or_default().to_string()
}

fn impure() -> bool {
    facile::facile_core::util::was_impure()
}

#[test]
fn pages_are_made_from_the_files_of_the_templates_folder() {
    with_folder("templates", None, |rt| {
        // Inheritance: the layout, its block, the value given.
        let home = send(rt, "GET", "/?name=Ada", &[], "");
        assert_eq!(home.status, 200);
        assert_eq!(home.header("content-type"), Some("text/html; charset=utf-8"));
        assert_eq!(
            home.body,
            "<!doctype html>\n<html lang=\"en\">\n<head><title>Home · Templates</title></head>\n<body>\n<h1>Hello Ada</h1>\n</body>\n</html>"
        );
        // It read nothing but its query: kept, and the query is part of what is kept.
        assert!(!impure());
        assert!(get(rt, "/?name=Grace").body.contains("<h1>Hello Grace</h1>"));
        assert!(get(rt, "/").body.contains("<h1>Hello stranger</h1>"));
        let about = get(rt, "/about");
        assert!(
            about.body.contains("<title>About · Templates</title>") && about.body.contains("<p>Made with FACILE.</p>"),
            "{}",
            about.body
        );
        assert!(!impure());

        // A loop over the rows of the database, an include that sees the loop, a macro of another file.
        let tasks = get(rt, "/tasks");
        assert!(tasks.body.contains("<h1>Tasks (2)</h1>"), "{}", tasks.body);
        assert!(tasks.body.contains("<li id=\"task-1\">1. Write &lt;tests&gt;</li>"), "{}", tasks.body);
        assert!(tasks.body.contains("<li id=\"task-2\">2. Ship ✓</li>"), "{}", tasks.body);
        // The database was read: the page is made again for each request, with what the table holds now.
        assert!(impure());
        assert_eq!(send(rt, "POST", "/api/tasks", &[("content-type", "application/json")], "{\"title\": \"Third\"}").status, 201);
        assert!(get(rt, "/tasks").body.contains("<h1>Tasks (3)</h1>"));

        // A header was read: not kept, and not given to another client. A text file is not escaped.
        assert_eq!(send(rt, "GET", "/agent", &[("user-agent", "<robot>")], "").body, "Your browser: <robot>");
        assert!(impure());
        assert_eq!(send(rt, "GET", "/agent", &[("user-agent", "curl")], "").body, "Your browser: curl");

        // A template inside a page: a text is escaped, a view is written as HTML.
        let card = get(rt, "/card");
        assert!(
            card.body.contains("<h1>A card</h1><div class=\"card\">&lt;b&gt;Ada&lt;&#x2f;b&gt; <strong>admin</strong></div>"),
            "{}",
            card.body
        );
    });
}

#[test]
fn the_mistakes_of_a_template_name_the_file_and_the_line() {
    // The same application, on a database of its own.
    let dir = std::env::temp_dir().join(format!("facile-templates-mistakes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}", dir.join("app.db").display());
    with_folder("templates", Some(url), |rt| {
        // A name that is not a file of the folder: the files it holds.
        let a = get(rt, "/missing");
        assert_eq!(a.status, 500);
        assert!(
            told(&a.body).contains(
                "template: there is no template `nowhere.html` in `templates/`; it holds `about.html`, `agent.txt`, `base.html`, `home.html`, `parts/card.html`, `parts/item.html`, `parts/macros.html`, `tasks.html`, `wrong.html`"
            ),
            "{}",
            a.body
        );
        // A mistake while it is rendered: the file and the line.
        let a = get(rt, "/wrong");
        assert_eq!(a.status, 500);
        let said = told(&a.body);
        assert!(said.contains("template: templates/wrong.html, line 2: undefined value"), "{said}");
    });
    let _ = std::fs::remove_dir_all(&dir);

    // A mistake of the language stops the loading of the application, and `facile check`.
    let app = "app(\"Wrong\") |> on_get(\"/\" fn(req) = template(\"page.html\"))\n";
    let said = load_error(
        "templates-syntax",
        &[
            ("app.ry", app),
            ("templates/page.html", "{% extends \"base.html\" %}\n"),
            ("templates/base.html", "<p>one</p>\n{% for x in %}\n{% endfor %}\n"),
        ],
    );
    assert!(said.contains("templates/base.html, line 2: syntax error"), "{said}");
    let said = load_error("templates-unclosed", &[("app.ry", app), ("templates/page.html", "<p>{{ title </p>\n")]);
    assert!(said.contains("templates/page.html, line 1: syntax error"), "{said}");

    // Without the folder, or with values that are not a record: what to write.
    with_app("templates-none", &[("app.ry", app)], |rt| {
        let a = get(rt, "/");
        assert_eq!(a.status, 500);
        assert!(
            told(&a.body).contains("template: there is no `templates` folder next to app.ry: put `page.html` in `templates/page.html`"),
            "{}",
            a.body
        );
    });
    let app = "app(\"Wrong\") |> on_get(\"/\" fn(req) = template(\"page.html\" [1 2]))\n";
    with_app("templates-list", &[("app.ry", app), ("templates/page.html", "x")], |rt| {
        let a = get(rt, "/");
        assert!(
            told(&a.body).contains("the values of a template are a record: `template(\"page.html\" {title: \"Home\"})`, not [1, 2]"),
            "{}",
            a.body
        );
    });
}

#[test]
fn every_value_of_rythme_has_its_place_in_a_template() {
    let app = r#"
type Shape = Circle(radius) | Square(side)

fn shown(req) = template("values.html" {
  text: "a & b"
  number: 42
  float: 1.5
  yes: true
  nothing: None
  some: Some("there")
  symbol: :done
  list: [1 2 3]
  record: {name: "Ada" tags: ["x" "y"]}
  shape: Circle(2)
  view: p({class: "v"} "<i>")
})

app("Values") |> on_get("/" shown)
"#;
    let template = "{{ text }}|{{ number + 1 }}|{{ float }}|{{ yes }}|{{ nothing is none }}|{{ some }}|{{ symbol }}|{{ list|join(\",\") }}|{{ record.name }} {{ record.tags|length }}|{{ shape }}|{{ view }}|{{ text|safe }}";
    with_app("templates-values", &[("app.ry", app), ("templates/values.html", template)], |rt| {
        let a = get(rt, "/");
        assert_eq!(a.status, 200, "{}", a.body);
        assert_eq!(a.body, "a &amp; b|43|1.5|True|True|there|done|1,2,3|Ada 2|{&#x27;fields&#x27;: [2], &#x27;type&#x27;: &#x27;Circle&#x27;}|<p class=\"v\">&lt;i&gt;</p>|a & b");
    });
}

#[test]
fn the_tests_written_in_rythme_of_the_templates_pass_and_the_application_is_formatted() {
    let dir = apps().join("templates");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_facile"))
        .current_dir(&dir)
        .args(["test", "--lang", "en"])
        .env_remove("DATABASE_URL")
        .env_remove("NUAGE_URL")
        .output()
        .expect("facile runs");
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("1 file(s), 2 test(s): 2 passed, 0 failed"), "{said}");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_facile"))
        .current_dir(&dir)
        .args(["check", "--lang", "en"])
        .output()
        .expect("facile runs");
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("no problems found") && !said.contains("warning"), "{said}");
    for file in ["app.ry", "tests/templates_test.ry"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        assert_eq!(facile::rythme::format::format(&text).unwrap(), text, "{file} is not formatted as `rythme fmt` formats it");
    }
}
