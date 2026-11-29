//! Forms that carry files: `multipart/form-data` (RFC 7578).
//!
//! A body is cut in parts by a boundary its `Content-Type` names; each part
//! has a few header lines (`Content-Disposition: form-data; name="avatar";
//! filename="me.png"`, `Content-Type: image/png`) and its content, bytes of
//! any kind. Nothing is copied here: a part's content is a place in the body.

/// One part of a form: a field, or a file when it has a file name.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The name of the field of the form.
    pub name: String,
    /// The name the browser gave to the file, without any folder; `None`
    /// for a field that is not a file.
    pub filename: Option<String>,
    pub content_type: Option<String>,
    /// Where its content is in the body.
    pub start: usize,
    pub end: usize,
}

/// Why a body is not read.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The request does not say it is `multipart/form-data` (415).
    NotMultipart,
    /// The body is not what its boundary announces (400).
    Malformed(&'static str),
    /// More parts than allowed (413).
    TooManyParts(usize),
    /// More files than allowed (413).
    TooManyFiles(usize),
    /// A file larger than allowed (413): the name of its field.
    FileTooLarge(String, usize),
    /// A field that is not a file larger than allowed (413).
    FieldTooLarge(String, usize),
}

/// The limits of a form, under the limit of the whole body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub max_parts: usize,
    pub max_files: usize,
    pub max_file: usize,
    pub max_field: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_parts: 100, max_files: 20, max_file: usize::MAX, max_field: 1 << 20 }
    }
}

/// The boundary a `Content-Type` names, when it is `multipart/form-data`.
pub fn boundary(content_type: &str) -> Option<&str> {
    let (kind, rest) = content_type.split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    for param in rest.split(';') {
        let Some((k, v)) = param.split_once('=') else { continue };
        if k.trim().eq_ignore_ascii_case("boundary") {
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            // RFC 2046: 1 to 70 characters.
            return (!v.is_empty() && v.len() <= 70 && v.bytes().all(|b| (0x20..0x7f).contains(&b))).then_some(v);
        }
    }
    None
}

fn find(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < from + needle.len() {
        return None;
    }
    let first = needle[0];
    let last = haystack.len() - needle.len();
    let mut i = from;
    while i <= last {
        i += haystack[i..=last].iter().position(|b| *b == first)?;
        if &haystack[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The parameters of a header value: `form-data; name="a"; filename="b.png"`.
fn params(value: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = value.as_bytes();
    let mut i = value.find(';').map_or(bytes.len(), |p| p + 1);
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b';') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b';' {
            i += 1;
        }
        let key = value[start..i].trim().to_ascii_lowercase();
        if i >= bytes.len() || bytes[i] == b';' {
            continue;
        }
        i += 1;
        let mut val = Vec::new();
        if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                // `\"` is a quote in the name; a lone backslash (a Windows path) stays.
                if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'"') {
                    i += 1;
                }
                val.push(bytes[i]);
                i += 1;
            }
            i += 1;
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b';' {
                i += 1;
            }
            val.extend_from_slice(value[start..i].trim().as_bytes());
        }
        if !key.is_empty() {
            out.push((key, String::from_utf8_lossy(&val).into_owned()));
        }
    }
    out
}

/// A file name as the browser sent it, without the folders some add
/// (`C:\photos\me.png`, `../../etc/passwd`): what follows the last `/` or `\`.
pub fn base_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    base.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// `%22` and the like in a name written as browsers write it
/// (`filename*=UTF-8''na%C3%AFve.txt`).
fn percent(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads the parts of `body`, cut by `boundary`.
pub fn parse(body: &[u8], boundary: &str, limits: &Limits) -> Result<Vec<Part>, Problem> {
    let mut delimiter = Vec::with_capacity(boundary.len() + 4);
    delimiter.extend_from_slice(b"\r\n--");
    delimiter.extend_from_slice(boundary.as_bytes());
    // The first boundary may start the body, without the line break before it.
    let mut at = if body.starts_with(&delimiter[2..]) {
        delimiter.len() - 2
    } else {
        match find(body, 0, &delimiter) {
            Some(i) => i + delimiter.len(),
            None => return Err(Problem::Malformed("the boundary is not in the body")),
        }
    };
    let mut parts = Vec::new();
    let mut files = 0;
    loop {
        // After a boundary: `--` ends the form, a line break starts a part.
        let rest = &body[at..];
        if rest.starts_with(b"--") {
            return Ok(parts);
        }
        // (Spaces may follow a boundary, before its line break.)
        let mut skip = 0;
        while rest.get(skip).is_some_and(|b| *b == b' ' || *b == b'\t') {
            skip += 1;
        }
        if !rest[skip..].starts_with(b"\r\n") {
            return Err(Problem::Malformed("a boundary is followed by neither a line break nor `--`"));
        }
        at += skip + 2;
        if parts.len() >= limits.max_parts {
            return Err(Problem::TooManyParts(limits.max_parts));
        }
        // The headers of the part, up to an empty line.
        let head_end = if body[at..].starts_with(b"\r\n") {
            at
        } else {
            match find(body, at, b"\r\n\r\n") {
                Some(i) => i + 2,
                None => return Err(Problem::Malformed("a part has no end of headers")),
            }
        };
        if head_end - at > 16 * 1024 {
            return Err(Problem::Malformed("the headers of a part are too long"));
        }
        let mut name = None;
        let mut filename = None;
        let mut content_type = None;
        for line in body[at..head_end].split(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
            let Some((k, v)) = line.split_once(':') else { continue };
            if k.trim().eq_ignore_ascii_case("content-disposition") {
                let mut starred = None;
                for (key, value) in params(v) {
                    match key.as_str() {
                        "name" => name = Some(value),
                        "filename" => filename = Some(value),
                        "filename*" => starred = value.split_once("''").map(|(_, n)| percent(n)),
                        _ => {}
                    }
                }
                if starred.is_some() {
                    filename = starred;
                }
            } else if k.trim().eq_ignore_ascii_case("content-type") {
                content_type = Some(v.trim().to_string());
            }
        }
        let Some(name) = name else { return Err(Problem::Malformed("a part has no name")) };
        let start = head_end + 2;
        let Some(end) = find(body, start - 2, &delimiter) else {
            return Err(Problem::Malformed("a part has no closing boundary"));
        };
        let end = end.max(start);
        let size = end - start;
        match &filename {
            Some(_) => {
                files += 1;
                if files > limits.max_files {
                    return Err(Problem::TooManyFiles(limits.max_files));
                }
                if size > limits.max_file {
                    return Err(Problem::FileTooLarge(name, limits.max_file));
                }
            }
            None if size > limits.max_field => return Err(Problem::FieldTooLarge(name, limits.max_field)),
            None => {}
        }
        parts.push(Part { name, filename: filename.map(|f| base_name(&f)), content_type, start, end });
        at = find(body, start - 2, &delimiter).map_or(body.len(), |i| i + delimiter.len());
    }
}

/// A part to write: a name, a file name and a media type when it is a
/// file, and its content.
pub type Written<'a> = (&'a str, Option<(&'a str, &'a str)>, &'a [u8]);

/// Writes a form: what a browser sends, for the tests.
pub fn write(boundary: &str, parts: &[Written<'_>]) -> Vec<u8> {
    let quoted = |s: &str| s.replace('\\', "\\\\").replace('"', "%22").replace(['\r', '\n'], " ");
    let mut out = Vec::new();
    for (name, file, content) in parts {
        out.extend_from_slice(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"{}\"", quoted(name)).as_bytes());
        if let Some((filename, kind)) = file {
            out.extend_from_slice(format!("; filename=\"{}\"\r\ncontent-type: {kind}", quoted(filename)).as_bytes());
        }
        out.extend_from_slice(b"\r\n\r\n");
        out.extend_from_slice(content);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content<'a>(body: &'a [u8], p: &Part) -> &'a [u8] {
        &body[p.start..p.end]
    }

    #[test]
    fn boundaries() {
        assert_eq!(boundary("multipart/form-data; boundary=abc"), Some("abc"));
        assert_eq!(boundary("Multipart/Form-Data; charset=utf-8; boundary=\"a b\""), Some("a b"));
        assert_eq!(boundary("multipart/form-data"), None);
        assert_eq!(boundary("multipart/form-data; boundary="), None);
        assert_eq!(boundary("multipart/mixed; boundary=abc"), None);
        assert_eq!(boundary("application/json"), None);
        assert_eq!(boundary(&format!("multipart/form-data; boundary={}", "x".repeat(71))), None);
    }

    #[test]
    fn a_form_as_a_browser_sends_it() {
        let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nBonjour \xc3\xa0 tous\r\n\
            --XyZ\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"C:\\photos\\moi.png\"\r\nContent-Type: image/png\r\n\r\n\x89PNG\r\n\x1a\n\x00\xff\r\n\
            --XyZ\r\nContent-Disposition: form-data; name=\"empty\"; filename=\"\"\r\nContent-Type: application/octet-stream\r\n\r\n\r\n\
            --XyZ--\r\n";
        let parts = parse(body, "XyZ", &Limits::default()).unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!((parts[0].name.as_str(), parts[0].filename.as_deref()), ("title", None));
        assert_eq!(content(body, &parts[0]), "Bonjour à tous".as_bytes());
        // The folders a browser adds are not part of the name.
        assert_eq!(parts[1].filename.as_deref(), Some("moi.png"));
        assert_eq!(parts[1].content_type.as_deref(), Some("image/png"));
        assert_eq!(content(body, &parts[1]), b"\x89PNG\r\n\x1a\n\x00\xff");
        assert_eq!((parts[2].filename.as_deref(), content(body, &parts[2])), (Some(""), &b""[..]));
    }

    #[test]
    fn what_is_written_is_read_back() {
        let bytes: Vec<u8> = (0..=255).collect();
        let body =
            write("b0undary", &[("a", None, b"1"), ("f", Some(("x \"y\".bin", "application/octet-stream")), &bytes), ("z", None, b"")]);
        let parts = parse(&body, "b0undary", &Limits::default()).unwrap();
        assert_eq!(parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a", "f", "z"]);
        assert_eq!(content(&body, &parts[1]), &bytes[..]);
        assert_eq!(parts[1].filename.as_deref(), Some("x %22y%22.bin"));
        assert_eq!(content(&body, &parts[2]), b"");
    }

    #[test]
    fn names() {
        assert_eq!(base_name("../../etc/passwd"), "passwd");
        assert_eq!(base_name("C:\\Users\\ada\\cv.pdf"), "cv.pdf");
        assert_eq!(base_name("a\u{0}b.txt"), "ab.txt");
        assert_eq!(base_name("dossier/"), "");
        let p = params("form-data; name=\"a\\\"b\"; filename*=UTF-8''na%C3%AFve.txt; x=y");
        assert_eq!(p[0], ("name".to_string(), "a\"b".to_string()));
        assert_eq!(p[1].0, "filename*");
        assert_eq!(p[2], ("x".to_string(), "y".to_string()));
        let body = b"--b\r\ncontent-disposition: form-data; name=f; filename=\"a.txt\"; filename*=UTF-8''na%C3%AFve.txt\r\n\r\nx\r\n--b--";
        let parts = parse(body, "b", &Limits::default()).unwrap();
        assert_eq!(parts[0].filename.as_deref(), Some("naïve.txt"));
    }

    #[test]
    fn bodies_that_are_not_forms() {
        let limits = Limits::default();
        assert!(matches!(parse(b"", "b", &limits), Err(Problem::Malformed(_))));
        assert!(matches!(parse(b"hello", "b", &limits), Err(Problem::Malformed(_))));
        // A part that never ends, a part without a name, a boundary followed by something else.
        assert!(matches!(
            parse(b"--b\r\ncontent-disposition: form-data; name=\"a\"\r\n\r\nvalue", "b", &limits),
            Err(Problem::Malformed(_))
        ));
        assert!(matches!(parse(b"--b\r\ncontent-type: text/plain\r\n\r\nvalue\r\n--b--", "b", &limits), Err(Problem::Malformed(_))));
        assert!(matches!(parse(b"--bX\r\n\r\n--b--", "b", &limits), Err(Problem::Malformed(_))));
        assert!(matches!(parse(b"--b\r\ncontent-disposition: form-data; name=\"a\"", "b", &limits), Err(Problem::Malformed(_))));
        // An empty form.
        assert_eq!(parse(b"--b--\r\n", "b", &limits), Ok(vec![]));
        // Text before the first boundary is not part of the form.
        let body = b"preamble\r\n--b\r\ncontent-disposition: form-data; name=\"a\"\r\n\r\n1\r\n--b--\r\nepilogue";
        assert_eq!(parse(body, "b", &limits).unwrap().len(), 1);
    }

    #[test]
    fn limits() {
        let body = write("b", &[("a", None, b"12345"), ("f", Some(("a.bin", "x/y")), b"123456789"), ("g", Some(("b.bin", "x/y")), b"1")]);
        let all = Limits::default();
        assert_eq!(parse(&body, "b", &all).unwrap().len(), 3);
        assert_eq!(parse(&body, "b", &Limits { max_parts: 2, ..all }), Err(Problem::TooManyParts(2)));
        assert_eq!(parse(&body, "b", &Limits { max_files: 1, ..all }), Err(Problem::TooManyFiles(1)));
        assert_eq!(parse(&body, "b", &Limits { max_file: 8, ..all }), Err(Problem::FileTooLarge("f".into(), 8)));
        assert_eq!(parse(&body, "b", &Limits { max_file: 9, ..all }).unwrap().len(), 3);
        assert_eq!(parse(&body, "b", &Limits { max_field: 4, ..all }), Err(Problem::FieldTooLarge("a".into(), 4)));
    }
}
