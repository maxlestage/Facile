//! HPACK (RFC 7541): how HTTP/2 writes header fields. Both sides keep a
//! table of the fields already sent, so that a field seen before travels as
//! one byte.

use std::collections::VecDeque;

use super::huffman;

/// The table every connection starts with (appendix A).
pub const STATIC: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

/// The size of the table a connection starts with, and the largest we keep.
pub const TABLE_SIZE: usize = 4096;

/// A header block that cannot be read: the connection is over (the tables
/// of the two sides no longer agree).
#[derive(Debug, PartialEq)]
pub struct Bad;

type Field = (Box<[u8]>, Box<[u8]>);

/// The fields a side added, the newest first, within a size.
#[derive(Default)]
struct Table {
    fields: VecDeque<Field>,
    size: usize,
    max: usize,
}

impl Table {
    fn new() -> Table {
        Table { fields: VecDeque::new(), size: 0, max: TABLE_SIZE }
    }

    fn resize(&mut self, max: usize) {
        self.max = max;
        self.evict(0);
    }

    /// Makes room for `more` bytes.
    fn evict(&mut self, more: usize) {
        while self.size + more > self.max {
            match self.fields.pop_back() {
                Some((n, v)) => self.size -= n.len() + v.len() + 32,
                None => break,
            }
        }
    }

    fn add(&mut self, name: &[u8], value: &[u8]) {
        let size = name.len() + value.len() + 32;
        self.evict(size);
        // A field larger than the table empties it, and is not kept.
        if size <= self.max {
            self.fields.push_front((name.into(), value.into()));
            self.size += size;
        }
    }
}

/// Reads an integer whose first byte keeps `prefix` bits for it (5.1).
pub(super) fn integer(block: &[u8], at: &mut usize, prefix: u8) -> Result<usize, Bad> {
    let mask = (1u16 << prefix) as usize - 1;
    let first = *block.get(*at).ok_or(Bad)? as usize & mask;
    *at += 1;
    if first < mask {
        return Ok(first);
    }
    let mut value = mask;
    let mut shift = 0;
    loop {
        let b = *block.get(*at).ok_or(Bad)? as usize;
        *at += 1;
        // Numbers here are sizes and positions in a table: 28 bits are plenty.
        if shift > 21 {
            return Err(Bad);
        }
        value += (b & 127) << shift;
        shift += 7;
        if b & 128 == 0 {
            return Ok(value);
        }
    }
}

pub(super) fn write_integer(value: usize, prefix: u8, first: u8, out: &mut Vec<u8>) {
    let mask = (1usize << prefix) - 1;
    if value < mask {
        out.push(first | value as u8);
        return;
    }
    out.push(first | mask as u8);
    let mut rest = value - mask;
    while rest >= 128 {
        out.push(rest as u8 | 128);
        rest >>= 7;
    }
    out.push(rest as u8);
}

/// Writes a text: in the Huffman code when that is shorter.
pub(super) fn write_text(text: &[u8], out: &mut Vec<u8>) {
    let short = huffman::encoded_len(text);
    if short < text.len() {
        write_integer(short, 7, 0x80, out);
        huffman::encode(text, out);
    } else {
        write_integer(text.len(), 7, 0, out);
        out.extend_from_slice(text);
    }
}

/// Reads the header blocks a client sends.
pub struct Decoder {
    table: Table,
    /// The texts of the field being read, when they came in the Huffman code.
    name: Vec<u8>,
    value: Vec<u8>,
}

impl Default for Decoder {
    fn default() -> Decoder {
        Decoder { table: Table::new(), name: Vec::new(), value: Vec::new() }
    }
}

/// Where a text of the field being read is.
enum Text {
    /// In the block, between these positions.
    Plain(usize, usize),
    /// In the decoder's own buffer (it was in the Huffman code).
    Decoded,
}

impl Decoder {
    /// Reads a text of the block: its place, or its bytes decoded in `into`.
    fn text(block: &[u8], at: &mut usize, into: &mut Vec<u8>) -> Result<Text, Bad> {
        let coded = *block.get(*at).ok_or(Bad)? & 0x80 != 0;
        let len = integer(block, at, 7)?;
        let end = at.checked_add(len).filter(|e| *e <= block.len()).ok_or(Bad)?;
        let start = std::mem::replace(at, end);
        if coded {
            into.clear();
            if !huffman::decode(&block[start..end], into) {
                return Err(Bad);
            }
            Ok(Text::Decoded)
        } else {
            Ok(Text::Plain(start, end))
        }
    }

    /// Gives each field of a whole header block to `field`, in order.
    pub fn decode(&mut self, block: &[u8], field: &mut dyn FnMut(&[u8], &[u8])) -> Result<(), Bad> {
        let mut at = 0;
        let mut started = false;
        while at < block.len() {
            let first = block[at];
            if first & 0x80 != 0 {
                // A field of a table.
                let index = integer(block, &mut at, 7)?;
                let (name, value) = self.get(index)?;
                field(name, value);
            } else if first & 0xe0 == 0x20 {
                // The client changes the size of its table: only before the fields, within what we allow.
                let max = integer(block, &mut at, 5)?;
                if started || max > TABLE_SIZE {
                    return Err(Bad);
                }
                self.table.resize(max);
                continue;
            } else {
                // A field written out; its name may be the one of a table's field.
                let (keep, prefix) = if first & 0x40 != 0 { (true, 6) } else { (false, 4) };
                let index = integer(block, &mut at, prefix)?;
                let mut name_buf = std::mem::take(&mut self.name);
                let mut value_buf = std::mem::take(&mut self.value);
                let read = (|| {
                    let name = if index == 0 { Some(Self::text(block, &mut at, &mut name_buf)?) } else { None };
                    let value = Self::text(block, &mut at, &mut value_buf)?;
                    let name: &[u8] = match &name {
                        None => self.get(index)?.0,
                        Some(Text::Plain(a, b)) => &block[*a..*b],
                        Some(Text::Decoded) => &name_buf,
                    };
                    let value: &[u8] = match value {
                        Text::Plain(a, b) => &block[a..b],
                        Text::Decoded => &value_buf,
                    };
                    field(name, value);
                    Ok(keep.then(|| (Box::<[u8]>::from(name), Box::<[u8]>::from(value))))
                })();
                self.name = name_buf;
                self.value = value_buf;
                if let Some((name, value)) = read? {
                    self.table.add(&name, &value);
                }
            }
            started = true;
        }
        Ok(())
    }

    fn get(&self, index: usize) -> Result<(&[u8], &[u8]), Bad> {
        match index {
            0 => Err(Bad),
            1..=61 => {
                let (n, v) = STATIC[index - 1];
                Ok((n.as_bytes(), v.as_bytes()))
            }
            _ => self.table.fields.get(index - 62).map(|(n, v)| (&**n, &**v)).ok_or(Bad),
        }
    }
}

/// The names whose fields are the same from one response to the next: they
/// are added to the table, and travel as one byte afterwards.
fn repeats(name: &[u8]) -> bool {
    matches!(
        name,
        b"content-type"
            | b"cache-control"
            | b"vary"
            | b"content-encoding"
            | b"content-security-policy"
            | b"x-content-type-options"
            | b"x-frame-options"
            | b"referrer-policy"
            | b"permissions-policy"
            | b"cross-origin-opener-policy"
            | b"cross-origin-embedder-policy"
            | b"cross-origin-resource-policy"
            | b"strict-transport-security"
            | b"access-control-allow-origin"
            | b"access-control-allow-credentials"
            | b"access-control-expose-headers"
            | b"content-language"
            | b"alt-svc"
            | b"allow"
            | b"upgrade"
            | b"x-robots-tag"
    )
}

/// The place in the static table of the names responses carry.
fn static_name(name: &[u8]) -> usize {
    match name {
        b"accept-ranges" => 18,
        b"access-control-allow-origin" => 20,
        b"age" => 21,
        b"allow" => 22,
        b"cache-control" => 24,
        b"content-disposition" => 25,
        b"content-encoding" => 26,
        b"content-language" => 27,
        b"content-length" => 28,
        b"content-location" => 29,
        b"content-range" => 30,
        b"content-type" => 31,
        b"date" => 33,
        b"etag" => 34,
        b"expires" => 36,
        b"last-modified" => 44,
        b"link" => 45,
        b"location" => 46,
        b"retry-after" => 53,
        b"server" => 54,
        b"set-cookie" => 55,
        b"strict-transport-security" => 56,
        b"vary" => 59,
        b"www-authenticate" => 61,
        _ => 0,
    }
}

/// Writes the header blocks of the responses.
pub struct Encoder {
    table: Table,
    /// The size to announce at the start of the next block: the client asked for a smaller table.
    announce: Option<usize>,
}

impl Default for Encoder {
    fn default() -> Encoder {
        Encoder { table: Table::new(), announce: None }
    }
}

impl Encoder {
    /// The client says how large a table it keeps for us (`SETTINGS_HEADER_TABLE_SIZE`).
    pub fn limit(&mut self, max: usize) {
        let max = max.min(TABLE_SIZE);
        if max != self.table.max {
            self.table.resize(max);
            self.announce = Some(max);
        }
    }

    /// Starts a block with the status of a response.
    pub fn status(&mut self, status: u16, out: &mut Vec<u8>) {
        if let Some(max) = self.announce.take() {
            write_integer(max, 5, 0x20, out);
        }
        let index = match status {
            200 => 8,
            204 => 9,
            206 => 10,
            304 => 11,
            400 => 12,
            404 => 13,
            500 => 14,
            _ => 0,
        };
        if index > 0 {
            out.push(0x80 | index);
        } else {
            // Not added to the table, with the name of the eighth field.
            out.push(8);
            let s = status.clamp(100, 999);
            out.extend_from_slice(&[3, b'0' + (s / 100) as u8, b'0' + (s / 10 % 10) as u8, b'0' + (s % 10) as u8]);
        }
    }

    /// Adds a field to the block. The name is in lower case.
    pub fn field(&mut self, name: &[u8], value: &[u8], out: &mut Vec<u8>) {
        let named = static_name(name);
        if repeats(name) && value.len() <= 1024 {
            if let Some(i) = self.table.fields.iter().position(|(n, v)| **n == *name && **v == *value) {
                return write_integer(62 + i, 7, 0x80, out);
            }
            // Written out, and added to the table.
            write_integer(named, 6, 0x40, out);
            if named == 0 {
                write_text(name, out);
            }
            write_text(value, out);
            self.table.add(name, value);
            return;
        }
        // A cookie is never added to a table, here or by a proxy on the way.
        let (prefix, first) = if name == b"set-cookie" { (4, 0x10) } else { (4, 0) };
        write_integer(named, prefix, first, out);
        if named == 0 {
            write_text(name, out);
        }
        write_text(value, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn fields(d: &mut Decoder, block: &[u8]) -> Result<Vec<(String, String)>, Bad> {
        let mut out = Vec::new();
        d.decode(block, &mut |n, v| out.push((String::from_utf8_lossy(n).into_owned(), String::from_utf8_lossy(v).into_owned())))?;
        Ok(out)
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn integers() {
        // RFC 7541, appendix C.1.
        let mut out = Vec::new();
        write_integer(10, 5, 0, &mut out);
        assert_eq!(out, [10]);
        out.clear();
        write_integer(1337, 5, 0, &mut out);
        assert_eq!(out, [31, 154, 10]);
        assert_eq!(integer(&out, &mut 0, 5), Ok(1337));
        out.clear();
        write_integer(42, 8, 0, &mut out);
        assert_eq!(out, [42]);
        for n in [0, 1, 30, 31, 32, 126, 127, 128, 255, 256, 16383, 16384, 1 << 20] {
            for prefix in 1..=8 {
                out.clear();
                write_integer(n, prefix, 0, &mut out);
                let mut at = 0;
                assert_eq!(integer(&out, &mut at, prefix), Ok(n));
                assert_eq!(at, out.len());
            }
        }
        // Cut short, and far too large.
        assert_eq!(integer(&[31, 154], &mut 0, 5), Err(Bad));
        assert_eq!(integer(&[31, 255, 255, 255, 255, 255, 1], &mut 0, 5), Err(Bad));
    }

    #[test]
    fn the_requests_of_the_rfc() {
        // Appendix C.3 (without Huffman) and C.4 (with): three requests on one connection.
        for blocks in [
            [
                "8286 8441 0f77 7777 2e65 7861 6d70 6c65 2e63 6f6d",
                "8286 84be 5808 6e6f 2d63 6163 6865",
                "8287 85bf 400a 6375 7374 6f6d 2d6b 6579 0c63 7573 746f 6d2d 7661 6c75 65",
            ],
            [
                "8286 8441 8cf1 e3c2 e5f2 3a6b a0ab 90f4 ff",
                "8286 84be 5886 a8eb 1064 9cbf",
                "8287 85bf 4088 25a8 49e9 5ba9 7d7f 8925 a849 e95b b8e8 b4bf",
            ],
        ] {
            let mut d = Decoder::default();
            assert_eq!(
                fields(&mut d, &hex(blocks[0])).unwrap(),
                pairs(&[(":method", "GET"), (":scheme", "http"), (":path", "/"), (":authority", "www.example.com")])
            );
            assert_eq!(d.table.size, 57);
            assert_eq!(
                fields(&mut d, &hex(blocks[1])).unwrap(),
                pairs(&[
                    (":method", "GET"),
                    (":scheme", "http"),
                    (":path", "/"),
                    (":authority", "www.example.com"),
                    ("cache-control", "no-cache")
                ])
            );
            assert_eq!(d.table.size, 110);
            assert_eq!(
                fields(&mut d, &hex(blocks[2])).unwrap(),
                pairs(&[
                    (":method", "GET"),
                    (":scheme", "https"),
                    (":path", "/index.html"),
                    (":authority", "www.example.com"),
                    ("custom-key", "custom-value")
                ])
            );
            assert_eq!(d.table.size, 164);
            assert_eq!(d.table.fields.len(), 3);
        }
    }

    #[test]
    fn a_small_table_forgets_its_oldest_fields() {
        // Appendix C.5: responses, in a table of 256 bytes.
        let mut d = Decoder::default();
        d.table.resize(256);
        let first = hex(
            "4803 3330 3258 0770 7269 7661 7465 611d 4d6f 6e2c 2032 3120 4f63 7420 3230 3133 2032 303a 3133 3a32 3120 474d 546e 1768 7474 7073 3a2f 2f77 7777 2e65 7861 6d70 6c65 2e63 6f6d",
        );
        assert_eq!(fields(&mut d, &first).unwrap().len(), 4);
        assert_eq!(d.table.size, 222);
        assert_eq!(fields(&mut d, &hex("4803 3330 37c1 c0bf")).unwrap()[0], (":status".to_string(), "307".to_string()));
        assert_eq!(d.table.size, 222);
        assert_eq!(&*d.table.fields[0].1, b"307");
        assert_eq!(d.table.fields.len(), 4);
    }

    #[test]
    fn blocks_that_cannot_be_read() {
        let mut d = Decoder::default();
        // No field at this place of the tables, the place zero, a text longer than the block,
        // a text that is not in the Huffman code, a table larger than allowed, resized after a field.
        for bad in ["be", "80", "4005 6162", "0081 ff 00", "3fe1 ff03", "82 20"] {
            assert_eq!(fields(&mut d, &hex(bad)), Err(Bad), "{bad}");
        }
        // The size of the table, changed before the fields.
        assert!(fields(&mut d, &hex("20 82")).is_ok());
        assert_eq!(d.table.max, 0);
        assert!(fields(&mut d, &hex("400a 6375 7374 6f6d 2d6b 6579 0c63 7573 746f 6d2d 7661 6c75 65")).is_ok());
        assert!(d.table.fields.is_empty());
    }

    #[test]
    fn responses_come_back_as_they_were_written() {
        let mut e = Encoder::default();
        let mut d = Decoder::default();
        let csp = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'";
        let mut sizes = Vec::new();
        for (status, date) in [(200, "Sat, 28 Nov 2026 10:00:00 GMT"), (200, "Sat, 28 Nov 2026 10:00:01 GMT"), (418, "x")] {
            let list = [
                ("content-type", "text/html; charset=utf-8"),
                ("content-security-policy", csp),
                ("set-cookie", "session=abc; HttpOnly"),
                ("x-custom", "Été"),
                ("date", date),
                ("content-length", "12"),
            ];
            let mut block = Vec::new();
            e.status(status, &mut block);
            for (n, v) in list {
                e.field(n.as_bytes(), v.as_bytes(), &mut block);
            }
            let mut expected = pairs(&list);
            expected.insert(0, (":status".to_string(), status.to_string()));
            assert_eq!(fields(&mut d, &block).unwrap(), expected);
            sizes.push(block.len());
        }
        // The fields that repeat travel as one byte the second time; cookies never enter a table.
        assert!(sizes[1] + 40 < sizes[0], "{sizes:?}");
        assert_eq!(e.table.fields.len(), 2);
        assert_eq!(d.table.fields.len(), 2);
        // A client that keeps a smaller table is told the new size, and both sides forget.
        e.limit(0);
        let mut block = Vec::new();
        e.status(200, &mut block);
        e.field(b"content-type", b"text/html; charset=utf-8", &mut block);
        assert_eq!(block[0], 0x20);
        assert_eq!(fields(&mut d, &block).unwrap().len(), 2);
        assert!(e.table.fields.is_empty() && d.table.fields.is_empty());
    }
}
