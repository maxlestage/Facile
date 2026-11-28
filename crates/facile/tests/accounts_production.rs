//! Accounts and sessions in production: `Secure` cookies, Argon2id with
//! its real cost, the hasher of tests refused, a reset link that is never
//! printed. A program of its own: production is decided once per program.

mod support;

use facile::runtime::Runtime;
use support::{in_production, load_error, send, with_app, Answer};

const KEY: &str = "a key of at least thirty-two bytes, for the tests";

fn app(options: &str) -> String {
    format!(
        "fn home(req) = match req.user()\n  Some(u) -> \"Hello {{u.name}}\"\n  None -> \"Hello stranger\"\nend\n\n\
         fn visit(req) = \"ok\" |> with_session({{n: 1}})\n\n\
         app(\"Essai\")\n  |> auth.accounts({{secret: \"{KEY}\" {options}}})\n  |> on_get(\"/\" home)\n  |> on_get(\"/visit\" visit)\n"
    )
}

fn post(rt: &mut Runtime, target: &str, cookie: &str, body: &str) -> Answer {
    send(rt, "POST", target, &[("accept", "text/html"), ("content-type", "application/x-www-form-urlencoded"), ("cookie", cookie)], body)
}

fn cookie_of(a: &Answer, name: &str) -> String {
    let line = a
        .all("set-cookie")
        .into_iter()
        .find(|c| c.starts_with(&format!("{name}=")))
        .unwrap_or_else(|| panic!("{name} in {:?}", a.all("set-cookie")));
    line.split(';').next().unwrap().to_string()
}

#[test]
fn the_hasher_of_tests_is_refused() {
    in_production();
    let e = load_error("production-fast", &[("app.ry", &app("hasher: :fast_for_tests"))]);
    assert!(e.contains("it is refused in production"), "{e}");
    assert!(e.contains("Remove the option to hash with Argon2id"), "{e}");
}

#[test]
fn cookies_are_secure_and_passwords_cost_their_real_price() {
    in_production();
    let email = format!(
        "prod-{}-{}@example.com",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    );
    with_app("production-real", &[("app.ry", &app(""))], move |rt| {
        let fields = format!("name=Ada&email={email}&password=long+enough&password_confirmation=long+enough");
        let a = post(rt, "/register", "", &fields);
        assert_eq!(a.status, 303, "{}", a.body);
        let line = a.all("set-cookie").into_iter().find(|c| c.starts_with("facile_user=")).unwrap().to_string();
        assert!(line.ends_with("; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax; Secure"), "{line}");
        let login = cookie_of(&a, "facile_user");
        assert_eq!(send(rt, "GET", "/", &[("cookie", &login)], "").body, "Hello Ada");
        // The session of the application too.
        let a = send(rt, "GET", "/visit", &[], "");
        assert!(a.header("set-cookie").unwrap().ends_with("; HttpOnly; SameSite=Lax; Secure"), "{:?}", a.header("set-cookie"));
        // Argon2id with OWASP's parameters: the right password, a wrong one, an unknown address.
        let credentials = |password: &str| format!("email={email}&password={password}");
        assert_eq!(post(rt, "/login", "", &credentials("long+enough")).status, 303);
        assert_eq!(post(rt, "/login", "", &credentials("something+else")).status, 422);
        assert_eq!(post(rt, "/login", "", "email=nobody-at-all%40example.com&password=long+enough").status, 422);
        if facile::orm::kind() != "memory" {
            let (_, rows) = facile::orm::raw(&format!("SELECT password_hash FROM users WHERE email = '{email}'"), Vec::new()).unwrap();
            assert!(rows[0][0].as_text().starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{:?}", rows[0][0]);
        }
        // Without a mailer the link is never printed: a line on the error output says what to do.
        facile::rythme::io::capture();
        let a = post(rt, "/forgot-password", "", &format!("email={email}"));
        let shown = facile::rythme::io::take_captured();
        assert_eq!(a.status, 200);
        assert!(shown.contains("nothing sends the link") && shown.contains("mailer: fn(link)"), "{shown}");
        assert!(!shown.contains("token=") && !shown.contains("reset-password"), "{shown}");
    });
}
