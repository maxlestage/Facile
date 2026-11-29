//! Bodies as they came: `req.bytes()`, `binary`, forms that carry files
//! (`req.multipart()`), on every protocol the engine speaks.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use facile::runtime::Runtime;
use facile::testing::{parse_response_bytes, request_bytes};
use support::{sockets, with_app};

const APP: &str = r#"
## The body sent back as it came, with its media type.
fn echo(req) = binary(req.bytes() unwrap_or(req.header("content-type") "application/octet-stream"))

## What a body holds, read as bytes and as text.
fn sizes(req) = {bytes: len(req.bytes()) text: len(req.body())}

fn described(f) = {name: f.name filename: f.filename content_type: f.content_type size: f.size first: first(f.bytes()) text: f.body()}

## A form with files: its fields, and what is known of each file.
fn upload(req)
  form = req.multipart({max_file: 1000 max_files: 3})?
  {fields: form.fields files: form.files.map(described) form: req.form()}
end

## The file of a form, saved under a name of ours, then sent back from the disk.
fn photo(req)
  form = req.multipart()?
  match form.files
    [f .._] -> do
      path = f.save("uploads/{f.name}-{f.size}.bin")?
      send_file(path) |> with_header("content-type" f.content_type)
    end
    [] -> problem(422 "no file")
  end
end

## A file of a form kept in the database, then sent from it.
photos = model("photos" {caption: field(:text) image: field(:binary)})

fn store(req)
  sent = req.multipart()?
  row = db.insert(photos {caption: sent.fields.title image: sent.files[0]})?
  {id: row.id}
end

fn shown(req)
  row = db.find(photos parse_int(req.params.id)?)?
  binary(row.image "image/png")
end

## The file of a form, sent back as it came.
fn back(req)
  sent = req.multipart()?
  file = sent.files[0]
  binary(file file.content_type)
end

## A file sent by the application, through a middleware written in Rythme.
fn stamp(req next) = next(req) |> with_header("x-seen" "yes")

app("Bodies")
  |> models([photos])
  |> on_post("/photos" store)
  |> on_get("/photos/:id" shown)
  |> on_post("/back" back)
  |> on_post("/echo" echo)
  |> on_any("/sizes" sizes)
  |> on_post("/upload" upload)
  |> on_post("/photo" photo)
  |> middleware(stamp)
"#;

/// Every byte, from 0 to 255, then a few that are not UTF-8.
fn all_bytes() -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..=255).collect();
    bytes.extend_from_slice(b"\xff\xfe\x00\xc3\x28\x89PNG\r\n\x1a\n");
    bytes
}

struct Raw {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Raw {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn send(rt: &mut Runtime, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Raw {
    let out = rt.respond(&request_bytes(method, target, headers, body));
    let (status, headers, body) = parse_response_bytes(&out);
    Raw { status, headers, body: body.to_vec() }
}

fn json(raw: &Raw) -> serde_json::Value {
    serde_json::from_slice(&raw.body).unwrap_or_else(|_| panic!("not JSON: {}", raw.text()))
}

/// A form with a text field and two files, as a browser sends it.
fn form(boundary: &str) -> Vec<u8> {
    let png = all_bytes();
    facile::multipart::write(
        boundary,
        &[
            ("title", None, "Vacances à Brest".as_bytes()),
            ("photo", Some(("C:\\Photos\\plage.png", "image/png")), &png),
            ("note", Some(("note.txt", "text/plain")), b"hello"),
        ],
    )
}

#[test]
fn the_body_as_it_came() {
    with_app("bytes", &[("app.ry", APP)], |rt| {
        let bytes = all_bytes();
        let a = send(rt, "POST", "/echo", &[("content-type", "image/png")], &bytes);
        assert_eq!(a.status, 200);
        assert_eq!(a.header("content-type"), Some("image/png"));
        assert_eq!(a.body, bytes, "every byte comes back as it was sent");
        // Through the middleware of the application, the bytes stay.
        assert_eq!(a.header("x-seen"), Some("yes"));
        // Without a type: bytes of no particular kind.
        let a = send(rt, "POST", "/echo", &[], b"\x00\x01");
        assert_eq!((a.header("content-type"), a.body.as_slice()), (Some("application/octet-stream"), &b"\x00\x01"[..]));
        // `req.body()` stays the text: what is not UTF-8 is replaced.
        let a = json(&send(rt, "POST", "/sizes", &[], b"\xff\xfeab"));
        assert_eq!((a["bytes"].as_i64(), a["text"].as_i64()), (Some(4), Some(4)));
        let a = json(&send(rt, "POST", "/sizes", &[], "é".as_bytes()));
        assert_eq!((a["bytes"].as_i64(), a["text"].as_i64()), (Some(2), Some(1)));
    });
}

#[test]
fn what_reads_the_body_is_never_given_again_from_the_cache() {
    with_app("bytes-cache", &[("app.ry", APP)], |rt| {
        // The same GET, with two bodies: each gets its own answer.
        for body in [&b"abc"[..], b"abcdef", b"", b"abcdefgh"] {
            let a = json(&send(rt, "GET", "/sizes", &[], body));
            assert_eq!(a["bytes"].as_u64(), Some(body.len() as u64));
        }
    });
}

#[test]
fn binary_wants_bytes() {
    let app = r#"
fn bad(req) = binary([1 2 300])
fn worse(req) = binary("not Base64!")
fn kind(req) = binary([1] 42)
fn base64(req) = binary("aGVsbG8=" "text/plain")
app("B") |> on_get("/bad" bad) |> on_get("/worse" worse) |> on_get("/kind" kind) |> on_get("/base64" base64)
"#;
    with_app("bytes-bad", &[("app.ry", app)], |rt| {
        for path in ["/bad", "/worse", "/kind"] {
            let a = send(rt, "GET", path, &[], b"");
            assert_eq!(a.status, 500, "{path}");
        }
        // A Base64 text, as a `:binary` field holds it.
        assert_eq!(send(rt, "GET", "/base64", &[], b"").body, b"hello");
    });
}

#[test]
fn a_form_with_files() {
    with_app("multipart", &[("app.ry", APP)], |rt| {
        let boundary = "----WebKitFormBoundary7MA4YWxkTrZu0gW";
        let kind = format!("multipart/form-data; boundary={boundary}");
        let a = send(rt, "POST", "/upload", &[("content-type", &kind)], &form(boundary));
        assert_eq!(a.status, 200, "{}", a.text());
        let a = json(&a);
        assert_eq!(a["fields"], serde_json::json!({"title": "Vacances à Brest"}));
        // `req.form()` reads the fields of such a form too.
        assert_eq!(a["form"], serde_json::json!({"title": "Vacances à Brest"}));
        let files = a["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        // The folders a browser may add are not part of the name.
        assert_eq!(files[0]["name"], "photo");
        assert_eq!(files[0]["filename"], "plage.png");
        assert_eq!(files[0]["content_type"], "image/png");
        assert_eq!(files[0]["size"].as_u64(), Some(all_bytes().len() as u64));
        assert_eq!(files[0]["first"], serde_json::json!(0));
        assert_eq!(files[1]["text"], "hello");
        assert_eq!(files[1]["first"], serde_json::json!(104));
    });
}

#[test]
fn a_file_saved_then_sent_back() {
    with_app("multipart-save", &[("app.ry", APP)], |rt| {
        let kind = "multipart/form-data; boundary=xyz";
        let a = send(rt, "POST", "/photo", &[("content-type", kind)], &form("xyz"));
        assert_eq!(a.status, 200, "{}", a.text());
        assert_eq!(a.header("content-type"), Some("image/png"));
        assert_eq!(a.body, all_bytes());
        let saved = facile::runtime::resolve(&format!("uploads/photo-{}.bin", all_bytes().len()));
        assert_eq!(std::fs::read(&saved).unwrap(), all_bytes());
        // A form without a file.
        let empty = facile::multipart::write("xyz", &[("title", None, b"x")]);
        assert_eq!(send(rt, "POST", "/photo", &[("content-type", kind)], &empty).status, 422);
    });
}

#[test]
fn a_file_kept_in_the_database_and_sent_back() {
    with_app("multipart-db", &[("app.ry", APP)], |rt| {
        let kind = "multipart/form-data; boundary=xyz";
        let a = send(rt, "POST", "/photos", &[("content-type", kind)], &form("xyz"));
        assert_eq!(a.status, 200, "{}", a.text());
        let id = json(&a)["id"].as_i64().unwrap();
        let a = send(rt, "GET", &format!("/photos/{id}"), &[], b"");
        assert_eq!((a.status, a.header("content-type")), (200, Some("image/png")));
        assert_eq!(a.body, all_bytes());
        // The file itself, sent back without a list of bytes on the way.
        let a = send(rt, "POST", "/back", &[("content-type", kind)], &form("xyz"));
        assert_eq!((a.status, a.header("content-type"), a.header("x-seen")), (200, Some("image/png"), Some("yes")));
        assert_eq!(a.body, all_bytes());
    });
}

#[test]
fn forms_that_cannot_be_read() {
    with_app("multipart-refused", &[("app.ry", APP)], |rt| {
        let kind = "multipart/form-data; boundary=xyz";
        // Not such a form: 415.
        let a = send(rt, "POST", "/upload", &[("content-type", "application/json")], b"{}");
        assert_eq!(a.status, 415, "{}", a.text());
        assert!(a.text().contains("multipart/form-data"), "{}", a.text());
        // Cut short, without a boundary, a part without a name: 400.
        let whole = form("xyz");
        for body in [&whole[..whole.len() - 30], b"no boundary here", b"--xyz\r\ncontent-type: text/plain\r\n\r\nx\r\n--xyz--"] {
            let a = send(rt, "POST", "/upload", &[("content-type", kind)], body);
            assert_eq!(a.status, 400, "{}", a.text());
        }
        // Past a limit of the route (`max_file: 1000`, `max_files: 3`): 413.
        let big = vec![7u8; 1001];
        let body = facile::multipart::write("xyz", &[("f", Some(("big.bin", "application/octet-stream")), &big)]);
        let a = send(rt, "POST", "/upload", &[("content-type", kind)], &body);
        assert_eq!(a.status, 413);
        assert!(a.text().contains("`f`"), "{}", a.text());
        let four: Vec<facile::multipart::Written<'_>> = (0..4).map(|_| ("f", Some(("a.txt", "text/plain")), &b"a"[..])).collect();
        let a = send(rt, "POST", "/upload", &[("content-type", kind)], &facile::multipart::write("xyz", &four));
        assert_eq!(a.status, 413, "{}", a.text());
        // Past the body limit of the application, the engine answers before the handler.
    });
}

#[test]
fn options_of_multipart_say_what_to_write() {
    for (options, says) in [
        ("{max_size: 3}", "`max_size` is not an option of `req.multipart`"),
        ("{max_file: \"big\"}", "`max_file` is a whole number"),
        ("12", "the options are a record"),
    ] {
        let source = format!(
            "fn up(req) = req.multipart({options})\napp(\"M\") |> on_post(\"/\" up) |> on_error(fn(req message) = status(text(message) 500))\n"
        );
        let says = says.to_string();
        with_app("multipart-options", &[("app.ry", &source)], move |rt| {
            let a = send(rt, "POST", "/", &[("content-type", "multipart/form-data; boundary=b")], b"--b--");
            assert!(a.status == 500 && a.text().contains(&says), "{}", a.text());
        });
    }
}

#[test]
fn a_file_is_saved_inside_the_application_only() {
    let source =
        "fn up(req)\n  form = req.multipart()?\n  f = form.files[0]\n  f.save(\"../outside.bin\")\nend\napp(\"M\") |> on_post(\"/\" up)\n";
    with_app("multipart-outside", &[("app.ry", source)], |rt| {
        let body = facile::multipart::write("b", &[("f", Some(("a.bin", "x/y")), b"1")]);
        let a = send(rt, "POST", "/", &[("content-type", "multipart/form-data; boundary=b")], &body);
        assert_eq!(a.status, 500);
        assert!(!facile::runtime::resolve("../outside.bin").exists());
    });
}

// ----- over the network -------------------------------------------------------

/// A request on a connection of its own, with a body of any bytes.
fn http(port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Raw {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(&head(port, method, target, headers, body)).unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    raw(&bytes)
}

fn head(port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head =
        format!("{method} {target} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

fn raw(bytes: &[u8]) -> Raw {
    let (status, headers, body) = parse_response_bytes(bytes);
    Raw { status, headers, body: body.to_vec() }
}

#[test]
fn bytes_and_forms_over_http_1_1() {
    let server = sockets::serve("bodies-http1", APP, 2);
    let bytes = all_bytes();
    let a = http(server.port, "POST", "/echo", &[("content-type", "image/png")], &bytes);
    assert_eq!((a.status, a.header("x-seen")), (200, Some("yes")));
    assert_eq!(a.body, bytes);
    let kind = "multipart/form-data; boundary=xyz";
    let a = http(server.port, "POST", "/photo", &[("content-type", kind)], &form("xyz"));
    assert_eq!((a.status, a.body.as_slice()), (200, bytes.as_slice()));
    let a = http(server.port, "POST", "/upload", &[("content-type", kind)], b"--xyz\r\nbroken");
    assert_eq!(a.status, 400);
}

#[cfg(feature = "tls")]
mod secure {
    use super::*;
    use support::secure::{self, H2};

    #[test]
    fn bytes_and_forms_over_tls_and_http_2() {
        let (server, cert) = secure::serve("bodies-tls", APP, 2, true);
        let bytes = all_bytes();
        // HTTP/1.1 over TLS.
        let mut stream = secure::connect(server.port, &cert, &["http/1.1"]);
        stream.write_all(&head(server.port, "POST", "/echo", &[("content-type", "image/png")], &bytes)).unwrap();
        let a = raw(&secure::read_all(&mut stream));
        assert_eq!((a.status, a.header("x-seen")), (200, Some("yes")));
        assert_eq!(a.body, bytes);
        let mut stream = secure::connect(server.port, &cert, &["http/1.1"]);
        stream
            .write_all(&head(server.port, "POST", "/photo", &[("content-type", "multipart/form-data; boundary=xyz")], &form("xyz")))
            .unwrap();
        let a = raw(&secure::read_all(&mut stream));
        assert_eq!((a.status, a.body.as_slice()), (200, bytes.as_slice()));
        // HTTP/2.
        let mut h2 = H2::connect(server.port, &cert);
        h2.request_with_body(1, "POST", "/echo", &[("content-type", "image/png")], &bytes);
        let (a, body) = h2.response_bytes(1);
        assert_eq!((a.status, a.header("x-seen")), (200, Some("yes")));
        assert_eq!(body, bytes);
        h2.request_with_body(3, "POST", "/photo", &[("content-type", "multipart/form-data; boundary=xyz")], &form("xyz"));
        let (a, body) = h2.response_bytes(3);
        assert_eq!((a.status, a.header("content-type")), (200, Some("image/png")));
        assert_eq!(body, bytes);
        h2.request_with_body(5, "POST", "/upload", &[("content-type", "multipart/form-data; boundary=xyz")], b"--xyz\r\nbroken");
        assert_eq!(h2.response(5).status, 400);
    }
}
