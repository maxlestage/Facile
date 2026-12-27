//! Applications answering requests, without the network: routes, pages,
//! middlewares, the cache of pure responses, islands, static files.

use std::path::{Path, PathBuf};
use std::sync::Once;

use facile::runtime::{self, Global, Runtime};
use facile::testing::{parse_response, request};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/apps")
}

fn global() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        runtime::set_global(Global { root: root(), entry: root().join("site/app.ry"), production: false, lang: "en".into() });
    });
}

/// Writes `files` in a new folder, loads its `app.ry`, and runs `f` with it.
fn with_app(name: &str, files: &[(&str, &str)], f: impl FnOnce(&mut Runtime) + Send + 'static) {
    global();
    let dir = std::env::temp_dir().join(format!("facile-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, content) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    let entry = dir.join("app.ry");
    std::thread::Builder::new()
        .stack_size(facile::STACK_SIZE)
        .spawn(move || {
            runtime::prepare_thread();
            let mut rt = Runtime::load(&entry, false).expect("the application loads");
            rt.start(true).expect("it starts");
            f(&mut rt);
        })
        .unwrap()
        .join()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn send(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let (status, headers, body) = parse_response(&rt.respond(&request(method, target, headers, body)));
    Answer { status, headers, body }
}

fn get(rt: &mut Runtime, target: &str) -> Answer {
    send(rt, "GET", target, &[], "")
}

const BASIC: &str = r#"
fn accueil(req) = page({title: "Accueil", description: "Une page.", lang: "fr", url: "https://a.fr/"}, [h1("Bonjour"), p(["<script>"])])
fn bonjour(req) = "Bonjour, {req.params.nom} !"
fn fichier(req) = req.params.chemin
fn info(req) = {path: req.path, query: req.query, agent: req.header("user-agent")}
fn creer(req) = match req.json()
  Ok(v) -> json(v, 201)
  Err(e) -> problem(400, e)
end
fn heure(req) = text(now().second >= 0)
fn absent(req) = None
fn interdit(req) = Err(:forbidden)
fn invalide(req) = Err({status: 422, champ: "titre"})
fn vide(req) = ()
fn redirige(req) = redirect("/ailleurs")
fn cookie(req) = "ok" |> with_cookie("theme", "sombre", {max_age: 60}) |> with_header("x-test", "oui")
fn boom(req) = 1 // 0

app("Base")
  |> on_get("/", accueil)
  |> on_get("/bonjour/:nom", bonjour)
  |> on_get("/fichiers/*chemin", fichier)
  |> on_get("/info", info)
  |> on_post("/creer", creer)
  |> on_get("/heure", heure)
  |> on_get("/absent", absent)
  |> on_get("/interdit", interdit)
  |> on_get("/invalide", invalide)
  |> on_get("/vide", vide)
  |> on_get("/redirige", redirige)
  |> on_get("/cookie", cookie)
  |> on_get("/boom", boom)
"#;

#[test]
fn routes_requests_and_responses() {
    with_app("base", &[("app.ry", BASIC)], |rt| {
        let a = get(rt, "/");
        assert_eq!(a.status, 200);
        assert!(a.body.starts_with("<!doctype html>"), "{}", a.body);
        for part in [
            "<html lang=\"fr\">",
            "<title>Accueil</title>",
            "<meta name=\"description\" content=\"Une page.\">",
            "<link rel=\"canonical\" href=\"https://a.fr/\">",
            "og:title",
            "twitter:card",
            "<h1>Bonjour</h1>",
            "&lt;script&gt;",
        ] {
            assert!(a.body.contains(part), "{part} in {}", a.body);
        }
        assert_eq!(get(rt, "/bonjour/Ada").body, "Bonjour, Ada !");
        assert_eq!(get(rt, "/bonjour/Ada%20L").body, "Bonjour, Ada L !");
        assert_eq!(get(rt, "/fichiers/a/b.txt").body, "a/b.txt");
        let a = send(rt, "GET", "/info?x=1&y=deux", &[("user-agent", "test")], "");
        assert_eq!(a.body, r#"{"path":"/info","query":{"x":"1","y":"deux"},"agent":"test"}"#);
        assert_eq!(a.header("content-type"), Some("application/json"));
        let a = send(rt, "POST", "/creer", &[("content-type", "application/json")], r#"{"a":[1,2.5,null]}"#);
        assert_eq!((a.status, a.body.as_str()), (201, r#"{"a":[1,2.5,null]}"#));
        assert_eq!(send(rt, "POST", "/creer", &[], "{").status, 400);
        assert_eq!(get(rt, "/absent").status, 404);
        assert_eq!(get(rt, "/interdit").status, 403);
        let a = get(rt, "/invalide");
        assert_eq!((a.status, a.body.as_str()), (422, r#"{"status":422,"champ":"titre"}"#));
        assert_eq!(get(rt, "/vide").status, 204);
        let a = get(rt, "/redirige");
        assert_eq!((a.status, a.header("location")), (303, Some("/ailleurs")));
        let a = get(rt, "/cookie");
        assert_eq!(a.header("x-test"), Some("oui"));
        assert!(
            a.header("set-cookie").is_some_and(|c| c.starts_with("theme=sombre; Path=/; Max-Age=60; HttpOnly; SameSite=Lax")),
            "{:?}",
            a.headers
        );
        // Unknown paths, wrong methods, HEAD.
        assert_eq!(get(rt, "/nulle-part").status, 404);
        let a = send(rt, "DELETE", "/bonjour/Ada", &[], "");
        assert_eq!((a.status, a.header("allow")), (405, Some("GET")));
        let a = send(rt, "HEAD", "/bonjour/Ada", &[], "");
        assert_eq!((a.status, a.body.as_str(), a.header("content-length")), (200, "", Some("14")));
        // A failing handler: the message of Rythme during development.
        let a = get(rt, "/boom");
        assert_eq!(a.status, 500);
        assert!(a.body.contains("E008"), "{}", a.body);
    });
}

#[test]
fn pure_responses_are_kept_and_impure_ones_are_not() {
    const APP: &str = r#"
fn pure(req) = "pure {req.params.n}"
fn lit_en_tete(req) = "agent {unwrap_or(req.header("user-agent"), "?")}"
fn horloge(req) = text(time())
fn identifiant(req) = uuid()
app("Cache") |> on_get("/pure/:n", pure) |> on_get("/agent", lit_en_tete) |> on_get("/horloge", horloge) |> on_get("/id", identifiant)
"#;
    with_app("cache", &[("app.ry", APP)], |rt| {
        assert_eq!(get(rt, "/pure/1").body, "pure 1");
        assert_eq!(get(rt, "/pure/1").body, "pure 1");
        assert_eq!(get(rt, "/pure/2").body, "pure 2");
        // A header was read: the response is not given to another client.
        assert_eq!(send(rt, "GET", "/agent", &[("user-agent", "a")], "").body, "agent a");
        assert_eq!(send(rt, "GET", "/agent", &[("user-agent", "b")], "").body, "agent b");
        // The clock was read: computed each time.
        let t1 = get(rt, "/horloge").body;
        std::thread::sleep(std::time::Duration::from_millis(20));
        let t2 = get(rt, "/horloge").body;
        assert_ne!(t1, t2);
        // Chance was drawn: a new identifier each time.
        assert_ne!(get(rt, "/id").body, get(rt, "/id").body);
    });
}

/// What Rythme 4.0 added: names that change, `while`, `return`, loops on
/// one line. A handler changes its own names only, so its response is kept
/// like any pure one; the application itself can be built step by step.
#[test]
fn handlers_use_names_that_change_and_loops() {
    const APP: &str = r#"
fn somme(req)
  total = 0
  for x in 1..int(req.params.n) do total += x
  "somme {total}"
end

fn syracuse(req)
  n = int(req.params.n)
  if n < 1 then return Err({status: 422 n: "doit être positif"})
  pas = 0
  while n != 1 do
    n = if n % 2 == 0 then n // 2 else 3 * n + 1
    pas += 1
  end
  {pas: pas}
end

fn plus_long(req)
  record = ""
  for mot in split(req.params.mots "-") do
    if len(mot) > len(record) then record = mot
  end
  record
end

site = app("Boucles")
site = site |> on_get("/somme/:n" somme) |> on_get("/syracuse/:n" syracuse)
site = site |> on_get("/long/:mots" plus_long)
for nom in ["a" "b"] do site = site |> on_get("/page/{nom}" fn(req) = "page {nom}")
site
"#;
    with_app("boucles", &[("app.ry", APP)], |rt| {
        assert_eq!(get(rt, "/somme/4").body, "somme 10");
        assert_eq!(get(rt, "/somme/4").body, "somme 10");
        assert_eq!(get(rt, "/somme/100").body, "somme 5050");
        assert_eq!(get(rt, "/syracuse/27").body, r#"{"pas":111}"#);
        assert_eq!(get(rt, "/syracuse/0").status, 422);
        assert_eq!(get(rt, "/long/un-deux-trois").body, "trois");
        // Each route made in the loop keeps the name of its own turn.
        assert_eq!(get(rt, "/page/a").body, "page a");
        assert_eq!(get(rt, "/page/b").body, "page b");
    });
}

#[test]
fn read_and_write_file_start_from_the_app_and_are_never_kept() {
    // `read` and `write_file`: a relative path starts from the application's
    // folder, and a response that reads a file is computed again each time.
    const APP: &str = r#"
fn lire(req) = unwrap_or(read("note.txt"), "?")
fn ecrire(req) = match write_file("note.txt", req.params.texte)
  Ok(_) -> "écrit"
  Err(e) -> problem(500, e)
end
fn sonde(req) = debug(req.params.n)
app("REBOL") |> on_get("/lire", lire) |> on_post("/ecrire/:texte", ecrire) |> on_get("/sonde/:n", sonde)
"#;
    with_app("rebol", &[("app.ry", APP), ("note.txt", "un")], |rt| {
        assert_eq!(get(rt, "/lire").body, "un");
        assert_eq!(send(rt, "POST", "/ecrire/deux", &[], "").body, "écrit");
        // The file changed: the first answer was not kept.
        assert_eq!(get(rt, "/lire").body, "deux");
        assert_eq!(get(rt, "/sonde/7").body, "7");
    });
}

/// The files and the other programs of Rythme 4.1: from the application's
/// folder too, and never kept.
#[test]
fn files_and_other_programs_start_from_the_app_and_are_never_kept() {
    const APP: &str = r#"
fn texte(req)
  copy_file("notes/a.txt" "notes/b.txt")?
  read_file("notes/b.txt")
end
fn trouve(req) = find_files("notes" "*.txt")
fn partout(req) = find_files("." "*.txt")
fn deplace(req) = move_file("notes/b.txt" "c.txt")
fn octets(req) = read_bytes("notes/a.txt")
fn dossier(req)
  ici = current_folder()?
  file_exists(join_path([ici "app.ry"]))
end
fn compte(req) = run(["sh" "compte.sh"])
fn dans(req) = run("cat a.txt" {folder: "notes"})
fn somme(req) = ask(["sh" "somme.sh"] [1 2])
fn hasard(req) = random_normal(0 1)
app("Fichiers")
  |> on_get("/texte" texte) |> on_get("/trouve" trouve) |> on_get("/partout" partout) |> on_get("/deplace" deplace)
  |> on_get("/octets" octets) |> on_get("/dossier" dossier) |> on_get("/compte" compte) |> on_get("/dans" dans)
  |> on_get("/somme" somme) |> on_get("/hasard" hasard)
"#;
    let files = [
        ("app.ry", APP),
        ("notes/a.txt", "un"),
        ("compte.sh", "echo x >> compte.log\nwc -l < compte.log | tr -d ' '\n"),
        ("somme.sh", "read question\necho \"{\\\"question\\\": $question}\"\n"),
    ];
    with_app("fichiers", &files, |rt| {
        assert_eq!(get(rt, "/texte").body, "un");
        assert_eq!(get(rt, "/trouve").body, r#"["notes/a.txt","notes/b.txt"]"#);
        assert_eq!(get(rt, "/partout").body, r#"["notes/a.txt","notes/b.txt"]"#);
        assert_eq!(get(rt, "/octets").body, "[117,110]");
        assert_eq!(get(rt, "/deplace").status / 100, 2);
        assert_eq!(get(rt, "/trouve").body, r#"["notes/a.txt"]"#);
        assert_eq!(get(rt, "/partout").body, r#"["c.txt","notes/a.txt"]"#);
        assert_eq!(get(rt, "/dossier").body, "true");
        // The program runs again at each request.
        assert_eq!((get(rt, "/compte").body, get(rt, "/compte").body), ("1".into(), "2".into()));
        assert_eq!(get(rt, "/dans").body, "un");
        assert_eq!(get(rt, "/somme").body, r#"{"question":[1,2]}"#);
        assert_ne!(get(rt, "/hasard").body, get(rt, "/hasard").body);
    });
}

/// The promises of Rythme 5.0 and the loops, default values and changes of a
/// part of 4.1: a broken promise answers 500, as any error.
#[test]
fn promises_in_handlers() {
    const APP: &str = r#"
type Prix = Prix(centimes: Int) where centimes >= 0

fn part(total: Int personnes: Int) -> Int
  requires personnes > 0
  ensures result * personnes <= total
  total // personnes
end

fn partage(req) = "chacun {part(int(req.params.total) int(req.params.n))}"
fn prix(req) = "prix {Prix(int(req.params.n)).centimes}"
fn salut(nom mot = "Bonjour") = "{mot} {nom}"
fn premier(req)
  panier = {fruits: [] n: 0}
  for x in 1..100 do
    if x % 2 == 0 then continue
    if x > 7 then break
    panier.fruits += [x]
    panier.n += 1
  end
  {salut: salut("Ada") panier: panier}
end
app("Promesses") |> on_get("/partage/:total/:n" partage) |> on_get("/prix/:n" prix) |> on_get("/premier" premier)
"#;
    with_app("promesses", &[("app.ry", APP)], |rt| {
        assert_eq!(get(rt, "/partage/12/4").body, "chacun 3");
        // In development, the answer says which promise.
        let a = get(rt, "/partage/12/0");
        assert_eq!(a.status, 500);
        assert!(a.body.contains("E029") && a.body.contains("personnes > 0"), "{}", a.body);
        assert_eq!(get(rt, "/partage/12/4").body, "chacun 3");
        assert_eq!(get(rt, "/prix/250").body, "prix 250");
        assert_eq!(get(rt, "/prix/-1").status, 500);
        assert_eq!(get(rt, "/premier").body, r#"{"salut":"Bonjour Ada","panier":{"fruits":[1,3,5,7],"n":4}}"#);
    });
}

#[test]
fn middlewares_in_rythme_and_in_rust() {
    const APP: &str = r#"
fn journal(req, next)
  res = next(req)
  with_header(res, "x-journal", "{req.path} {res.status}")
end
fn garde(req, next) = if req.query == {secret: "oui"} then next({..req, invite: "Ada"}) else problem(401, "non")
fn bonjour(req) = "Bonjour {unwrap_or(get(req, "invite"), "?")}"
fn ecrire(req) = "écrit"
prive = app("Privé") |> on_get("/", bonjour) |> middleware(garde)
app("MW")
  |> on_get("/", bonjour)
  |> on_post("/ecrire", ecrire)
  |> mount("/prive", prive)
  |> middleware(journal)
  |> middleware(mw.shield())
  |> middleware(mw.cors(["https://ami.fr"]))
  |> middleware(mw.timing())
"#;
    with_app("mw", &[("app.ry", APP)], |rt| {
        let a = get(rt, "/");
        assert_eq!((a.status, a.body.as_str()), (200, "Bonjour ?"));
        assert_eq!(a.header("x-journal"), Some("/ 200"));
        assert!(a.header("content-security-policy").is_some_and(|c| c.contains("wasm-unsafe-eval")));
        assert_eq!(a.header("x-frame-options"), Some("SAMEORIGIN"));
        assert!(a.header("x-request-id").is_some_and(|i| i.len() == 16));
        assert!(a.header("server-timing").is_some());
        // A mounted application with its own middleware.
        assert_eq!(get(rt, "/prive").status, 401);
        assert_eq!(get(rt, "/prive?secret=oui").body, "Bonjour Ada");
        // WAF and robots.
        assert_eq!(get(rt, "/?q=1%27%20UNION%20SELECT%20motdepasse").status, 403);
        assert_eq!(get(rt, "/?x=%3Cscript%3Ealert(1)%3C/script%3E").status, 403);
        assert_eq!(get(rt, "/static/..%2f..%2fetc/passwd").status, 403);
        assert_eq!(get(rt, "/.env").status, 404);
        assert_eq!(send(rt, "GET", "/", &[("user-agent", "sqlmap/1.7")], "").status, 404);
        // CSRF: a form sent by another site.
        assert_eq!(send(rt, "POST", "/ecrire", &[("sec-fetch-site", "cross-site")], "").status, 403);
        assert_eq!(send(rt, "POST", "/ecrire", &[("origin", "https://pirate.fr"), ("host", "localhost")], "").status, 403);
        assert_eq!(send(rt, "POST", "/ecrire", &[("sec-fetch-site", "same-origin")], "").status, 200);
        // CORS, with a preflight request.
        let a = send(rt, "OPTIONS", "/ecrire", &[("origin", "https://ami.fr"), ("access-control-request-method", "POST")], "");
        assert_eq!((a.status, a.header("access-control-allow-origin")), (204, Some("https://ami.fr")));
        assert_eq!(a.header("access-control-allow-methods"), Some("GET, POST, PUT, PATCH, DELETE, OPTIONS"));
        // Each header once: a browser that reads the origin twice refuses the answer.
        for name in ["access-control-allow-origin", "access-control-allow-methods", "vary"] {
            assert_eq!(a.headers.iter().filter(|(k, _)| k == name).count(), 1, "{name}: {:?}", a.headers);
        }
        // An origin that is not allowed is told nothing.
        let a = send(rt, "OPTIONS", "/ecrire", &[("origin", "https://autre.fr"), ("access-control-request-method", "POST")], "");
        assert_eq!((a.status, a.header("access-control-allow-origin"), a.header("access-control-allow-methods")), (204, None, None));
        let a = send(rt, "GET", "/", &[("origin", "https://ami.fr")], "");
        assert_eq!(a.header("access-control-allow-origin"), Some("https://ami.fr"));
        let a = send(rt, "GET", "/", &[("origin", "https://autre.fr")], "");
        assert_eq!(a.header("access-control-allow-origin"), None);
        // Compression of a large response: Brotli for who accepts it, gzip for who names only gzip.
        let a = send(rt, "GET", "/_facile/facile.js", &[("accept-encoding", "gzip, br")], "");
        assert_eq!(a.header("content-encoding"), Some("br"));
        let a = send(rt, "GET", "/_facile/facile.js", &[("accept-encoding", "gzip")], "");
        assert_eq!(a.header("content-encoding"), Some("gzip"));
    });
}

#[test]
fn rate_limits_and_authentication() {
    const APP: &str = r#"
fn ok(req) = "ok"
admin = app("Admin") |> on_get("/", ok) |> middleware(mw.basic_auth("ada", "lovelace"))
api = app("API") |> on_get("/", ok) |> middleware(mw.bearer("0123456789abcdef0123"))
app("Limites")
  |> on_get("/", ok)
  |> mount("/admin", admin)
  |> mount("/api", api)
  |> middleware(mw.rate_limit(3))
  |> settings({client_ip: :forwarded})
"#;
    with_app("limits", &[("app.ry", APP)], |rt| {
        let ip = [("x-forwarded-for", "203.0.113.9")];
        for _ in 0..3 {
            assert_eq!(send(rt, "GET", "/", &ip, "").status, 200);
        }
        let a = send(rt, "GET", "/", &ip, "");
        assert_eq!(a.status, 429);
        assert!(a.header("retry-after").is_some());
        assert_eq!(send(rt, "GET", "/", &[("x-forwarded-for", "203.0.113.10")], "").status, 200);
        let other = |n: u8| format!("198.51.100.{n}");
        assert_eq!(send(rt, "GET", "/admin", &[("x-forwarded-for", &other(1))], "").status, 401);
        // ada:lovelace
        assert_eq!(
            send(rt, "GET", "/admin", &[("x-forwarded-for", &other(2)), ("authorization", "Basic YWRhOmxvdmVsYWNl")], "").status,
            200
        );
        assert_eq!(send(rt, "GET", "/api", &[("x-forwarded-for", &other(3)), ("authorization", "Bearer faux")], "").status, 401);
        assert_eq!(
            send(rt, "GET", "/api", &[("x-forwarded-for", &other(4)), ("authorization", "Bearer 0123456789abcdef0123")], "").status,
            200
        );
    });
}

const COMPTEUR: &str = r#"
fn init(props) = {n: props.depart}
fn update(etat, message) = match message
  :plus -> {..etat, n: etat.n + 1}
end
fn view(etat) = div({class: "compteur"}, [button({on_click: :plus}, ["+"]), strong([etat.n])])
component = {name: "compteur", init, update, view}
"#;

#[test]
fn islands_static_files_and_markdown() {
    const APP: &str = r#"
use client/compteur
guide = unwrap_or(read_file("guide.md"), "")
fn accueil(req) = page({title: "Îlot"}, [island(compteur.component, {depart: 41}), markdown(guide)])
app("Îlots") |> on_get("/", accueil) |> assets("/static", "public")
"#;
    with_app(
        "islands",
        &[
            ("app.ry", APP),
            ("client/compteur.ry", COMPTEUR),
            ("public/style.css", "body { color: red; }"),
            ("guide.md", "## Le guide\n\n```rythme\nfn f(x) = x\n```"),
        ],
        |rt| {
            let a = get(rt, "/");
            assert!(a.body.contains("<facile-island data-component=\"compteur\" data-props=\"{&quot;depart&quot;:41}\" data-src=\"/_facile/client/compteur.ry\"><div class=\"compteur\"><button>+</button><strong>41</strong></div></facile-island>"), "{}", a.body);
            assert!(a.body.contains("<script type=\"module\" src=\"/_facile/facile.js\"></script>"));
            assert!(a.body.contains("<h2 id=\"le-guide\">"), "{}", a.body);
            assert!(a.body.contains("<span class=\"tok-keyword\">fn</span>"));
            assert_eq!(get(rt, "/_facile/client/compteur.ry").body, COMPTEUR);
            let a = get(rt, "/_facile/facile.wasm");
            assert_eq!((a.status, a.header("content-type")), (200, Some("application/wasm")));
            let a = get(rt, "/static/style.css");
            assert_eq!((a.status, a.body.as_str()), (200, "body { color: red; }"));
            let etag = a.header("etag").unwrap().to_string();
            assert_eq!(send(rt, "GET", "/static/style.css", &[("if-none-match", &etag)], "").status, 304);
            assert_eq!(get(rt, "/static/../app.ry").status, 404);
        },
    );
}

#[test]
fn the_new_application_and_the_examples_load() {
    global();
    let dir = std::env::temp_dir().join(format!("facile-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_facile")).arg("new").arg(&dir).status().unwrap();
    assert!(status.success());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for app in [dir.clone(), repo.join("examples/taches"), repo.join("site"), repo.join("bench/app.ry")] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_facile")).arg("check").arg(&app).output().unwrap();
        assert!(
            out.status.success(),
            "{}: {}{}",
            app.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
