//! In production: `mw.https()` and a server that speaks HTTPS itself. A
//! program of its own: production is decided once per program.

mod support;

use facile::testing::{parse_response, request};
use support::{in_production, with_app};

const APP: &str = r#"
fn home(req) = with_cookie(text("ok") "sid" "1")

app("Prod") |> middleware(mw.https()) |> middleware(mw.security_headers()) |> on_get("/" home)
"#;

#[test]
fn a_request_over_the_servers_own_https_is_not_redirected() {
    in_production();
    with_app("https-production", &[("app.ry", APP)], |rt| {
        let mut answer = |secure: bool, headers: &[(&str, &str)]| {
            let mut req = request("GET", "/a?b=1", headers, "");
            req.secure = secure;
            let (status, headers, _) = parse_response(&rt.respond(&req));
            (status, headers.into_iter().find(|(k, _)| k == "location").map(|(_, v)| v))
        };
        // Behind a proxy that says the client came in plain HTTP: sent to HTTPS.
        assert_eq!(
            answer(false, &[("host", "example.com"), ("x-forwarded-proto", "http")]),
            (308, Some("https://example.com/a?b=1".to_string()))
        );
        assert_eq!(answer(false, &[("x-forwarded-proto", "https")]).0, 404);
        // Over the server's own HTTPS, a header written by the client changes nothing: no endless redirect.
        assert_eq!(answer(true, &[("host", "example.com"), ("x-forwarded-proto", "http")]), (404, None));
        // Cookies are `Secure`, and browsers are told to come back over HTTPS.
        let mut req = request("GET", "/", &[], "");
        req.secure = true;
        let (status, headers, _) = parse_response(&rt.respond(&req));
        assert_eq!(status, 200);
        let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        assert!(header("set-cookie").unwrap().ends_with("; Secure"));
        assert_eq!(header("strict-transport-security"), Some("max-age=31536000; includeSubDomains"));
    });
}
