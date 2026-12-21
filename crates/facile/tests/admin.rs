//! The admin panel, `admin_panel(app {models: [...]})`: who gets in, the
//! dashboard, the lists (search, sort, filters, pages) and the forms, on
//! each database: memory://, a memory file, SQLite, and the servers whose
//! address a variable gives (`FACILE_TEST_POSTGRES`, `FACILE_TEST_MYSQL`,
//! `FACILE_TEST_REDIS`, `FACILE_TEST_NUAGE`, and `FACILE_TEST_MONGODB` with
//! the feature `mongodb`), and Nuage DB in a folder. The same lists are
//! expected everywhere.

mod support;

use facile::runtime::Runtime;
use facile::testing::{parse_response, request};
use support::{load_error, with_app, with_folder, Answer};

/// A browser: it keeps the cookies it is given, and sends them back.
struct Browser {
    cookies: Vec<(String, String)>,
    /// The address it connects from.
    address: Option<&'static str>,
}

impl Browser {
    /// A browser on the machine of the server.
    fn local() -> Browser {
        Browser::from("127.0.0.1")
    }

    fn from(address: &'static str) -> Browser {
        Browser { cookies: Vec::new(), address: Some(address) }
    }

    fn send_with(&mut self, rt: &mut Runtime, method: &str, target: &str, more: &[(&str, &str)], body: &str) -> Answer {
        let cookie = self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let mut headers: Vec<(&str, &str)> = vec![("accept", "text/html,application/xhtml+xml")];
        if method == "POST" {
            headers.push(("content-type", "application/x-www-form-urlencoded"));
        }
        if !cookie.is_empty() {
            headers.push(("cookie", &cookie));
        }
        // A header given again replaces ours.
        headers.retain(|(k, _)| !more.iter().any(|(m, _)| m == k));
        headers.extend_from_slice(more);
        let mut req = request(method, target, &headers, body);
        req.peer = self.address.map(|a| a.parse().unwrap());
        let (status, headers, body) = parse_response(&rt.respond(&req));
        let answer = Answer { status, headers, body };
        for line in answer.all("set-cookie") {
            let (pair, attributes) = line.split_once(';').unwrap_or((line, ""));
            let (name, value) = pair.split_once('=').unwrap();
            self.cookies.retain(|(k, _)| k != name);
            if !attributes.contains("Max-Age=0") {
                self.cookies.push((name.to_string(), value.to_string()));
            }
        }
        answer
    }

    fn get(&mut self, rt: &mut Runtime, target: &str) -> Answer {
        self.send_with(rt, "GET", target, &[], "")
    }

    fn post(&mut self, rt: &mut Runtime, target: &str, fields: &[(&str, &str)]) -> Answer {
        self.send_with(rt, "POST", target, &[], &form(fields))
    }

    /// As a program that asks for JSON.
    fn api(&mut self, rt: &mut Runtime, target: &str) -> Answer {
        self.send_with(rt, "GET", target, &[("accept", "application/json")], "")
    }
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect::<Vec<_>>().join("&")
}

/// The text between `before` and `after` in a page.
fn between<'a>(text: &'a str, before: &str, after: &str) -> &'a str {
    let start = text.find(before).unwrap_or_else(|| panic!("`{before}` in {text}")) + before.len();
    let end = text[start..].find(after).unwrap_or_else(|| panic!("`{after}` after `{before}` in {text}")) + start;
    &text[start..end]
}

/// What a piece of HTML says, without its tags.
fn text_of(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// The headings of the table of a list, without the arrow of the sort.
fn headings(body: &str) -> Vec<String> {
    between(body, "<thead>", "</thead>")
        .split("<th scope=\"col\">")
        .skip(1)
        .map(|th| text_of(th.split("</th>").next().unwrap()).trim_end_matches([' ', '↑', '↓']).to_string())
        .collect()
}

/// The rows of the table of a list: the texts of their cells.
fn rows(body: &str) -> Vec<Vec<String>> {
    between(body, "<tbody>", "</tbody>")
        .split("<tr>")
        .skip(1)
        .map(|tr| tr.split("<td>").skip(1).map(|td| text_of(td.split("</td>").next().unwrap())).collect())
        .collect()
}

/// What a column of a list page holds, row by row.
fn column(body: &str, heading: &str) -> Vec<String> {
    let at = headings(body).iter().position(|h| h == heading).unwrap_or_else(|| panic!("a column {heading} in {:?}", headings(body)));
    rows(body).into_iter().map(|row| row[at].clone()).collect()
}

/// A column of a list, through all its pages (`query` is `""` or starts with `?`).
fn through_pages(b: &mut Browser, rt: &mut Runtime, path: &str, query: &str, heading: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut target = format!("{path}{query}");
    loop {
        let a = b.get(rt, &target);
        assert_eq!(a.status, 200, "{target}: {}", a.body);
        out.extend(column(&a.body, heading));
        // The link to the next page, when there is one.
        let Some(before) = a.body.split("\" rel=\"next\"").next().filter(|_| a.body.contains("rel=\"next\"")) else { return out };
        target = before.rsplit("href=\"").next().unwrap().replace("&amp;", "&");
        assert!(out.len() < 1000, "the pages never end: {target}");
    }
}

/// The id of the row whose `heading` is `value`, read in the list.
fn id_of(b: &mut Browser, rt: &mut Runtime, path: &str, heading: &str, value: &str) -> String {
    let a = b.get(rt, &format!("{path}?q={}", encode(value)));
    assert_eq!(a.status, 200, "{}", a.body);
    let at =
        column(&a.body, heading).iter().position(|v| v == value).unwrap_or_else(|| panic!("a row whose {heading} is {value}: {}", a.body));
    column(&a.body, "Id")[at].clone()
}

const TASKS: &str = "/admin/admin_tasks";
const PROJECTS: &str = "/admin/admin_projects";
const VISITS: &str = "/admin/admin_visits";

fn who_gets_in_without_accounts(rt: &mut Runtime) {
    // This machine, while developing.
    for address in ["127.0.0.1", "::1"] {
        assert_eq!(Browser::from(address).get(rt, "/admin").status, 200, "{address}");
    }
    // Another machine; a proxy on this machine, which relays anyone; no address at all.
    let mut far = Browser::from("10.0.0.7");
    for path in ["/admin", TASKS, &format!("{TASKS}/new"), &format!("{TASKS}/1"), &format!("{TASKS}/1/delete")] {
        let a = far.get(rt, path);
        assert_eq!(a.status, 403, "{path}: {}", a.body);
        assert!(a.body.contains("<h1>Administrators only</h1>") && a.body.contains("This page is for administrators."), "{}", a.body);
        assert_eq!(a.header("cache-control"), Some("no-store"));
        assert!(a.header("content-security-policy").is_some());
    }
    for path in [format!("{TASKS}/new"), format!("{TASKS}/1"), format!("{TASKS}/1/delete")] {
        assert_eq!(far.post(rt, &path, &[("title", "From afar")]).status, 403, "{path}");
    }
    let a = Browser::local().send_with(rt, "GET", "/admin", &[("x-forwarded-for", "203.0.113.9")], "");
    assert_eq!(a.status, 403, "{}", a.body);
    let a = Browser::local().send_with(rt, "GET", "/admin", &[("x-real-ip", "203.0.113.9")], "");
    assert_eq!(a.status, 403, "{}", a.body);
    assert_eq!(Browser { cookies: Vec::new(), address: None }.get(rt, "/admin").status, 403);
    // A program is told with a status and JSON, not with a page.
    let a = far.api(rt, "/admin");
    assert_eq!((a.status, a.body.as_str()), (403, "{\"error\":\"administrators only\"}"));
}

fn the_dashboard(rt: &mut Runtime) {
    let mut b = Browser::local();
    assert_eq!(b.get(rt, "/clear").body, "cleared");
    let a = b.get(rt, "/admin");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains("<title>Admin</title>") && a.body.contains("<h1>Admin</h1>"), "{}", a.body);
    for (table, label) in [("admin_tasks", "Admin tasks"), ("admin_projects", "Admin projects"), ("admin_visits", "Admin visits")] {
        assert!(
            a.body.contains(&format!("<h2><a href=\"/admin/{table}\">{label}</a></h2><p class=\"muted\">0 row(s) · table {table}</p>")),
            "{}",
            a.body
        );
        assert!(a.body.contains(&format!("<a href=\"/admin/{table}/new\">Add</a>")), "{}", a.body);
    }
    // A table the panel was not given is not in it.
    assert!(!a.body.contains("admin_places"), "{}", a.body);
    assert_eq!(b.get(rt, "/admin/admin_places").status, 404);
    // The page: themed, hidden from search engines, with its own policy, without a script, never kept.
    assert!(a.body.contains("<meta name=\"robots\" content=\"noindex\">"), "{}", a.body);
    assert!(a.body.contains("<link rel=\"stylesheet\" href=\"/_facile/theme."), "{}", a.body);
    assert!(!a.body.contains("<script"), "{}", a.body);
    let policy = a.header("content-security-policy").expect("a policy");
    assert!(policy.starts_with("default-src 'none'; style-src 'self' 'sha256-") && policy.contains("form-action 'self'"), "{policy}");
    assert_eq!(a.all("content-security-policy").len(), 1);
    assert_eq!(a.header("cache-control"), Some("no-store"));
    let style = between(&a.body, "<style>", "</style>");
    assert!(policy.contains(&facile::csp::hash_source(style)), "the policy allows the style of the page");
}

/// What a browser sends for the form of a task: every field, but the boxes left unticked.
fn task(title: &str, more: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    let mut fields: Vec<(&'static str, String)> = vec![
        ("title", title.to_string()),
        ("notes", String::new()),
        ("priority", "1".to_string()),
        ("weight", String::new()),
        ("due", String::new()),
        ("remind_at", String::new()),
        ("tags", String::new()),
        ("email", String::new()),
        ("status", "open".to_string()),
        ("project_id", String::new()),
    ];
    for (name, value) in more {
        fields.retain(|(n, _)| n != name);
        fields.push((name, value.to_string()));
    }
    fields
}

fn post_task(b: &mut Browser, rt: &mut Runtime, target: &str, fields: &[(&'static str, String)]) -> Answer {
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    b.post(rt, target, &fields)
}

/// Makes the projects and the tasks of the tests; gives the ids of the two projects.
fn creating_rows(rt: &mut Runtime) -> (String, String) {
    let mut b = Browser::local();
    // The form of a new row: a control for each field, by its kind and its rules.
    let a = b.get(rt, &format!("{TASKS}/new"));
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains("<title>Admin tasks: new row · Admin</title>"), "{}", a.body);
    assert!(a.body.contains("<form method=\"post\" action=\"/admin/admin_tasks/new\" class=\"card\">"), "{}", a.body);
    for control in [
        "<label for=\"title\">Title<input type=\"text\" name=\"title\" id=\"title\" value=\"\" required minlength=\"2\" maxlength=\"120\"></label>",
        "<label for=\"notes\">Notes<textarea name=\"notes\" id=\"notes\" rows=\"4\"></textarea></label>",
        "<input type=\"checkbox\" name=\"done\" id=\"done\" value=\"true\">Done",
        "<input type=\"number\" name=\"priority\" id=\"priority\" value=\"1\" step=\"1\" min=\"1\" max=\"5\">",
        "<input type=\"number\" name=\"weight\" id=\"weight\" value=\"\" step=\"any\">",
        "<input type=\"date\" name=\"due\" id=\"due\" value=\"\">",
        "<input type=\"text\" name=\"remind_at\" id=\"remind_at\" value=\"\" placeholder=\"2026-10-19T08:30:00Z\">",
        "<textarea name=\"tags\" id=\"tags\" rows=\"6\" spellcheck=\"false\"></textarea>",
        "<input type=\"email\" name=\"email\" id=\"email\" value=\"\">",
        "<select name=\"status\" id=\"status\"><option value=\"\"></option><option value=\"open\" selected>open</option><option value=\"closed\">closed</option></select>",
        // No project yet: a list with nothing to choose.
        "<label for=\"project_id\">Project<select name=\"project_id\" id=\"project_id\"><option value=\"\"></option></select></label>",
        "<strong>Id</strong> <span class=\"muted\">(automatic)</span>",
        "<strong>Created at</strong> <span class=\"muted\">(automatic)</span>",
        "<button type=\"submit\">Create</button>",
    ] {
        assert!(a.body.contains(control), "{control} in {}", a.body);
    }
    // A field whose name says it holds a secret is not in the form.
    assert!(!a.body.contains("api_token") && !a.body.contains("Api token"), "{}", a.body);

    for name in ["Home", "Work"] {
        let a = b.post(rt, &format!("{PROJECTS}/new"), &[("name", name)]);
        assert_eq!((a.status, a.header("location")), (303, Some("/admin/admin_projects?notice=created")), "{}", a.body);
    }
    let a = b.get(rt, &format!("{PROJECTS}?notice=created"));
    assert!(a.body.contains("<p class=\"notice\" role=\"status\">The row was created.</p>"), "{}", a.body);
    assert_eq!(column(&a.body, "Name"), ["Home", "Work"]);
    let ids = column(&a.body, "Id");
    let (home, work) = (ids[0].clone(), ids[1].clone());

    // A project to choose in the form of a task.
    let a = b.get(rt, &format!("{TASKS}/new"));
    assert!(
        a.body.contains(&format!("<option value=\"{home}\">{home} · Home</option><option value=\"{work}\">{work} · Work</option>")),
        "{}",
        a.body
    );

    let all = [
        task(
            "Buy milk",
            &[
                ("notes", "Whole milk\r\nfrom the farm"),
                ("done", "true"),
                ("priority", "3"),
                ("weight", "1.5"),
                ("due", "2026-12-01"),
                ("remind_at", "2026-12-01T08:30:00Z"),
                ("tags", "{\"a\": [1, 2], \"b\": \"<x>\"}"),
                ("email", "ada@example.com"),
                ("project_id", &home),
            ],
        ),
        task("call Mom", &[("urgent", "true"), ("priority", "5"), ("status", "closed"), ("project_id", &work)]),
        task("Apple pie", &[("notes", "with MILK chocolate"), ("done", "true"), ("weight", "0.25"), ("project_id", &home)]),
        task("zebra crossing", &[("priority", "2"), ("weight", "10")]),
        task("Éclair au café", &[("urgent", "true"), ("priority", "4"), ("weight", "2"), ("status", "closed"), ("project_id", &work)]),
        task("100% wool_socks", &[("done", "true")]),
    ];
    for fields in &all {
        let a = post_task(&mut b, rt, &format!("{TASKS}/new"), fields);
        assert_eq!((a.status, a.header("location")), (303, Some("/admin/admin_tasks?notice=created")), "{}", a.body);
    }
    // A row made by code: its boxes were never sent, and it holds a secret.
    assert_eq!(b.api(rt, "/seed?title=Seeded").status, 200);
    let a = b.get(rt, "/admin");
    assert!(a.body.contains("7 row(s) · table admin_tasks") && a.body.contains("2 row(s) · table admin_projects"), "{}", a.body);
    (home, work)
}

fn refused_rows(rt: &mut Runtime, home: &str) {
    let mut b = Browser::local();
    let before = through_pages(&mut b, rt, TASKS, "", "Title");
    // Everything that is wrong is said at once, each under its field, and what was typed comes back.
    let fields = task(
        "x",
        &[
            ("notes", "kept <b>as typed</b>"),
            ("done", "true"),
            ("priority", "9"),
            ("weight", "heavy"),
            ("due", "2026-13-45"),
            ("remind_at", "tomorrow"),
            ("tags", "{not json"),
            ("email", "not an address"),
            ("status", "lost"),
            ("project_id", home),
        ],
    );
    let a = post_task(&mut b, rt, &format!("{TASKS}/new"), &fields);
    assert_eq!(a.status, 422, "{}", a.body);
    assert_eq!(a.header("cache-control"), Some("no-store"));
    for (field, message) in [
        ("title", "must be at least 2 characters"),
        ("priority", "must be at most 5"),
        ("weight", "must be of kind float (got \"heavy\")"),
        ("due", "must be a date like 2026-10-19"),
        ("remind_at", "must be a date and time like 2026-10-19T08:30:00Z"),
        ("tags", "must be JSON, like {\"a\": 1} or [1, 2]"),
        ("email", "must be an email address"),
        ("status", "must be one of: open, closed"),
    ] {
        let label = between(&a.body, &format!("<label for=\"{field}\">"), "</label>");
        assert_eq!(text_of(between(label, "<p class=\"error\" role=\"alert\">", "</p>")), message, "{field}: {label}");
    }
    assert_eq!(a.body.matches("class=\"error\"").count(), 8, "{}", a.body);
    assert!(a.body.contains("name=\"title\" id=\"title\" value=\"x\""), "{}", a.body);
    assert!(a.body.contains("rows=\"4\">kept &lt;b&gt;as typed&lt;/b&gt;</textarea>"), "what was typed is text, never HTML: {}", a.body);
    assert!(a.body.contains("name=\"done\" id=\"done\" value=\"true\" checked>"), "{}", a.body);
    assert!(a.body.contains("name=\"priority\" id=\"priority\" value=\"9\""), "{}", a.body);
    assert!(a.body.contains("spellcheck=\"false\">{not json</textarea>"), "{}", a.body);
    // A value the list does not offer is shown as it was sent.
    assert!(a.body.contains("<option value=\"lost\" selected>lost</option>"), "{}", a.body);
    assert!(a.body.contains(&format!("<option value=\"{home}\" selected>{home} · Home</option>")), "{}", a.body);
    // A title is required: an empty one, or none, is refused.
    for fields in [task("", &[]), task("   ", &[])] {
        let a = post_task(&mut b, rt, &format!("{TASKS}/new"), &fields);
        assert_eq!(a.status, 422, "{}", a.body);
        assert_eq!(text_of(between(between(&a.body, "<label for=\"title\">", "</label>"), "role=\"alert\">", "</p>")), "is required");
    }
    assert_eq!(b.post(rt, &format!("{TASKS}/new"), &[]).status, 422);
    // A unique value another row has.
    let a = b.post(rt, &format!("{PROJECTS}/new"), &[("name", "Home")]);
    assert_eq!(a.status, 422, "{}", a.body);
    assert!(a.body.contains("value=\"Home\"") && a.body.contains("<p class=\"error\" role=\"alert\">is already taken</p>"), "{}", a.body);
    // Nothing was written.
    assert_eq!(through_pages(&mut b, rt, TASKS, "", "Title"), before);
    assert_eq!(column(&b.get(rt, PROJECTS).body, "Name"), ["Home", "Work"]);
}

fn lists(rt: &mut Runtime, home: &str, work: &str) {
    let mut b = Browser::local();
    let a = b.get(rt, TASKS);
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains("<title>Admin tasks · Admin</title>") && a.body.contains("<h1>Admin tasks</h1>"), "{}", a.body);
    // The columns: the key, the fields, the timestamps; never the secret.
    assert_eq!(
        headings(&a.body),
        [
            "Id",
            "Title",
            "Notes",
            "Done",
            "Urgent",
            "Priority",
            "Weight",
            "Due",
            "Remind at",
            "Tags",
            "Email",
            "Status",
            "Project",
            "Created at",
            "Updated at"
        ]
    );
    assert!(!a.body.contains("api_token") && !a.body.contains("tk-secret"), "{}", a.body);
    // Three rows a page (the application asked for it), in the order of their ids.
    assert_eq!(column(&a.body, "Title"), ["Buy milk", "call Mom", "Apple pie"]);
    assert!(a.body.contains("<span class=\"muted\">7 row(s) · page 1 of 3</span>"), "{}", a.body);
    assert!(
        a.body.contains("<a href=\"/admin/admin_tasks?page=2\" rel=\"next\">Next →</a>") && !a.body.contains("rel=\"prev\""),
        "{}",
        a.body
    );
    let first = &rows(&a.body)[0];
    let id = first[0].clone();
    assert_eq!(
        first[1..13],
        [
            "Buy milk",
            "Whole milk from the farm",
            "yes",
            "no",
            "3",
            "1.5",
            "2026-12-01",
            "2026-12-01T08:30:00Z",
            "{\"a\":[1,2],\"b\":\"<x>\"}",
            "ada@example.com",
            "open",
            home
        ]
    );
    // The key leads to the form of the row, a `belongs_to` to the row it refers to.
    assert!(a.body.contains(&format!("<td><a href=\"/admin/admin_tasks/{id}\">{id}</a></td>")), "{}", a.body);
    assert!(a.body.contains(&format!("<td><a href=\"/admin/admin_projects/{home}\">{home}</a></td>")), "{}", a.body);
    assert!(a.body.contains("&quot;b&quot;:&quot;&lt;x&gt;&quot;"), "values are text, never HTML: {}", a.body);

    // The pages.
    let a = b.get(rt, &format!("{TASKS}?page=2"));
    assert_eq!(column(&a.body, "Title"), ["zebra crossing", "Éclair au café", "100% wool_socks"]);
    assert!(
        a.body.contains(
            "<a href=\"/admin/admin_tasks\" rel=\"prev\">← Previous</a><a href=\"/admin/admin_tasks?page=3\" rel=\"next\">Next →</a>"
        ),
        "{}",
        a.body
    );
    let a = b.get(rt, &format!("{TASKS}?page=3"));
    assert_eq!(column(&a.body, "Title"), ["Seeded"]);
    assert!(
        a.body.contains("7 row(s) · page 3 of 3") && a.body.contains("page=2\" rel=\"prev\"") && !a.body.contains("rel=\"next\""),
        "{}",
        a.body
    );
    // A row made by code never had its boxes ticked or not: an empty field shows nothing.
    assert_eq!(rows(&a.body)[0][1..13], ["Seeded", "", "no", "", "1", "", "", "", "", "", "open", ""]);
    // A page after the last is the last; a page that is not one is the first.
    assert_eq!(column(&b.get(rt, &format!("{TASKS}?page=99")).body, "Title"), ["Seeded"]);
    for page in ["0", "-3", "x", ""] {
        assert_eq!(column(&b.get(rt, &format!("{TASKS}?page={page}")).body, "Title"), ["Buy milk", "call Mom", "Apple pie"], "{page}");
    }

    // Sorting: by a text, byte by byte on every database; the other way round.
    let by_title = ["100% wool_socks", "Apple pie", "Buy milk", "Seeded", "call Mom", "zebra crossing", "Éclair au café"];
    assert_eq!(through_pages(&mut b, rt, TASKS, "?sort=title", "Title"), by_title);
    let mut reversed = by_title;
    reversed.reverse();
    assert_eq!(through_pages(&mut b, rt, TASKS, "?sort=title&dir=desc", "Title"), reversed);
    // By a number: the rows without one first, in the order of their ids, as are the rows with the same one.
    assert_eq!(
        through_pages(&mut b, rt, TASKS, "?sort=weight", "Title"),
        ["call Mom", "100% wool_socks", "Seeded", "Apple pie", "Buy milk", "Éclair au café", "zebra crossing"]
    );
    assert_eq!(
        through_pages(&mut b, rt, TASKS, "?sort=weight&dir=desc", "Title"),
        ["zebra crossing", "Éclair au café", "Buy milk", "Apple pie", "call Mom", "100% wool_socks", "Seeded"]
    );
    assert_eq!(
        through_pages(&mut b, rt, TASKS, "?sort=priority", "Title"),
        ["Apple pie", "100% wool_socks", "Seeded", "zebra crossing", "Buy milk", "Éclair au café", "call Mom"]
    );
    // By a boolean: empty, then no, then yes.
    assert_eq!(
        through_pages(&mut b, rt, TASKS, "?sort=urgent", "Title"),
        ["Seeded", "Buy milk", "Apple pie", "zebra crossing", "100% wool_socks", "call Mom", "Éclair au café"]
    );
    assert_eq!(
        through_pages(&mut b, rt, TASKS, "?sort=urgent&dir=desc", "Title"),
        ["call Mom", "Éclair au café", "Buy milk", "Apple pie", "zebra crossing", "100% wool_socks", "Seeded"]
    );
    // By a date, by a relation.
    assert_eq!(through_pages(&mut b, rt, TASKS, "?sort=due&dir=desc", "Title")[0], "Buy milk");
    assert_eq!(
        through_pages(&mut b, rt, TASKS, "?sort=project_id&dir=desc", "Title"),
        ["call Mom", "Éclair au café", "Buy milk", "Apple pie", "zebra crossing", "100% wool_socks", "Seeded"]
    );
    // By the key, the other way round.
    assert_eq!(column(&b.get(rt, &format!("{TASKS}?sort=id&dir=desc")).body, "Title"), ["Seeded", "100% wool_socks", "Éclair au café"]);
    assert_eq!(column(&b.get(rt, &format!("{TASKS}?dir=desc")).body, "Title"), ["Seeded", "100% wool_socks", "Éclair au café"]);
    // A secret, or a field the model does not have, sorts nothing.
    for sort in ["api_token", "nope", "title;drop"] {
        assert_eq!(
            column(&b.get(rt, &format!("{TASKS}?sort={}", encode(sort))).body, "Title"),
            ["Buy milk", "call Mom", "Apple pie"],
            "{sort}"
        );
    }
    // The headings sort: the column sorted says which way, and leads the other way.
    let a = b.get(rt, &format!("{TASKS}?sort=title&page=2"));
    assert!(a.body.contains("<th scope=\"col\"><a href=\"/admin/admin_tasks?sort=title&amp;dir=desc\">Title ↑</a></th>"), "{}", a.body);
    assert!(a.body.contains("<th scope=\"col\"><a href=\"/admin/admin_tasks?sort=weight\">Weight</a></th>"), "{}", a.body);
    let a = b.get(rt, &format!("{TASKS}?sort=title&dir=desc"));
    assert!(a.body.contains("<th scope=\"col\"><a href=\"/admin/admin_tasks?sort=title\">Title ↓</a></th>"), "{}", a.body);
    let a = b.get(rt, TASKS);
    assert!(a.body.contains("<a href=\"/admin/admin_tasks?sort=id&amp;dir=desc\">Id ↑</a>"), "{}", a.body);

    // Searching: every text of the model, whatever the case; not the secret.
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=milk", "Title"), ["Buy milk", "Apple pie"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=+MiLk++", "Title"), ["Buy milk", "Apple pie"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=ada%40example", "Title"), ["Buy milk"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=closed", "Title"), ["call Mom", "Éclair au café"]);
    // The case of every letter is ignored, on every database: `É` finds `é`.
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=caf%C3%A9", "Title"), ["Éclair au café"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=CAF%C3%89", "Title"), ["Éclair au café"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=%C3%A9clair+AU", "Title"), ["Éclair au café"]);
    // What is searched is a text, not a pattern.
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=%25", "Title"), ["100% wool_socks"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=_", "Title"), ["100% wool_socks"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=%27+OR+1%3D1+--", "Title"), [""; 0]);
    let a = b.get(rt, &format!("{TASKS}?q=tk-secret"));
    assert!(rows(&a.body).is_empty() && a.body.contains("0 row(s) · page 1 of 1"), "{}", a.body);
    assert!(!a.body.contains("rel=\"next\"") && !a.body.contains("rel=\"prev\""), "{}", a.body);
    // The form of the search keeps what is typed, the sort and the filters.
    let a = b.get(rt, &format!("{TASKS}?q=%22%3Emilk&sort=title&dir=desc&done=true"));
    let search = between(&a.body, "<form method=\"get\" action=\"/admin/admin_tasks\" class=\"row\" role=\"search\">", "</form>");
    assert!(search.contains("<input type=\"search\" name=\"q\" value=\"&quot;&gt;milk\""), "{search}");
    for kept in ["name=\"sort\" value=\"title\"", "name=\"dir\" value=\"desc\"", "name=\"done\" value=\"true\""] {
        assert!(search.contains(&format!("<input type=\"hidden\" {kept}>")), "{kept} in {search}");
    }

    // Filters: the booleans, shown above the table.
    assert_eq!(through_pages(&mut b, rt, TASKS, "?done=true", "Title"), ["Buy milk", "Apple pie", "100% wool_socks"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?done=false", "Title"), ["call Mom", "zebra crossing", "Éclair au café", "Seeded"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?urgent=1", "Title"), ["call Mom", "Éclair au café"]);
    // A box never sent is neither ticked nor not.
    assert_eq!(through_pages(&mut b, rt, TASKS, "?urgent=0", "Title"), ["Buy milk", "Apple pie", "zebra crossing", "100% wool_socks"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?done=maybe", "Title").len(), 7);
    let a = b.get(rt, &format!("{TASKS}?done=false&sort=title&page=2"));
    assert!(
        a.body.contains(
            "<span class=\"filter\"><span class=\"muted\">Done:</span>\
             <span><a href=\"/admin/admin_tasks?sort=title\">all</a></span>\
             <span><a href=\"/admin/admin_tasks?sort=title&amp;done=true\">yes</a></span>\
             <strong><a href=\"/admin/admin_tasks?sort=title&amp;done=false\">no</a></strong></span>"
        ),
        "{}",
        a.body
    );
    assert!(
        a.body.contains(
            "<span class=\"muted\">Urgent:</span><strong><a href=\"/admin/admin_tasks?sort=title&amp;done=false\">all</a></strong>"
        ),
        "{}",
        a.body
    );

    // Everything together, and its pages.
    let query = "?q=o&done=false&sort=title&dir=desc";
    let a = b.get(rt, &format!("{TASKS}{query}"));
    assert_eq!(column(&a.body, "Title"), ["Éclair au café", "zebra crossing", "call Mom"]);
    assert!(a.body.contains("4 row(s) · page 1 of 2"), "{}", a.body);
    assert!(
        a.body.contains("<a href=\"/admin/admin_tasks?q=o&amp;sort=title&amp;dir=desc&amp;done=false&amp;page=2\" rel=\"next\">"),
        "{}",
        a.body
    );
    assert_eq!(through_pages(&mut b, rt, TASKS, query, "Title"), ["Éclair au café", "zebra crossing", "call Mom", "Seeded"]);
    assert_eq!(through_pages(&mut b, rt, TASKS, "?q=milk&done=true&urgent=false&sort=weight", "Title"), ["Apple pie", "Buy milk"]);

    // The projects: a model without a boolean has no filter; `work` is where two tasks lead.
    let a = b.get(rt, PROJECTS);
    assert_eq!(headings(&a.body), ["Id", "Name", "Created at", "Updated at"]);
    assert!(!a.body.contains("class=\"filter\""), "{}", a.body);
    assert_eq!(column(&a.body, "Id"), [home, work]);
}

fn changing_rows(rt: &mut Runtime, home: &str, work: &str) {
    let mut b = Browser::local();
    let id = id_of(&mut b, rt, TASKS, "Title", "Buy milk");
    let item = format!("{TASKS}/{id}");
    let a = b.get(rt, &item);
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains(&format!("<title>Admin tasks #{id} · Admin</title>")), "{}", a.body);
    assert!(a.body.contains(&format!("<form method=\"post\" action=\"{item}\" class=\"card\">")), "{}", a.body);
    // The form holds the row: its fields to change, its key and its timestamps to read.
    for held in [
        format!("<strong>Id</strong> <span class=\"muted\">{id}</span>"),
        "name=\"title\" id=\"title\" value=\"Buy milk\" required".to_string(),
        "rows=\"4\">Whole milk\nfrom the farm</textarea>".to_string(),
        "name=\"done\" id=\"done\" value=\"true\" checked>".to_string(),
        "name=\"urgent\" id=\"urgent\" value=\"true\">".to_string(),
        "name=\"priority\" id=\"priority\" value=\"3\"".to_string(),
        "name=\"weight\" id=\"weight\" value=\"1.5\"".to_string(),
        "name=\"due\" id=\"due\" value=\"2026-12-01\"".to_string(),
        "name=\"remind_at\" id=\"remind_at\" value=\"2026-12-01T08:30:00Z\"".to_string(),
        "spellcheck=\"false\">{\n  &quot;a&quot;: [\n    1,\n    2\n  ],\n  &quot;b&quot;: &quot;&lt;x&gt;&quot;\n}</textarea>".to_string(),
        "name=\"email\" id=\"email\" value=\"ada@example.com\"".to_string(),
        "<option value=\"open\" selected>open</option><option value=\"closed\">closed</option>".to_string(),
        format!("<option value=\"{home}\" selected>{home} · Home</option><option value=\"{work}\">{work} · Work</option>"),
        format!("<a href=\"{item}/delete\">Delete this row</a>"),
        "<button type=\"submit\">Save</button>".to_string(),
    ] {
        assert!(a.body.contains(&held), "{held} in {}", a.body);
    }
    assert!(text_of(between(&a.body, "<strong>Created at</strong>", "</p>")).trim().starts_with("20"), "{}", a.body);
    assert!(!a.body.contains("api_token"), "{}", a.body);

    // Changes: every field of the form, an emptied one included.
    let fields = task(
        "Buy oat milk",
        &[
            ("notes", ""),
            ("urgent", "true"),
            ("priority", "2"),
            ("weight", "3"),
            ("due", ""),
            ("tags", "[\"dairy\", {\"free\": true}]"),
            ("status", "closed"),
            ("project_id", work),
        ],
    );
    let a = post_task(&mut b, rt, &item, &fields);
    assert_eq!((a.status, a.header("location")), (303, Some("/admin/admin_tasks?notice=saved")), "{}", a.body);
    let a = b.get(rt, &format!("{TASKS}?notice=saved&q=oat"));
    assert!(a.body.contains("<p class=\"notice\" role=\"status\">The changes were saved.</p>"), "{}", a.body);
    assert_eq!(
        rows(&a.body)[0][..13],
        [id.as_str(), "Buy oat milk", "", "no", "yes", "2", "3", "", "", "[\"dairy\",{\"free\":true}]", "", "closed", work]
    );
    // What the application reads is a list and a record, not a text.
    let a = b.api(rt, &format!("/token?id={id}"));
    assert_eq!(a.body, "{\"api_token\":null,\"tags\":[\"dairy\",{\"free\":true}],\"notes\":null}");

    // A secret is not in the form: saving the row leaves it as it was.
    let seeded = id_of(&mut b, rt, TASKS, "Title", "Seeded");
    let a = post_task(
        &mut b,
        rt,
        &format!("{TASKS}/{seeded}"),
        &task("Seeded again", &[("notes", "line one\r\nline two"), ("api_token", "stolen")]),
    );
    assert_eq!(a.status, 303, "{}", a.body);
    let a = b.api(rt, &format!("/token?id={seeded}"));
    assert_eq!(a.body, "{\"api_token\":\"tk-secret-Seeded\",\"tags\":null,\"notes\":\"line one\\nline two\"}");
    let a = post_task(&mut b, rt, &format!("{TASKS}/{seeded}"), &task("Seeded", &[]));
    assert_eq!(a.status, 303, "{}", a.body);

    // Changes the rules refuse: said under the fields, and nothing is written.
    let a = post_task(&mut b, rt, &item, &task("y", &[("priority", "0"), ("tags", "[1,")]));
    assert_eq!(a.status, 422, "{}", a.body);
    assert!(a.body.contains(&format!("<title>Admin tasks #{id} · Admin</title>")), "{}", a.body);
    for (field, message) in [
        ("title", "must be at least 2 characters"),
        ("priority", "must be at least 1"),
        ("tags", "must be JSON, like {\"a\": 1} or [1, 2]"),
    ] {
        let label = between(&a.body, &format!("<label for=\"{field}\">"), "</label>");
        assert_eq!(text_of(between(label, "role=\"alert\">", "</p>")), message, "{field}");
    }
    assert!(a.body.contains("name=\"title\" id=\"title\" value=\"y\""), "{}", a.body);
    assert!(a.body.contains(&format!("<strong>Id</strong> <span class=\"muted\">{id}</span>")), "{}", a.body);
    assert_eq!(column(&b.get(rt, &format!("{TASKS}?q=oat")).body, "Title"), ["Buy oat milk"]);
    let a = post_task(&mut b, rt, &item, &task("", &[]));
    assert_eq!(a.status, 422, "{}", a.body);
    assert_eq!(text_of(between(between(&a.body, "<label for=\"title\">", "</label>"), "role=\"alert\">", "</p>")), "is required");
    // A unique value: another row's is refused, the row's own is kept.
    assert_eq!(b.post(rt, &format!("{PROJECTS}/{work}"), &[("name", "Home")]).status, 422);
    assert_eq!(b.post(rt, &format!("{PROJECTS}/{work}"), &[("name", "Work")]).status, 303);
    assert_eq!(column(&b.get(rt, PROJECTS).body, "Name"), ["Home", "Work"]);
    // The key and the timestamps are not the form's to change.
    let a = b.post(rt, &format!("{PROJECTS}/{work}"), &[("name", "Work"), ("id", "999999"), ("created_at", "1999-01-01T00:00:00Z")]);
    assert_eq!(a.status, 303, "{}", a.body);
    let a = b.get(rt, PROJECTS);
    assert_eq!(column(&a.body, "Id"), [home, work]);
    assert!(!a.body.contains("1999-01-01"), "{}", a.body);

    // A row that is not there.
    for path in [
        format!("{TASKS}/999999999"),
        format!("{TASKS}/abc"),
        format!("{TASKS}/999999999/delete"),
        format!("{TASKS}/1e3"),
        format!("{TASKS}/-1"),
    ] {
        let a = b.get(rt, &path);
        assert_eq!(a.status, 404, "{path}: {}", a.body);
        assert!(a.body.contains("<h1>Not found</h1>") && a.body.contains("No row has this id."), "{}", a.body);
        assert_eq!(post_task(&mut b, rt, &path, &task("Nobody", &[])).status, 404, "{path}");
    }

    // A relation to a table the panel does not manage: its id is typed.
    let a = b.get(rt, &format!("{VISITS}/new"));
    assert!(
        a.body.contains(
            "<label for=\"place_id\">Place<input type=\"number\" name=\"place_id\" id=\"place_id\" value=\"\" step=\"1\"></label>"
        ),
        "{}",
        a.body
    );
    assert_eq!(b.post(rt, &format!("{VISITS}/new"), &[("note", "Once"), ("place_id", "7")]).status, 303);
    let a = b.get(rt, VISITS);
    assert_eq!((column(&a.body, "Note"), column(&a.body, "Place")), (vec!["Once".to_string()], vec!["7".to_string()]));
    assert!(a.body.contains("<td>7</td>"), "no link to a table that is not in the panel: {}", a.body);
    assert_eq!(b.post(rt, &format!("{VISITS}/new"), &[("note", "Twice"), ("place_id", "seven")]).status, 422);
}

fn deleting_rows(rt: &mut Runtime) {
    let mut b = Browser::local();
    let id = id_of(&mut b, rt, TASKS, "Title", "zebra crossing");
    let item = format!("{TASKS}/{id}");
    // Asked first: reading the page deletes nothing.
    let a = b.get(rt, &format!("{item}/delete"));
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains(&format!("<p>Delete Admin tasks #{id}? This cannot be undone.</p>")), "{}", a.body);
    assert!(
        a.body.contains(&format!(
            "<form method=\"post\" action=\"{item}/delete\" class=\"row\"><button type=\"submit\" class=\"danger\">Delete</button>"
        )),
        "{}",
        a.body
    );
    assert!(a.body.contains(&format!("<a class=\"button ghost\" href=\"{item}\">Cancel</a>")), "{}", a.body);
    assert_eq!(through_pages(&mut b, rt, TASKS, "", "Title").len(), 7);
    let a = b.post(rt, &format!("{item}/delete"), &[]);
    assert_eq!((a.status, a.header("location")), (303, Some("/admin/admin_tasks?notice=deleted")), "{}", a.body);
    let a = b.get(rt, &format!("{TASKS}?notice=deleted"));
    assert!(
        a.body.contains("<p class=\"notice\" role=\"status\">The row was deleted.</p>") && a.body.contains("6 row(s) · page 1 of 2"),
        "{}",
        a.body
    );
    assert!(!through_pages(&mut b, rt, TASKS, "", "Title").contains(&"zebra crossing".to_string()));
    // Gone: its form, and deleting it again.
    assert_eq!(b.get(rt, &item).status, 404);
    assert_eq!(b.post(rt, &format!("{item}/delete"), &[]).status, 404);
    // A notice the panel does not know says nothing.
    assert!(!b.get(rt, &format!("{TASKS}?notice=%3Cb%3Ehacked")).body.contains("class=\"notice\""));
}

fn forms_of_another_site_are_refused(rt: &mut Runtime) {
    let mut b = Browser::local();
    let id = id_of(&mut b, rt, TASKS, "Title", "Apple pie");
    let before = through_pages(&mut b, rt, TASKS, "", "Title");
    let body = form(&[("title", "Forged"), ("priority", "1"), ("status", "open")]);
    for headers in [&[("sec-fetch-site", "cross-site")][..], &[("origin", "https://evil.example")], &[("origin", "null")]] {
        for path in [format!("{TASKS}/new"), format!("{TASKS}/{id}"), format!("{TASKS}/{id}/delete")] {
            let a = b.send_with(rt, "POST", &path, headers, &body);
            assert_eq!(a.status, 403, "{path} {headers:?}: {}", a.body);
            assert!(a.body.contains("This form was sent from another site"), "{}", a.body);
        }
    }
    assert_eq!(through_pages(&mut b, rt, TASKS, "", "Title"), before, "nothing was written");
    // The site's own forms pass.
    for headers in [&[("sec-fetch-site", "same-origin")][..], &[("origin", "http://localhost")]] {
        let a = b.send_with(
            rt,
            "POST",
            &format!("{TASKS}/{id}"),
            headers,
            &form(&[("title", "Apple pie"), ("priority", "1"), ("status", "open")]),
        );
        assert_eq!(a.status, 303, "{headers:?}: {}", a.body);
    }
}

fn nothing_is_kept_by_the_cache(rt: &mut Runtime) {
    let mut b = Browser::local();
    // The same address, asked again after a change: the new rows, not the page given before.
    let count = |b: &mut Browser, rt: &mut Runtime| column(&b.get(rt, PROJECTS).body, "Name").len();
    let before = count(&mut b, rt);
    assert_eq!(count(&mut b, rt), before);
    assert_eq!(b.post(rt, &format!("{PROJECTS}/new"), &[("name", "Garden")]).status, 303);
    assert_eq!(count(&mut b, rt), before + 1);
    assert!(b.get(rt, "/admin").body.contains(&format!("{} row(s) · table admin_projects", before + 1)));
    // And the page given to this machine is not given to another one.
    assert_eq!(b.get(rt, PROJECTS).status, 200);
    assert_eq!(Browser::from("10.0.0.7").get(rt, PROJECTS).status, 403);
    assert_eq!(b.get(rt, PROJECTS).status, 200);
    let id = id_of(&mut b, rt, PROJECTS, "Name", "Garden");
    assert_eq!(b.post(rt, &format!("{PROJECTS}/{id}/delete"), &[]).status, 303);
    assert_eq!(count(&mut b, rt), before);
}

fn scenario(database: Option<String>) {
    with_folder("admin", database.clone(), |rt| {
        who_gets_in_without_accounts(rt);
        the_dashboard(rt);
        let (home, work) = creating_rows(rt);
        refused_rows(rt, &home);
        lists(rt, &home, &work);
        changing_rows(rt, &home, &work);
        deleting_rows(rt);
        forms_of_another_site_are_refused(rt);
        nothing_is_kept_by_the_cache(rt);
    });
    with_folder("admin_ids", database, other_ids);
}

const COUNTRIES: &str = "/admin/admin_countries";
const CITIES: &str = "/admin/admin_cities";

/// Models whose ids are texts and UUIDs: a new row is given its id or gets
/// one, paths carry it, and a row others belong to is not deleted.
fn other_ids(rt: &mut Runtime) {
    let mut b = Browser::local();
    assert_eq!(b.get(rt, "/clear").status, 200);
    // A text id is asked for in the form of a new row, and checked like a field.
    let a = b.get(rt, &format!("{COUNTRIES}/new"));
    assert!(
        a.status == 200 && a.body.contains("<label for=\"id\">Id<input type=\"text\" name=\"id\" id=\"id\" value=\"\" required"),
        "{}",
        a.body
    );
    assert_eq!(b.post(rt, &format!("{COUNTRIES}/new"), &[("id", "fr"), ("name", "France")]).status, 303);
    let a = b.post(rt, &format!("{COUNTRIES}/new"), &[("id", "fr"), ("name", "Encore")]);
    assert!(a.status == 422 && a.body.contains("is already taken") && a.body.contains("value=\"Encore\""), "{}", a.body);
    let a = b.post(rt, &format!("{COUNTRIES}/new"), &[("id", " "), ("name", "Nulle part")]);
    assert!(a.status == 422 && a.body.contains("is required"), "{}", a.body);
    assert_eq!(b.post(rt, &format!("{COUNTRIES}/new"), &[("id", "côte d'ivoire/1"), ("name", "Côte d'Ivoire")]).status, 303);
    // Paths write an id as paths do, whatever it holds.
    let a = b.get(rt, COUNTRIES);
    let odd = format!("{COUNTRIES}/c%C3%B4te%20d%27ivoire%2F1");
    assert!(a.body.contains(&format!("href=\"{odd}\"")) && a.body.contains(&format!("href=\"{COUNTRIES}/fr\"")), "{}", a.body);
    assert_eq!(column(&a.body, "Name"), ["Côte d'Ivoire", "France"]);
    let a = b.get(rt, &odd);
    assert!(a.status == 200 && !a.body.contains("name=\"id\"") && a.body.contains(&format!("action=\"{odd}\"")), "{}", a.body);
    assert_eq!(b.post(rt, &odd, &[("name", "Côte-d'Ivoire")]).status, 303);
    assert!(b.get(rt, COUNTRIES).body.contains("Côte-d&#39;Ivoire"));
    assert_eq!(b.get(rt, &format!("{COUNTRIES}/zz")).status, 404);
    assert_eq!(b.post(rt, &format!("{odd}/delete"), &[]).status, 303);

    // A UUID is made: the form of a new row does not ask for it. The kinds with a shape have their fields.
    let a = b.get(rt, &format!("{CITIES}/new"));
    assert!(!a.body.contains("name=\"id\""), "{}", a.body);
    for input in [
        "<input type=\"time\" name=\"opens\" id=\"opens\" value=\"\" step=\"1\">",
        "<input type=\"text\" name=\"badge\" id=\"badge\" value=\"\" placeholder=\"550e8400-e29b-41d4-a716-446655440000\"",
        "<textarea name=\"photo\" id=\"photo\" rows=\"4\" spellcheck=\"false\"></textarea>",
        "<option value=\"fr\">fr · France</option>",
    ] {
        assert!(a.body.contains(input), "{input}: {}", a.body);
    }
    let a = b.post(
        rt,
        &format!("{CITIES}/new"),
        &[("name", "Paris"), ("country_id", "fr"), ("opens", "08:30"), ("photo", "aGk="), ("badge", "nope")],
    );
    assert!(a.status == 422 && a.body.contains("must be a UUID"), "{}", a.body);
    let sent = [("name", "Paris"), ("country_id", "fr"), ("opens", "08:30"), ("photo", "aGk=")];
    assert_eq!(b.post(rt, &format!("{CITIES}/new"), &sent).status, 303);
    let row: serde_json::Value = serde_json::from_str(&b.api(rt, "/city?name=Paris").body).unwrap();
    let id = row["id"].as_str().expect("a UUID").to_string();
    assert_eq!(
        (id.len(), row["opens"].as_str(), row["photo"].as_str(), row["country_id"].as_str()),
        (36, Some("08:30:00"), Some("aGk="), Some("fr"))
    );
    let a = b.get(rt, CITIES);
    assert!(a.body.contains(&format!("href=\"{CITIES}/{id}\"")) && a.body.contains(&format!("href=\"{COUNTRIES}/fr\"")), "{}", a.body);
    let item = format!("{CITIES}/{id}");
    let a = b.get(rt, &item);
    assert!(a.status == 200 && a.body.contains("value=\"08:30:00\"") && a.body.contains(">aGk=</textarea>"), "{}", a.body);
    assert_eq!(b.post(rt, &item, &[("name", "Paris"), ("country_id", "fr"), ("opens", "09:00:30")]).status, 303);
    assert!(b.api(rt, "/city?name=Paris").body.contains("\"opens\":\"09:00:30\""));
    assert_eq!(b.get(rt, &format!("{CITIES}/paris")).status, 404);
    assert_eq!(b.get(rt, &format!("{CITIES}/12")).status, 404);
    // A country a city belongs to is kept, and the page says why.
    let a = b.post(rt, &format!("{COUNTRIES}/fr/delete"), &[]);
    assert!(a.status == 409 && a.body.contains("<h1>Not deleted</h1>") && a.body.contains("admin_cities"), "{}", a.body);
    assert_eq!(b.get(rt, &format!("{COUNTRIES}/fr")).status, 200);
    let a = b.get(rt, &format!("{item}/delete"));
    assert!(a.status == 200 && a.body.contains(&format!("Delete Admin cities #{id}?")), "{}", a.body);
    assert_eq!(b.post(rt, &format!("{item}/delete"), &[]).status, 303);
    assert_eq!(b.post(rt, &format!("{COUNTRIES}/fr/delete"), &[]).status, 303);
}

/// An address no other test, and no earlier run on the same database, uses.
fn address(name: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("{name}-{}-{nanos}-{}@example.com", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

fn sign_up(b: &mut Browser, rt: &mut Runtime, name: &str, email: &str, password: &str) -> Answer {
    b.post(rt, "/register", &[("name", name), ("email", email), ("password", password), ("password_confirmation", password)])
}

fn log_in(b: &mut Browser, rt: &mut Runtime, email: &str, password: &str) -> Answer {
    b.post(rt, "/login", &[("email", email), ("password", password)])
}

const USERS: &str = "/admin/users";

/// With accounts: the administrators get in, and manage the users.
fn with_accounts(database: Option<String>) {
    with_folder("admin_accounts", database, |rt| {
        // Visitors are sent to the login page and come back; a program gets a status. Even from this machine.
        let mut visitor = Browser::local();
        let a = visitor.get(rt, "/admin/users?q=ada");
        assert_eq!((a.status, a.header("location")), (303, Some("/login?next=/admin/users%3Fq%3Dada")), "{}", a.body);
        assert_eq!(visitor.api(rt, "/admin").status, 401);
        assert_eq!(visitor.post(rt, &format!("{USERS}/new"), &[("email", "x@example.com"), ("name", "X")]).status, 303);
        // A user who is not an administrator.
        let (email, password) = (address("user"), "a long password");
        let mut user = Browser::from("10.0.0.7");
        assert_eq!(sign_up(&mut user, rt, "Ada <b>", &email, password).status, 303);
        for path in ["/admin", USERS, &format!("{USERS}/new")] {
            let a = user.get(rt, path);
            assert_eq!(a.status, 403, "{path}: {}", a.body);
            assert!(a.body.contains("<h1>Administrators only</h1>"), "{}", a.body);
        }
        assert_eq!(user.api(rt, "/admin").body, "{\"error\":\"administrators only\"}");
        assert_eq!(user.post(rt, &format!("{USERS}/new"), &[("email", "x@example.com"), ("name", "X")]).status, 403);
        // An administrator, from anywhere.
        let boss_email = address("boss");
        assert_eq!(visitor.api(rt, &format!("/boss?email={}&password=the+password+of+the+boss", encode(&boss_email))).status, 200);
        let mut boss = Browser::from("203.0.113.9");
        assert_eq!(log_in(&mut boss, rt, &boss_email, "the password of the boss").header("location"), Some("/"));
        let a = boss.get(rt, "/admin");
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(
            a.body.contains("<title>Back office</title>") && a.body.contains("<strong><a href=\"/admin\">Back office</a></strong>"),
            "{}",
            a.body
        );
        assert!(
            a.body.contains("<h2><a href=\"/admin/users\">Users</a></h2>")
                && a.body.contains("<a href=\"/admin/admin_notes\">Admin notes</a>"),
            "{}",
            a.body
        );
        // Who looks at the panel, and the way to the account page.
        assert!(a.body.contains(&format!("<a href=\"/account\" title=\"My account\">{boss_email}</a>")), "{}", a.body);

        // The users: what `auth.users` shows, never a hash, a secret nor the version of the sessions.
        let a = boss.get(rt, &format!("{USERS}?q={}", encode(&email)));
        assert_eq!(a.status, 200, "{}", a.body);
        assert_eq!(headings(&a.body), ["Id", "Email", "Name", "Admin", "Two factor", "Created at", "Updated at"]);
        assert_eq!(rows(&a.body).len(), 1, "{}", a.body);
        let row = &rows(&a.body)[0];
        let id = row[0].clone();
        assert_eq!(row[1..5], [email.as_str(), "Ada <b>", "no", "no"]);
        assert!(a.body.contains("<td>Ada &lt;b&gt;</td>"), "{}", a.body);
        let hidden = ["password", "argon2", "$fast", "secret", "session_version", "hash"];
        for page in [
            format!("{USERS}?q={}", encode(&email)),
            format!("{USERS}/{id}"),
            format!("{USERS}/new"),
            format!("{USERS}?sort=email&dir=desc"),
        ] {
            let a = boss.get(rt, &page);
            assert_eq!(a.status, 200, "{page}: {}", a.body);
            let shown = a.body.split("</head>").nth(1).unwrap();
            for word in hidden {
                assert!(!shown.contains(word), "{word} in {page}: {shown}");
            }
        }
        // Neither sorted nor filtered nor searched by what the model does not have.
        assert_eq!(boss.get(rt, &format!("{USERS}?sort=password_hash&session_version=0&q={}", encode(&email))).status, 200);
        assert!(
            rows(&boss.get(rt, &format!("{USERS}?q=%24")).body).iter().all(|r| r.iter().any(|c| c.contains('$'))),
            "a hash is not searched"
        );
        // The filters of the booleans.
        let admins = boss.get(rt, &format!("{USERS}?admin=true&q={}", encode(&boss_email)));
        assert_eq!(column(&admins.body, "Email"), [boss_email.as_str()]);
        assert!(rows(&boss.get(rt, &format!("{USERS}?admin=true&q={}", encode(&email))).body).is_empty());

        // The form of a user: the two-factor codes are the user's to turn on.
        let a = boss.get(rt, &format!("{USERS}/{id}"));
        assert!(a.body.contains(&format!("name=\"email\" id=\"email\" value=\"{email}\" required maxlength=\"254\"")), "{}", a.body);
        assert!(a.body.contains("<input type=\"checkbox\" name=\"admin\" id=\"admin\" value=\"true\">Admin"), "{}", a.body);
        assert!(
            a.body.contains("<input type=\"checkbox\" name=\"two_factor\" id=\"two_factor\" value=\"true\" disabled>Two factor"),
            "{}",
            a.body
        );
        // Making someone an administrator.
        let a = boss.post(rt, &format!("{USERS}/{id}"), &[("email", &email), ("name", "Ada"), ("admin", "true")]);
        assert_eq!((a.status, a.header("location")), (303, Some("/admin/users?notice=saved")), "{}", a.body);
        let a = boss.get(rt, &format!("{USERS}?q={}", encode(&email)));
        assert_eq!(rows(&a.body)[0][1..5], [email.as_str(), "Ada", "yes", "no"]);
        // The user gets in, with the login it had: the password and the sessions are untouched.
        assert_eq!(user.get(rt, "/admin").status, 200);
        assert!(user.get(rt, "/account").body.contains("<li>Role: administrator</li>"));
        let mut again = Browser::from("10.0.0.8");
        assert_eq!(log_in(&mut again, rt, &email, password).header("location"), Some("/"));
        assert_eq!(again.get(rt, "/").body, "Hello Ada");
        // And no more, once the box is unticked.
        assert_eq!(boss.post(rt, &format!("{USERS}/{id}"), &[("email", &email), ("name", "Ada")]).status, 303);
        assert_eq!(user.get(rt, "/admin").status, 403);

        // A request that ticks the box of the two-factor codes all the same is told why.
        let a = boss.post(rt, &format!("{USERS}/{id}"), &[("email", &email), ("name", "Ada"), ("two_factor", "true")]);
        assert_eq!(a.status, 422, "{}", a.body);
        assert!(a.body.contains("can only be turned off here"), "{}", a.body);
        assert_eq!(rows(&boss.get(rt, &format!("{USERS}?q={}", encode(&email))).body)[0][4], "no");
        // The rules of the model: an address, once.
        let a = boss.post(rt, &format!("{USERS}/{id}"), &[("email", "not an address"), ("name", "")]);
        assert_eq!(a.status, 422, "{}", a.body);
        assert!(a.body.contains("must be an email address") && a.body.contains("is required"), "{}", a.body);
        let a = boss.post(rt, &format!("{USERS}/{id}"), &[("email", &boss_email), ("name", "Ada")]);
        assert_eq!(a.status, 422, "{}", a.body);
        assert!(a.body.contains("is already taken"), "{}", a.body);
        // An address is kept as the accounts keep it: in lowercase, so that its user still logs in.
        let moved = address("Moved");
        assert_eq!(boss.post(rt, &format!("{USERS}/{id}"), &[("email", &format!("  {moved} ")), ("name", "Ada")]).status, 303);
        assert_eq!(log_in(&mut Browser::local(), rt, &moved.to_lowercase(), password).status, 303);
        assert_eq!(rows(&boss.get(rt, &format!("{USERS}?q={}", encode(&moved))).body)[0][1], moved.to_lowercase());

        // A user made in the panel has no password: nothing logs in until one is chosen.
        let invited = address("invited");
        let a = boss.post(rt, &format!("{USERS}/new"), &[("email", &invited), ("name", "Invited"), ("two_factor", "true")]);
        assert_eq!(a.status, 303, "{}", a.body);
        assert_eq!(
            rows(&boss.get(rt, &format!("{USERS}?q={}", encode(&invited))).body)[0][1..5],
            [invited.as_str(), "Invited", "no", "no"]
        );
        for attempt in ["", "a long password"] {
            assert_eq!(log_in(&mut Browser::local(), rt, &invited, attempt).status, 422);
        }

        // Rows that belong to a user: the author is chosen among the users, or typed when they are many.
        let a = boss.get(rt, "/admin/admin_notes/new");
        assert!(a.body.contains("<label for=\"author_id\">Author<"), "{}", a.body);
        let a = boss.post(rt, "/admin/admin_notes/new", &[("text", "Hello"), ("author_id", &id)]);
        assert_eq!(a.status, 303, "{}", a.body);
        let a = boss.get(rt, "/admin/admin_notes?q=Hello&sort=id&dir=desc");
        assert!(a.body.contains(&format!("<td><a href=\"/admin/users/{id}\">{id}</a></td>")), "{}", a.body);

        // Deleting a user ends what it could do.
        let invited_id = id_of(&mut boss, rt, USERS, "Email", &invited);
        assert_eq!(boss.post(rt, &format!("{USERS}/{invited_id}/delete"), &[]).status, 303);
        assert!(rows(&boss.get(rt, &format!("{USERS}?q={}", encode(&invited))).body).is_empty());
        // Forms of another site are refused here too.
        let a = boss.send_with(
            rt,
            "POST",
            &format!("{USERS}/{id}"),
            &[("origin", "https://evil.example")],
            &form(&[("email", &moved), ("name", "Ada"), ("admin", "true")]),
        );
        assert_eq!(a.status, 403, "{}", a.body);
        assert_eq!(rows(&boss.get(rt, &format!("{USERS}?q={}", encode(&moved))).body)[0][3], "no");
        // Logged out, the administrator is a visitor again.
        assert_eq!(boss.post(rt, "/logout", &[]).status, 303);
        assert_eq!(boss.get(rt, "/admin").header("location"), Some("/login?next=/admin"));
    });
}

#[test]
fn memory() {
    scenario(None);
    with_accounts(None);
}

#[test]
fn sqlite() {
    let file = std::env::temp_dir().join(format!("facile-admin-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let url = format!("sqlite://{}", file.display());
    scenario(Some(url.clone()));
    // A second start on the same file: the tables are there.
    scenario(Some(url.clone()));
    with_accounts(Some(url));
    let _ = std::fs::remove_file(&file);
}

#[test]
fn memory_file() {
    let dir = std::env::temp_dir().join(format!("facile-admin-memory-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("admin.facile");
    let url = format!("memory://{}", file.display());
    scenario(Some(url.clone()));
    with_accounts(Some(url));
    facile::orm::memory::close(&file);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The address of a server to test on, when its variable gives one.
fn server(variable: &str) -> Option<String> {
    let url = std::env::var(variable).ok().filter(|u| !u.is_empty());
    if url.is_none() {
        eprintln!("{variable} is not set: the admin panel is not tested there");
    }
    url
}

#[test]
fn postgres() {
    let Some(url) = server("FACILE_TEST_POSTGRES") else { return };
    scenario(Some(url.clone()));
    with_accounts(Some(url));
}

#[test]
fn mysql() {
    let Some(url) = server("FACILE_TEST_MYSQL") else { return };
    scenario(Some(url.clone()));
    with_accounts(Some(url));
}

#[test]
fn redis() {
    let Some(url) = server("FACILE_TEST_REDIS") else { return };
    scenario(Some(url.clone()));
    with_accounts(Some(url));
}

#[cfg(feature = "mongodb")]
#[test]
fn mongodb() {
    let Some(url) = server("FACILE_TEST_MONGODB") else { return };
    scenario(Some(url.clone()));
    with_accounts(Some(url));
}

/// Nuage DB in a folder.
#[cfg(feature = "nuage")]
#[test]
fn nuage_in_a_folder() {
    let dir = std::env::temp_dir().join(format!("facile-admin-nuage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let url = format!("nuage://{}", dir.display());
    scenario(Some(url.clone()));
    with_accounts(Some(url.clone()));
    facile::orm::nuage::folder::close(&dir);
    // A second start on the same folder: the tables are there.
    scenario(Some(url));
    facile::orm::nuage::folder::close(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Nuage DB server (its token in `NUAGE_TOKEN`).
#[test]
fn nuage_on_a_server() {
    let Some(url) = server("FACILE_TEST_NUAGE") else { return };
    scenario(Some(url.clone()));
    with_accounts(Some(url));
}

/// An application with a panel for one model (its table: `table`), written with `options` and `rest`.
fn app_with(table: &str, options: &str, rest: &str) -> String {
    format!(
        "items = model(\"{table}\" {{name: field(:text {{required: true max: 80}}) done: :bool}})\n\n\
         app(\"Essai\")\n  |> admin_panel({{models: [items] {options}}})\n{rest}"
    )
}

#[test]
fn what_is_refused_when_the_application_is_written() {
    let model = "items = model(\"adm_refused\" {name: :text})\n\n";
    for (case, said) in [
        ("app(\"X\") |> admin_panel()", "give the models the panel manages: `admin_panel(app {models: [tasks projects]})`"),
        ("app(\"X\") |> admin_panel({models: []})", "give the models the panel manages"),
        ("app(\"X\") |> admin_panel({models: None})", "give the models the panel manages"),
        ("app(\"X\") |> admin_panel([items])", "the options are a record (`admin_panel(app {models: [tasks projects]})`), not [{"),
        ("app(\"X\") |> admin_panel({model: items})", "`model` is not one of its options: models, path, title, per_page, allow"),
        ("app(\"X\") |> admin_panel({models: [\"adm_refused\"]})", "`models` is a list of models made by `model(...)`"),
        ("app(\"X\") |> admin_panel({models: [items |> where(:name \"x\")]})", "each one whole, without `where` nor `limit`"),
        ("app(\"X\") |> admin_panel({models: [items |> limit(3)]})", "each one whole, without `where` nor `limit`"),
        ("app(\"X\") |> admin_panel({models: [items items]})", "the model of the table `adm_refused` is given twice in `models`"),
        ("app(\"X\") |> admin_panel({models: items path: \"admin\"})", "`path` is where the panel goes, a path that starts with `/`"),
        ("app(\"X\") |> admin_panel({models: items path: \"/\"})", "`path` is where the panel goes"),
        (
            "app(\"X\") |> admin_panel({models: items path: \"/admin/:id\"})",
            "without parameters (`{path: \"/backoffice\"}`), not \"/admin/:id\"",
        ),
        ("app(\"X\") |> admin_panel({models: items path: \"/a b\"})", "`path` is where the panel goes"),
        (
            "app(\"X\") |> admin_panel({models: items title: 3})",
            "`title` is the title of the pages, a text (`{title: \"Back office\"}`), not 3",
        ),
        ("app(\"X\") |> admin_panel({models: items title: \" \"})", "`title` is the title of the pages"),
        (
            "app(\"X\") |> admin_panel({models: items per_page: 0})",
            "`per_page` is how many rows a page of a list shows, between 1 and 500 (`{per_page: 50}`), not 0",
        ),
        ("app(\"X\") |> admin_panel({models: items per_page: 501})", "between 1 and 500"),
        ("app(\"X\") |> admin_panel({models: items per_page: \"25\"})", "between 1 and 500"),
        (
            "app(\"X\") |> admin_panel({models: items allow: true})",
            "`allow` is a function that says who gets in, `fn(req)` giving true or false",
        ),
        (
            "app(\"X\") |> admin_panel({models: items}) |> admin_panel({models: items})",
            "this application has an admin panel already: call `admin_panel` once, with all its models",
        ),
        ("admin_panel({models: items})", "the first argument must be an application made by `app(\"name\")`"),
    ] {
        let e = load_error("admin-refused", &[("app.ry", &format!("{model}{case}\n"))]);
        assert!(e.contains(said), "{case}: {e}");
    }
    // One model alone, and options left out by `None` (what `env("X")` gives), are fine.
    let app = format!(
        "{model}app(\"X\") |> admin_panel({{models: items path: None title: env(\"ADM_NO_SUCH_TITLE\") per_page: None allow: None}})\n"
    );
    with_app("admin-accepted", &[("app.ry", &app)], |rt| {
        let a = Browser::local().get(rt, "/admin");
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(a.body.contains("<title>Admin</title>"), "{}", a.body);
    });
}

#[test]
fn the_path_the_title_and_the_rows_of_a_page() {
    // 25 rows a page unless the application says; the panel where it says, under the title it gives.
    let rest = "  |> on_start(fn() = db.insert_all(items, (1..26).map(fn(i) = {name: \"Item {i}\"})))\n";
    let app = app_with("adm_paged", "path: \"/backoffice/\" title: \"Back <office>\"", rest);
    with_app("admin-path", &[("app.ry", &app)], |rt| {
        let mut b = Browser::local();
        assert_eq!(b.get(rt, "/admin").status, 404);
        let a = b.get(rt, "/backoffice");
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(a.body.contains("<title>Back &lt;office&gt;</title>"), "{}", a.body);
        assert!(a.body.contains("<strong><a href=\"/backoffice\">Back &lt;office&gt;</a></strong>"), "{}", a.body);
        assert!(
            a.body.contains("<h2><a href=\"/backoffice/adm_paged\">Adm paged</a></h2><p class=\"muted\">26 row(s) · table adm_paged</p>"),
            "{}",
            a.body
        );
        let a = b.get(rt, "/backoffice/adm_paged/");
        assert!(a.body.contains("<title>Adm paged · Back &lt;office&gt;</title>"), "{}", a.body);
        assert_eq!(rows(&a.body).len(), 25);
        assert!(
            a.body.contains("26 row(s) · page 1 of 2") && a.body.contains("<a href=\"/backoffice/adm_paged?page=2\" rel=\"next\">"),
            "{}",
            a.body
        );
        assert_eq!(column(&b.get(rt, "/backoffice/adm_paged?page=2").body, "Name"), ["Item 26"]);
        // The forms post where the panel is, and come back there.
        let a = b.get(rt, "/backoffice/adm_paged/new");
        assert!(a.body.contains("<form method=\"post\" action=\"/backoffice/adm_paged/new\" class=\"card\">"), "{}", a.body);
        let a = b.post(rt, "/backoffice/adm_paged/new", &[("name", "One more")]);
        assert_eq!(a.header("location"), Some("/backoffice/adm_paged?notice=created"), "{}", a.body);
    });
    let app = app_with("adm_two", "per_page: 2", "  |> on_start(fn() = db.insert_all(items, (1..5).map(fn(i) = {name: \"Item {i}\"})))\n");
    with_app("admin-two", &[("app.ry", &app)], |rt| {
        let a = Browser::local().get(rt, "/admin/adm_two?page=3");
        assert_eq!(column(&a.body, "Name"), ["Item 5"]);
        assert!(a.body.contains("5 row(s) · page 3 of 3"), "{}", a.body);
    });
}

#[test]
fn the_pages_follow_the_language_of_the_application() {
    let app = app_with("adm_fr", "", "  |> settings({lang: \"fr\"})\n");
    with_app("admin-fr", &[("app.ry", &app)], |rt| {
        let mut b = Browser::local();
        let a = b.get(rt, "/admin");
        assert!(a.body.contains("<html lang=\"fr\"") && a.body.contains("0 ligne(s) · table adm_fr"), "{}", a.body);
        assert!(a.body.contains(">Voir</a>") && a.body.contains(">Ajouter</a>"), "{}", a.body);
        let a = b.get(rt, "/admin/adm_fr/new");
        assert!(a.body.contains("<h1>Adm fr: nouvelle ligne</h1>") && a.body.contains("(automatique)"), "{}", a.body);
        assert!(a.body.contains("<button type=\"submit\">Créer</button>"), "{}", a.body);
        assert_eq!(b.post(rt, "/admin/adm_fr/new", &[("name", "Lait"), ("done", "true")]).status, 303);
        let a = b.get(rt, "/admin/adm_fr?notice=created");
        assert!(a.body.contains("La ligne a été créée.") && a.body.contains("1 ligne(s) · page 1 sur 1"), "{}", a.body);
        assert!(a.body.contains("placeholder=\"Rechercher\"") && a.body.contains(">tous</a>") && a.body.contains(">oui</a>"), "{}", a.body);
        assert_eq!(column(&a.body, "Done"), ["oui"]);
        let id = column(&a.body, "Id")[0].clone();
        let a = b.get(rt, &format!("/admin/adm_fr/{id}"));
        assert!(a.body.contains("Enregistrer") && a.body.contains("Supprimer cette ligne"), "{}", a.body);
        let a = b.get(rt, &format!("/admin/adm_fr/{id}/delete"));
        assert!(
            a.body.contains(&format!("Supprimer Adm fr #{id} ? Cette action est définitive.")) && a.body.contains("Annuler"),
            "{}",
            a.body
        );
        assert!(text_of(&b.get(rt, "/admin/adm_fr/999999").body).contains("Aucune ligne n'a cet identifiant."));
        let a = Browser::from("10.0.0.7").get(rt, "/admin");
        assert!(a.body.contains("<h1>Réservé aux administrateurs</h1>"), "{}", a.body);
        let a = b.send_with(rt, "POST", "/admin/adm_fr/new", &[("origin", "https://evil.example")], "name=x");
        assert!(a.status == 403 && a.body.contains("Ce formulaire a été envoyé depuis un autre site"), "{}", a.body);
    });
}

#[test]
fn the_panel_is_not_in_the_api_documentation() {
    let app = app_with("adm_docs", "", "  |> resource(\"/api/items\" items)\n  |> api_docs(\"Items\")\n");
    with_app("admin-docs", &[("app.ry", &app)], |rt| {
        let a = Browser::local().get(rt, "/openapi.json");
        assert_eq!(a.status, 200);
        assert!(a.body.contains("\"/api/items\"") && !a.body.contains("/admin") && !a.body.contains("Admin:"), "{}", a.body);
        assert_eq!(Browser::local().get(rt, "/admin").status, 200);
    });
}

#[test]
fn an_installed_application_keeps_no_copy_of_the_panel() {
    // The service worker of `pwa` saves the pages it sees, for when the network is down: not these.
    let app = app_with("adm_pwa", "path: \"/backoffice\"", "  |> pwa({name: \"Essai\"})\n");
    with_app("admin-pwa", &[("app.ry", &app)], |rt| {
        let a = Browser::local().get(rt, "/sw.js");
        assert_eq!(a.status, 200);
        let always = between(&a.body, "const NETWORK_ONLY = ", ";");
        assert!(always.contains("\"/backoffice\""), "{always}");
        // And the pages of the panel do not register the worker: they have no script at all.
        let a = Browser::local().get(rt, "/backoffice");
        assert!(a.status == 200 && !a.body.contains("<script") && !a.body.contains("manifest"), "{}", a.body);
    });
}

#[test]
fn allow_decides_who_gets_in() {
    // Without accounts: the rule alone, wherever the request comes from.
    let app = app_with("adm_allow", "allow: fn(req) = req.header(\"x-key\") == Some(\"open sesame\")", "");
    with_app("admin-allow", &[("app.ry", &app)], |rt| {
        let mut far = Browser::from("10.0.0.7");
        let a = far.send_with(rt, "GET", "/admin", &[("x-key", "open sesame")], "");
        assert_eq!(a.status, 200, "{}", a.body);
        let a = far.send_with(rt, "POST", "/admin/adm_allow/new", &[("x-key", "open sesame")], "name=Allowed");
        assert_eq!(a.status, 303, "{}", a.body);
        // This machine is no longer let in for being this machine.
        assert_eq!(Browser::local().get(rt, "/admin").status, 403);
        assert_eq!(far.send_with(rt, "GET", "/admin/adm_allow", &[("x-key", "open")], "").status, 403);
        assert_eq!(Browser::local().post(rt, "/admin/adm_allow/new", &[("name", "Refused")]).status, 403);
        let a = far.send_with(rt, "GET", "/admin/adm_allow", &[("x-key", "open sesame")], "");
        assert_eq!(column(&a.body, "Name"), ["Allowed"]);
    });
    // A rule that does not say yes or no stops the request with what to write.
    let app = app_with("adm_allow_bad", "allow: fn(req) = req.header(\"x-key\")", "");
    with_app("admin-allow-bad", &[("app.ry", &app)], |rt| {
        let a = Browser::local().get(rt, "/admin");
        assert_eq!(a.status, 500, "{}", a.body);
        assert!(a.body.contains("`allow` says whether the request gets in: it must give true or false, not None"), "{}", a.body);
    });
    // With accounts: the rule reads the user; visitors go to the login page first.
    let rule = "allow: fn(req) = match req.user()\n    Some(u) -> u.email.ends_with(\"@staff.example.org\")\n    None -> false\n  end";
    let accounts = "  |> auth.accounts({secret: \"the key of the tests of the admin panel, long enough\" hasher: :fast_for_tests})\n";
    let app = app_with("adm_allow_users", rule, accounts);
    with_app("admin-allow-users", &[("app.ry", &app)], |rt| {
        let mut visitor = Browser::local();
        assert_eq!(visitor.get(rt, "/admin").header("location"), Some("/login?next=/admin"));
        assert_eq!(visitor.api(rt, "/admin").status, 401);
        let mut other = Browser::local();
        assert_eq!(sign_up(&mut other, rt, "Other", &address("other"), "a long password").status, 303);
        let a = other.get(rt, "/admin");
        assert_eq!(a.status, 403, "{}", a.body);
        assert!(a.body.contains("<h1>Administrators only</h1>"), "{}", a.body);
        assert_eq!(other.api(rt, "/admin").body, "{\"error\":\"administrators only\"}");
        // Staff gets in without being an administrator: the rule replaced the default one.
        let mut staff = Browser::from("10.0.0.7");
        let email = address("staff").replace("@example.com", "@staff.example.org");
        assert_eq!(sign_up(&mut staff, rt, "Staff", &email, "a long password").status, 303);
        let a = staff.get(rt, "/admin");
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(a.body.contains(&format!("<a href=\"/account\" title=\"My account\">{email}</a>")), "{}", a.body);
    });
}

#[test]
fn a_panel_belongs_to_the_application_that_is_served() {
    let app = "items = model(\"adm_mounted\" {name: :text})\n\n\
               back = app(\"Back\") |> admin_panel({models: [items]})\n\n\
               app(\"Front\") |> mount(\"/back\" back)\n";
    with_app("admin-mounted", &[("app.ry", app)], |rt| {
        let a = Browser::local().get(rt, "/back/admin");
        assert_eq!(a.status, 500, "{}", a.body);
        assert!(a.body.contains("the admin panel belongs to the application that is served: call `admin_panel` on it"), "{}", a.body);
    });
}

#[test]
fn behind_the_shield_the_pages_keep_their_policy() {
    let app = app_with("adm_shield", "", "  |> middleware(mw.shield())\n");
    with_app("admin-shield", &[("app.ry", &app)], |rt| {
        let mut b = Browser::local();
        let a = b.send_with(rt, "GET", "/admin/adm_shield/new", &[("host", "localhost"), ("user-agent", "Mozilla/5.0")], "");
        assert_eq!(a.status, 200, "{}", a.body);
        let policies = a.all("content-security-policy");
        assert_eq!(policies.len(), 1, "{policies:?}");
        assert!(policies[0].starts_with("default-src 'none'; style-src 'self' 'sha256-"), "{policies:?}");
        let style = between(&a.body, "<style>", "</style>");
        assert!(policies[0].contains(&facile::csp::hash_source(style)), "the style of the page is allowed");
        let a = b.send_with(
            rt,
            "POST",
            "/admin/adm_shield/new",
            &[("host", "localhost"), ("user-agent", "Mozilla/5.0"), ("origin", "http://localhost")],
            "name=Shielded",
        );
        assert_eq!(a.status, 303, "{}", a.body);
    });
}

#[test]
fn a_secret_the_model_requires_is_said_above_the_form() {
    let app = "vault = model(\"adm_keys\" {label: field(:text {required: true max: 40}) api_token: field(:text {required: true}) password: :text client_secret: :text})\n\n\
               fn seed() = db.insert(vault {label: \"Made by code\" api_token: \"tok-123456\" password: \"hunter2hunter2\" client_secret: \"s3cr3t-value\"})\n\n\
               app(\"Keys\") |> admin_panel({models: vault}) |> on_start(seed)\n";
    with_app("admin-keys", &[("app.ry", app)], |rt| {
        let mut b = Browser::local();
        // Nothing of the three fields: not their names, not what they hold.
        let a = b.get(rt, "/admin/adm_keys");
        assert_eq!(headings(&a.body), ["Id", "Label", "Created at", "Updated at"]);
        let id = column(&a.body, "Id")[0].clone();
        for page in [
            "/admin/adm_keys".to_string(),
            format!("/admin/adm_keys/{id}"),
            "/admin/adm_keys/new".to_string(),
            "/admin/adm_keys?sort=api_token".to_string(),
        ] {
            let a = b.get(rt, &page);
            for word in ["api_token", "Api token", "tok-123456", "hunter2", "password", "client_secret", "s3cr3t"] {
                assert!(!a.body.split("</head>").nth(1).unwrap().contains(word), "{word} in {page}: {}", a.body);
            }
        }
        assert!(rows(&b.get(rt, "/admin/adm_keys?q=tok-123456").body).is_empty());
        assert_eq!(column(&b.get(rt, "/admin/adm_keys?sort=password&q=made").body, "Label"), ["Made by code"]);
        // A row the form cannot make whole is refused with the reason, not written half.
        let a = b.post(rt, "/admin/adm_keys/new", &[("label", "From the panel"), ("api_token", "forged")]);
        assert_eq!(a.status, 422, "{}", a.body);
        assert!(a.body.contains("<p class=\"error\" role=\"alert\">Some fields are not right: api_token is required</p>"), "{}", a.body);
        assert!(a.body.contains("value=\"From the panel\""), "{}", a.body);
        assert_eq!(rows(&b.get(rt, "/admin/adm_keys").body).len(), 1);
        // Changing the row leaves its secrets alone.
        assert_eq!(b.post(rt, &format!("/admin/adm_keys/{id}"), &[("label", "Renamed"), ("password", "x"), ("api_token", "")]).status, 303);
        assert_eq!(column(&b.get(rt, "/admin/adm_keys").body, "Label"), ["Renamed"]);
    });
}

#[test]
fn every_worker_serves_the_panel() {
    let app = app_with("adm_workers", "", "");
    let files = [("app.ry", app.as_str())];
    with_app("admin-workers", &files, |rt| {
        assert_eq!(Browser::local().post(rt, "/admin/adm_workers/new", &[("name", "Made by one worker")]).status, 303);
    });
    // Another worker, on its own thread with its own copy of the application.
    with_app("admin-workers", &files, |rt| {
        let a = Browser::local().get(rt, "/admin/adm_workers");
        assert_eq!(column(&a.body, "Name"), ["Made by one worker"]);
    });
}

#[test]
fn a_pure_page_of_the_application_is_still_kept() {
    // The panel computes each of its pages; the other pages of the application are kept as before.
    let app = app_with("adm_pure", "", "  |> on_get(\"/pure\" fn(req) = \"always the same\")\n");
    with_app("admin-pure", &[("app.ry", &app)], |rt| {
        let mut b = Browser::local();
        assert_eq!(b.get(rt, "/pure").body, "always the same");
        assert_eq!(b.get(rt, "/admin").status, 200);
        // Asked by another machine after this one: computed again, and refused.
        assert_eq!(Browser::from("10.0.0.7").get(rt, "/admin").status, 403);
        assert_eq!(Browser::from("10.0.0.7").get(rt, "/pure").body, "always the same");
    });
}

#[test]
fn a_relation_is_chosen_in_a_list_until_its_rows_are_too_many() {
    let app = |parents: &str, children: &str, count: u32| {
        format!(
            "parents = model(\"{parents}\" {{name: :text}})\n\n\
             children = model(\"{children}\" {{name: :text parent: belongs_to(\"{parents}\" {{required: true}})}})\n\n\
             app(\"Family\")\n  |> admin_panel({{models: [parents children]}})\n  \
             |> on_start(fn() = db.insert_all(parents, (1..{count}).map(fn(i) = {{name: \"Parent {{i}}\"}})))\n"
        )
    };
    // 200 rows: a list of them, each with its id and its first text.
    with_app("admin-choices", &[("app.ry", &app("adm_parents", "adm_children", 200))], |rt| {
        let a = Browser::local().get(rt, "/admin/adm_children/new");
        assert_eq!(a.status, 200, "{}", a.body);
        let list = between(&a.body, "<label for=\"parent_id\">Parent<select name=\"parent_id\" id=\"parent_id\" required>", "</select>");
        assert_eq!(list.matches("<option").count(), 201, "an empty choice first, then the rows: {list}");
        assert!(list.starts_with("<option value=\"\"></option>") && list.contains(" · Parent 200</option>"), "{list}");
    });
    // One more: their id is typed.
    with_app("admin-choices-many", &[("app.ry", &app("adm_many_parents", "adm_many_children", 201))], |rt| {
        let a = Browser::local().get(rt, "/admin/adm_many_children/new");
        assert!(a.body.contains("<label for=\"parent_id\">Parent<input type=\"number\" name=\"parent_id\" id=\"parent_id\" value=\"\" required step=\"1\"></label>"), "{}", a.body);
    });
}
