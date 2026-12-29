//! Saving a web page's text to saved/: the page is fetched (curl), its
//! reading text taken from the HTML, and written as a note: title, URL, "saved
//! DATE", --, the text (headings as bullets, lines wrapped at 100 columns),
//! and a glossary of the links it mentions ([^n] markers).
//!
//! The reading text: the page's <article>, else <main>, else <body>; without
//! comments, scripts, styles, navigation, headers, footers, asides and forms;
//! one block per paragraph, heading (\u{1} and its level), list item ("- ")
//! or <pre> line (\u{2}); each link off the page numbered [^n] in the order
//! the text first mentions it. Pages that build their text with scripts have
//! none in their HTML, and aren't saved.

use crate::doc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What the fetch says it is.
pub const USER_AGENT: &str = concat!("Mozilla/5.0 (compatible; dgx-core/", env!("CARGO_PKG_VERSION"), ")");
/// The most characters of page text saved.
pub const MAX_CHARACTERS: usize = 200_000;

/// Whitespace (not vertical tab, not no-break space).
fn ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// A word character.
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Runs of \s as one space.
fn squeeze(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for c in s.chars() {
        if ws(c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// The first char of S at byte I is not a \w (or there's none).
fn boundary_after(s: &str, i: usize) -> bool {
    s[i..].chars().next().is_none_or(|c| !word(c))
}

fn boundary_before(s: &str, i: usize) -> bool {
    s[..i].chars().next_back().is_none_or(|c| !word(c))
}

// --- entities

const NAMED: [(&str, u32); 48] = [
    ("ldquo", 0x201C), ("rdquo", 0x201D), ("lsquo", 0x2018), ("rsquo", 0x2019),
    ("sbquo", 0x201A), ("bdquo", 0x201E), ("laquo", 0xAB), ("raquo", 0xBB),
    ("mdash", 0x2014), ("ndash", 0x2013), ("hellip", 0x2026), ("middot", 0xB7),
    ("bull", 0x2022), ("copy", 0xA9), ("reg", 0xAE), ("trade", 0x2122),
    ("deg", 0xB0), ("times", 0xD7), ("divide", 0xF7), ("minus", 0x2212),
    ("rarr", 0x2192), ("larr", 0x2190), ("thinsp", 0x2009), ("ensp", 0x2002),
    ("emsp", 0x2003), ("shy", 0xAD), ("zwj", 0x200D), ("zwnj", 0x200C),
    ("eacute", 0xE9), ("egrave", 0xE8), ("aacute", 0xE1), ("agrave", 0xE0),
    ("oacute", 0xF3), ("uuml", 0xFC), ("ouml", 0xF6), ("auml", 0xE4),
    ("ccedil", 0xE7), ("ntilde", 0xF1), ("szlig", 0xDF), ("euro", 0x20AC),
    ("pound", 0xA3), ("cent", 0xA2), ("sect", 0xA7), ("para", 0xB6),
    ("frac12", 0xBD), ("frac14", 0xBC), ("frac34", 0xBE), ("prime", 0x2032),
];

/// TEXT with the common HTML character references decoded.
pub fn decode_entities(text: &str) -> String {
    // &#233; &#x263A;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("&#") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let (hex, digits_from) = if after.starts_with('x') { (true, 1) } else { (false, 0) };
        let digits = after[digits_from..]
            .bytes()
            .take_while(|b| if hex { b.is_ascii_hexdigit() } else { b.is_ascii_digit() })
            .count();
        let end = digits_from + digits;
        if digits > 0 && after[end..].starts_with(';') {
            let n = u32::from_str_radix(&after[digits_from..end], if hex { 16 } else { 10 }).ok();
            if let Some(c) = n.filter(|&n| n > 0 && n < 0x110000).map(|n| char::from_u32(n).unwrap_or('\u{fffd}')) {
                out.push(c);
            }
            rest = &after[end + 1..];
        } else {
            out.push_str("&#");
            rest = after;
        }
    }
    out.push_str(rest);
    let mut text = out;
    // &mdash; ... (those in NAMED; others stay)
    if text.contains('&') {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let letters = after.bytes().take_while(u8::is_ascii_alphabetic).count();
            let named = (letters > 0 && after[letters..].starts_with(';'))
                .then(|| NAMED.iter().find(|(n, _)| *n == &after[..letters]))
                .flatten();
            match named {
                Some((_, code)) => {
                    out.push(char::from_u32(*code).unwrap());
                    rest = &after[letters + 1..];
                }
                None => {
                    out.push('&');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        text = out;
    }
    for (entity, c) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")] {
        if text.contains(entity) {
            text = text.replace(entity, c);
        }
    }
    text
}

// --- URLs

#[derive(Debug, Clone, Default, PartialEq)]
struct Url {
    scheme: Option<String>,
    authority: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn parse_url(s: &str) -> Url {
    let mut u = Url::default();
    let mut rest = s;
    if let Some(colon) = rest.find(':') {
        let scheme = &rest[..colon];
        let ok = scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
        if ok {
            u.scheme = Some(scheme.to_string());
            rest = &rest[colon + 1..];
        }
    }
    if let Some(hash) = rest.find('#') {
        u.fragment = Some(rest[hash + 1..].to_string());
        rest = &rest[..hash];
    }
    if let Some(q) = rest.find('?') {
        u.query = Some(rest[q + 1..].to_string());
        rest = &rest[..q];
    }
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find('/').unwrap_or(after.len());
        u.authority = Some(after[..end].to_string());
        rest = &after[end..];
    }
    u.path = rest.to_string();
    u
}

/// RFC 3986's remove_dot_segments.
fn remove_dots(path: &str) -> String {
    let mut input = path.to_string();
    let mut out = String::new();
    while !input.is_empty() {
        if let Some(r) = input.strip_prefix("../") {
            input = r.to_string();
        } else if let Some(r) = input.strip_prefix("./") {
            input = r.to_string();
        } else if input.starts_with("/./") {
            input = input[2..].to_string();
        } else if input == "/." {
            input = "/".into();
        } else if input.starts_with("/../") || input == "/.." {
            input = if input == "/.." { "/".into() } else { input[3..].to_string() };
            match out.rfind('/') {
                Some(i) => out.truncate(i),
                None => out.clear(),
            }
        } else if input == "." || input == ".." {
            input.clear();
        } else {
            let start = usize::from(input.starts_with('/'));
            let end = input[start..].find('/').map_or(input.len(), |i| i + start);
            out.push_str(&input[..end]);
            input = input[end..].to_string();
        }
    }
    out
}

fn host_of(authority: &str) -> &str {
    let a = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if a.starts_with('[') {
        return a.find(']').map_or(a, |i| &a[..=i]);
    }
    a.rsplit_once(':').map_or(a, |(h, _)| h)
}

fn render(u: &Url) -> String {
    let mut out = String::new();
    let scheme = u.scheme.as_ref().map(|s| s.to_lowercase());
    if let Some(s) = &scheme {
        out.push_str(s);
        out.push(':');
    }
    if let Some(a) = &u.authority {
        out.push_str("//");
        // the scheme's own port goes
        let default = match scheme.as_deref() {
            Some("https") => Some("443"),
            Some("http") => Some("80"),
            _ => None,
        };
        match a.rsplit_once(':') {
            Some((h, port)) if !port.contains(']') && Some(port) == default => out.push_str(h),
            _ => out.push_str(a),
        }
    }
    out.push_str(&u.path);
    if let Some(q) = &u.query {
        out.push('?');
        out.push_str(q);
    }
    if let Some(f) = &u.fragment {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// HREF resolved against BASE.
pub fn resolve(href: &str, base: &str) -> String {
    let r = parse_url(href);
    let b = parse_url(base);
    let t = if r.scheme.is_some() {
        Url { path: remove_dots(&r.path), ..r }
    } else if r.authority.is_some() {
        Url { scheme: b.scheme, path: remove_dots(&r.path), ..r }
    } else if r.path.is_empty() {
        Url { scheme: b.scheme, authority: b.authority, path: b.path, query: r.query, fragment: r.fragment }
    } else {
        let path = if r.path.starts_with('/') {
            remove_dots(&r.path)
        } else if b.authority.is_some() && b.path.is_empty() {
            remove_dots(&format!("/{}", r.path))
        } else {
            let dir = b.path.rfind('/').map_or("", |i| &b.path[..=i]);
            remove_dots(&format!("{dir}{}", r.path))
        };
        Url { scheme: b.scheme, authority: b.authority, path, query: r.query, fragment: r.fragment }
    };
    render(&t)
}

/// URL's host, or None.
pub fn url_host(url: &str) -> Option<String> {
    parse_url(url).authority.map(|a| host_of(&a).to_string()).filter(|h| !h.is_empty())
}

/// URL without its #fragment.
fn url_page(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

// --- the page's text

/// The text of HTML's <title>, or None.
pub fn page_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<title").map(|i| i + from) {
        from = i + 6;
        if !boundary_after(html, i + 6) {
            continue;
        }
        let open_end = lower[i..].find('>')? + i + 1;
        let close = lower[open_end..].find("</title")? + open_end;
        let title = decode_entities(&squeeze(&html[open_end..close])).trim_matches(' ').to_string();
        return (!title.is_empty()).then_some(title);
    }
    None
}

/// Where `</TAG\s*>` starts at I in LOWER (lowercased), and where it ends.
fn close_tag_at(lower: &str, i: usize, tag: &str) -> Option<usize> {
    let rest = &lower[i..];
    let after = rest.strip_prefix("</")?.strip_prefix(tag)?;
    let trimmed = after.trim_start_matches(ws);
    trimmed.starts_with('>').then(|| i + (rest.len() - trimmed.len()) + 1)
}

/// The part of HTML to take text from: its <article>, else <main>, else
/// <body>, else all of it.
fn html_root(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    for tag in ["article", "main", "body"] {
        let open = format!("<{tag}");
        let start = lower.match_indices(&open).map(|(i, _)| i).find(|&i| boundary_after(html, i + open.len()));
        let close = format!("</{tag}");
        let end = lower.match_indices(&close).map(|(i, _)| i).filter(|&i| close_tag_at(&lower, i, tag).is_some()).last();
        if let (Some(s), Some(e)) = (start, end) {
            if s < e {
                return &html[s..e];
            }
        }
    }
    html
}

const DROPPED: [&str; 14] = [
    "script", "style", "noscript", "svg", "template", "head", "iframe", "nav", "header", "footer", "aside",
    "form", "button", "select",
];

/// HTML without comments and the elements whose text isn't reading text,
/// one pass.
fn drop_once(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut pos = 0;
    let mut at = 0;
    while let Some(i) = lower[at..].find('<').map(|i| i + at) {
        let matched = if lower[i..].starts_with("<!--") {
            lower[i + 4..].find("-->").map(|e| i + 4 + e + 3)
        } else {
            let name_len = html[i + 1..].chars().take_while(|&c| word(c)).map(char::len_utf8).sum::<usize>();
            let name = &lower[i + 1..i + 1 + name_len];
            if DROPPED.contains(&name) {
                lower[i + 1 + name_len..].find('>').map(|g| i + 1 + name_len + g + 1).and_then(|open_end| {
                    let close = format!("</{name}");
                    lower[open_end..]
                        .match_indices(&close)
                        .find_map(|(j, _)| close_tag_at(&lower, open_end + j, name))
                })
            } else {
                None
            }
        };
        match matched {
            Some(end) => {
                out.push_str(&html[pos..i]);
                pos = end;
                at = end;
            }
            None => at = i + 1,
        }
        if at >= lower.len() {
            break;
        }
    }
    out.push_str(&html[pos..]);
    out
}

/// The value of attribute NAME in TAG (it matches
/// `\bNAME\s*=\s*["']?([^"'\s>]+)`).
fn tag_attribute<'a>(name: &str, tag: &'a str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    for (i, _) in lower.match_indices(name) {
        if !boundary_before(tag, i) {
            continue;
        }
        let mut rest = tag[i + name.len()..].trim_start_matches(ws);
        let Some(r) = rest.strip_prefix('=') else { continue };
        rest = r.trim_start_matches(ws);
        if let Some(r) = rest.strip_prefix(['"', '\'']) {
            rest = r;
        }
        let len = rest.find(|c: char| c == '"' || c == '\'' || c == '>' || ws(c)).unwrap_or(rest.len());
        if len > 0 {
            return Some(&rest[..len]);
        }
    }
    None
}

/// Where the "(opens in a new window)" label sites put in links matches at
/// byte P of S, and its end.
fn new_window_at(s: &str, p: usize) -> Option<usize> {
    let lead = |c: char| ws(c) || ",([–—-".contains(c);
    let q = p + s[p..].chars().take_while(|&c| lead(c)).map(char::len_utf8).sum::<usize>();
    if !boundary_before(s, q) || !starts_with_ci(&s[q..], "open") {
        return None;
    }
    let tail = |i: usize| i + s[i..].chars().take_while(|&c| ws(c) || ")].".contains(c)).map(char::len_utf8).sum::<usize>();
    let opt = |i: usize, word: &str| starts_with_ci(&s[i..], word).then(|| i + word.len());
    let at = q + 4;
    let s_opts: Vec<usize> = [opt(at, "s"), Some(at)].into_iter().flatten().collect();
    for a in s_opts {
        for b in [opt(a, " in"), Some(a)].into_iter().flatten() {
            for c in [opt(b, " an"), opt(b, " a"), Some(b)].into_iter().flatten() {
                for d in [opt(c, " new"), Some(c)].into_iter().flatten() {
                    let Some(e) = opt(d, " ") else { continue };
                    for f in [opt(e, "browser "), Some(e)].into_iter().flatten() {
                        for g in [opt(f, "window"), opt(f, "tab")].into_iter().flatten() {
                            if boundary_after(s, g) {
                                return Some(tail(g));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// TEXT, a link's text, without an "(opens new window)" label.
fn clean_link_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut p = 0;
    let mut copied = 0;
    while p < text.len() {
        if let Some(end) = new_window_at(text, p) {
            out.push_str(&text[copied..p]);
            out.push(' ');
            p = end;
            copied = end;
            if end == text.len() {
                break;
            }
            continue;
        }
        p += text[p..].chars().next().map_or(1, char::len_utf8);
    }
    out.push_str(&text[copied..]);
    out
}

/// A link's text as its glossary entry: one line, no [ ] @, at most 90
/// characters.
fn link_label(text: &str) -> String {
    let label: String = squeeze(&decode_entities(text).replace('\u{3}', " "))
        .chars()
        .filter(|c| !"[]@".contains(*c))
        .collect();
    let label = label.trim_matches(' ');
    if label.chars().count() <= 90 {
        return label.to_string();
    }
    let cut: String = label.chars().take(90).collect();
    let kept = cut.rfind(' ').map_or(cut.as_str(), |i| &cut[..i]);
    format!("{kept}…")
}

fn rtrim4(s: &str) -> &str {
    s.trim_end_matches([' ', '\t', '\n', '\r'])
}

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Plain,
    Pre,
    Li,
    Heading(u8),
}

const BLOCK_TAGS: [&str; 27] = [
    "p", "div", "li", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "blockquote", "dt", "dd", "figcaption", "td",
    "th", "tr", "ul", "ol", "dl", "table", "section", "article", "main", "figure", "hr", "body",
];

struct Reader<'a> {
    page_url: &'a str,
    blocks: Vec<String>,
    text: String,
    kind: Block,
    /// The open link: (url, the text before it, its text in earlier blocks).
    anchor: Option<(String, String, String)>,
    links: Vec<(String, String)>,
    numbers: HashMap<String, usize>,
}

impl Reader<'_> {
    fn link_url(&self, tag: &str) -> Option<String> {
        let href = decode_entities(tag_attribute("href", tag)?);
        if href.starts_with('#') {
            return None;
        }
        let url = resolve(&href, self.page_url);
        let web = starts_with_ci(&url, "http://") || starts_with_ci(&url, "https://");
        (web && url_page(&url) != url_page(self.page_url)).then_some(url)
    }

    fn open_link(&mut self, tag: &str) {
        if self.anchor.is_none() {
            if let Some(url) = self.link_url(tag) {
                self.anchor = Some((url, std::mem::take(&mut self.text), String::new()));
            }
        }
    }

    fn close_link(&mut self) {
        let Some((url, before, earlier)) = self.anchor.take() else { return };
        let original = std::mem::take(&mut self.text);
        let cleaned = clean_link_text(&original);
        let own = rtrim4(&cleaned).to_string();
        let trailing = &original[rtrim4(&original).len()..];
        let label = link_label(&format!("{earlier} {own}"));
        self.text.push_str(&before);
        self.text.push_str(&own);
        if !label.is_empty() {
            let n = match self.numbers.get(&url) {
                Some(&n) => n,
                None => {
                    self.links.push((url.clone(), label));
                    self.numbers.insert(url, self.links.len());
                    self.links.len()
                }
            };
            let marker = format!("[^{n}]");
            let card = own.is_empty()
                && before.is_empty()
                && !earlier.is_empty()
                && self.blocks.last().is_some_and(|b| !b.starts_with('\u{2}'));
            if card {
                // a card's link ended after its blocks: the last one gets the marker
                self.blocks.last_mut().unwrap().push_str(&marker);
            } else {
                self.text.push_str(&marker);
            }
        }
        self.text.push_str(trailing);
    }

    fn flush(&mut self) {
        if let Some((_, before, earlier)) = &mut self.anchor {
            // a block inside a link (a card): the marker goes after its last text
            let own = clean_link_text(&std::mem::take(&mut self.text));
            *earlier = format!("{earlier} {own}");
            self.text.push_str(before);
            self.text.push_str(&own);
            before.clear();
        }
        let raw = std::mem::take(&mut self.text);
        if self.kind == Block::Pre {
            let decoded = decode_entities(&raw);
            let lines: Vec<&str> = decoded.trim_matches(['\n', '\r']).split('\n').collect();
            if lines.iter().any(|l| !l.trim_matches(' ').is_empty()) {
                let block: Vec<String> = lines.iter().map(|l| format!("\u{2}{}", l.trim_end_matches('\r'))).collect();
                self.blocks.push(block.join("\n"));
            }
            return;
        }
        let spaced = squeeze(&decode_entities(&squeeze(&raw))).replace('\u{3}', "\n");
        // " *\n *" -> "\n"
        let mut joined = String::with_capacity(spaced.len());
        for (i, piece) in spaced.split('\n').enumerate() {
            if i > 0 {
                while joined.ends_with(' ') {
                    joined.pop();
                }
                joined.push('\n');
                joined.push_str(piece.trim_start_matches(' '));
            } else {
                joined.push_str(piece);
            }
        }
        let clean = joined.trim_matches([' ', '\n']);
        if clean.is_empty() {
            return;
        }
        self.blocks.push(match self.kind {
            Block::Plain | Block::Pre => clean.to_string(), // (Pre returned above)
            Block::Li => format!("- {clean}"),
            Block::Heading(level) => format!("\u{1}{level}{}", clean.replace('\n', " ")),
        });
    }
}

/// `<(/?)([a-zA-Z][a-zA-Z0-9]*)\b[^>]*>` at byte I of HTML: (closing, name, end).
fn tag_at(html: &str, i: usize) -> Option<(bool, &str, usize)> {
    let b = html.as_bytes();
    let mut j = i + 1;
    let closing = b.get(j) == Some(&b'/');
    if closing {
        j += 1;
    }
    if !b.get(j).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let name_end = j + b[j..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    if !boundary_after(html, name_end) {
        return None;
    }
    let close = html[name_end..].find('>')? + name_end;
    Some((closing, &html[j..name_end], close + 1))
}

/// The reading text of HTML, the page at PAGE_URL, with [^n] link markers
/// and, after it, a line per link: \u{4}n\u{5}url\u{5}text.
pub fn html_text(html: &str, page_url: &str) -> String {
    let mut html = html_root(html).to_string();
    loop {
        let after = drop_once(&html);
        if after == html {
            break;
        }
        html = after;
    }
    let mut r = Reader {
        page_url,
        blocks: Vec::new(),
        text: String::new(),
        kind: Block::Plain,
        anchor: None,
        links: Vec::new(),
        numbers: HashMap::new(),
    };
    let mut position = 0;
    let mut at = 0;
    while let Some(i) = html[at..].find('<').map(|i| i + at) {
        let Some((closing, name, end)) = tag_at(&html, i) else {
            at = i + 1;
            continue;
        };
        r.text.push_str(&html[position..i]);
        position = end;
        at = end;
        let tag = name.to_ascii_lowercase();
        if r.kind == Block::Pre && tag != "pre" {
            // markup inside <pre> is only its text
        } else if tag == "a" {
            if closing {
                r.close_link();
            } else {
                r.open_link(&html[i..end]);
            }
        } else if tag == "br" {
            r.text.push('\u{3}');
        } else if BLOCK_TAGS.contains(&tag.as_str()) {
            r.flush();
            r.kind = if closing {
                Block::Plain
            } else if tag == "pre" {
                Block::Pre
            } else if tag == "li" {
                Block::Li
            } else if tag.len() == 2 && tag.starts_with('h') && (b'1'..=b'6').contains(&tag.as_bytes()[1]) {
                Block::Heading(tag.as_bytes()[1] - b'0')
            } else {
                Block::Plain
            };
        }
    }
    r.text.push_str(&html[position..]);
    r.close_link();
    r.flush();
    let mut out = r.blocks.join("\n\n");
    for (n, (url, label)) in r.links.iter().enumerate() {
        out.push_str(&format!("\n\u{4}{}\u{5}{url}\u{5}{label}", n + 1));
    }
    out
}

/// TEXT has nothing to save.
pub fn text_empty(text: &str) -> bool {
    text.trim_matches([' ', '\t', '\n', '\r']).is_empty()
}

// --- the saved page

/// "Reading List!" -> "reading-list".
pub fn note_slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// TEXT on one line, without @.
fn note_text(text: &str) -> String {
    squeeze(text).chars().filter(|&c| c != '@').collect::<String>().trim_matches(' ').to_string()
}

/// A line that would read as a bullet or a -- line, with a space in front.
fn unbullet(line: &str) -> String {
    if line.starts_with('*') || line.starts_with("--") {
        format!(" {line}")
    } else {
        line.to_string()
    }
}

/// TEXT as the saved page's lines.
fn saved_page_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let code = line.starts_with('\u{2}');
        let clean = (if code { &line[1..] } else { line }).trim_end_matches([' ', '\t', '\r']);
        if code {
            out.push(unbullet(clean));
        } else if clean.chars().count() >= 2 && clean.starts_with('\u{1}') {
            let mut chars = clean[1..].chars();
            let level = chars.next().and_then(|c| c.to_digit(10)).unwrap_or(1) as usize;
            let stars = "*".repeat(level.saturating_sub(1).max(1));
            out.extend(crate::prepare::wrap_string(&format!("{stars} {}", chars.as_str())));
        } else {
            out.extend(crate::prepare::wrap_string(&unbullet(clean)));
        }
    }
    out
}

/// TEXT without its link lines, and the links: (n, url, label).
fn split_links(text: &str) -> (String, Vec<(usize, String, String)>) {
    let mut rest = Vec::new();
    let mut links = Vec::new();
    for line in text.split('\n') {
        if let Some(entry) = line.strip_prefix('\u{4}') {
            let parts: Vec<&str> = entry.split('\u{5}').collect();
            if let [n, url, label] = parts[..] {
                let digits: String = n.trim_start().chars().take_while(char::is_ascii_digit).collect();
                if let Ok(n) = digits.parse() {
                    links.push((n, url.to_string(), label.to_string()));
                }
            }
        } else {
            rest.push(line);
        }
    }
    (rest.join("\n"), links)
}

/// The glossary of the links LINES refer to.
fn links_lines(lines: &[String], links: &[(usize, String, String)]) -> Vec<String> {
    let mut used = std::collections::HashSet::new();
    for line in lines {
        let mut rest = line.as_str();
        while let Some(i) = rest.find("[^") {
            let after = &rest[i + 2..];
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && after[digits..].starts_with(']') {
                if let Ok(n) = after[..digits].parse::<usize>() {
                    used.insert(n);
                }
            }
            rest = after;
        }
    }
    let mut entries = Vec::new();
    for (n, url, label) in links {
        if used.contains(n) {
            entries.extend([String::new(), unbullet(&format!("[^{n}] {label}")), url.clone()]);
        }
    }
    if entries.is_empty() {
        return entries;
    }
    let mut out = vec![String::new(), "--".to_string(), "* links".to_string()];
    out.extend(entries);
    out
}

/// Whether a note called NAME exists: a
/// day note for a date, a scratch note for "DATE scratch", else notes/SLUG.dgx.
fn note_exists(root: &Path, name: &str) -> bool {
    let t = name.trim_matches(ws);
    // \d{4}-\d{2}-\d{2}
    let is_date = |s: &str| {
        let b = s.as_bytes();
        b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
    };
    if is_date(t) && root.join(format!("planner/days/{t}.dgx")).exists() {
        return true;
    }
    if let Some((date, rest)) = t.split_once(ws) {
        if is_date(date) && rest.trim_matches(ws) == "scratch" && root.join(format!("scratch/{date}.dgx")).exists() {
            return true;
        }
    }
    root.join(format!("notes/{}.dgx", note_slug(name))).exists()
}

/// A name for the saved page of TITLE at URL that no note uses, nor another
/// page's saved file: TITLE, TITLE (host), TITLE (2), ... A page saved from
/// URL before keeps its name.
fn saved_page_name(root: &Path, title: &str, url: &str) -> String {
    let host = url_host(url);
    for i in 1.. {
        let name = match (i, &host) {
            (1, _) => title.to_string(),
            (2, Some(h)) => format!("{title} ({h})"),
            _ => format!("{title} ({i})"),
        };
        let slug = note_slug(&name);
        if slug.is_empty() || note_exists(root, &name) {
            continue;
        }
        let file = root.join(format!("saved/{slug}.dgx"));
        let same = || {
            let lines = doc::file_lines(&file);
            lines.len() > 1 && lines[1].trim_matches(' ') == url
        };
        if !file.exists() || same() {
            return name;
        }
    }
    unreachable!()
}

/// Saves TEXT (html_text's), from the page TITLE at URL, to ROOT/saved/
/// as a dgx note; its path. Saving the same page again
/// replaces its file.
pub fn write_saved_page(root: &Path, title: &str, url: &str, text: &str, date: &str) -> std::io::Result<PathBuf> {
    let (text, links) = split_links(text);
    let title: String = note_text(title).chars().filter(|c| !"[]".contains(*c)).collect();
    let name = saved_page_name(root, &title, url);
    let path = root.join(format!("saved/{}.dgx", note_slug(&name)));
    let cut = text.chars().count() > MAX_CHARACTERS;
    let text: String = if cut { text.chars().take(MAX_CHARACTERS).collect() } else { text };
    let lines = saved_page_lines(&text);
    let mut out = format!("{name}\n{url}\nsaved {date}\n--\n");
    for line in &lines {
        out.push_str(line);
        out.push('\n');
    }
    if cut {
        out.push_str("\n(cut off here)\n");
    }
    for line in links_lines(&lines, &links) {
        out.push_str(&line);
        out.push('\n');
    }
    doc::write_atomic(&path, &out)?;
    Ok(path)
}

// --- fetching

/// INPUT as an address to fetch: http:// becomes https://, a bare domain gets https://. None
/// when it isn't a web address.
pub fn normalize_url(input: &str) -> Option<String> {
    let input = input.trim_matches(' ');
    // ^(?i)(https?://)?[^\s/]+\.[^\s]+$
    let rest = if starts_with_ci(input, "https://") {
        &input[8..]
    } else if starts_with_ci(input, "http://") {
        &input[7..]
    } else {
        input
    };
    // [^\s/]+\.[^\s]+: no space; a dot after the host's first character,
    // before any /, with something after it
    let host_end = rest.find('/').unwrap_or(rest.len());
    let dot_ok = rest[..host_end].char_indices().any(|(i, c)| c == '.' && i > 0 && i + 1 < rest.len());
    if rest.contains(ws) || !dot_ok {
        return None;
    }
    Some(if starts_with_ci(input, "http://") {
        format!("https://{}", &input[7..])
    } else if input.find("://").is_some_and(|i| {
        input[..i].chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && input[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    }) {
        input.to_string()
    } else {
        format!("https://{input}")
    })
}

/// (html, final url) of URL, https only, following up to 5 redirects
/// (with curl).
pub fn fetch(url: &str) -> Result<(String, String), String> {
    if !starts_with_ci(url, "https://") {
        return Err(format!("not loaded: {url} isn't an https:// address"));
    }
    let tmp = std::env::temp_dir().join(format!("dgx-core-page-{}.html", std::process::id()));
    let out = Command::new("curl")
        .args(["-sS", "-f", "-L", "--compressed", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--max-redirs", "5", "--connect-timeout", "10", "-m", "40", "-A", USER_AGENT])
        .arg("-o")
        .arg(&tmp)
        .args(["-w", "%{url_effective}\n%{content_type}"])
        .arg(url)
        .output()
        .map_err(|e| format!("can't run curl: {e}"))?;
    let bytes = std::fs::read(&tmp).unwrap_or_default();
    let _ = std::fs::remove_file(&tmp);
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("curl: ").to_string());
    }
    let meta = String::from_utf8_lossy(&out.stdout);
    let mut meta = meta.lines();
    let final_url = meta.next().unwrap_or(url).to_string();
    let content_type = meta.next().unwrap_or("").to_ascii_lowercase();
    let latin1 = ["iso-8859-1", "latin1", "latin-1", "windows-1252", "us-ascii"]
        .iter()
        .any(|cs| content_type.contains(&format!("charset={cs}")));
    let html = if latin1 { bytes.iter().map(|&b| b as char).collect() } else { String::from_utf8_lossy(&bytes).into_owned() };
    Ok((html, final_url))
}

/// Fetches INPUT and saves its text to ROOT/saved/; the saved
/// file, or why not.
pub fn save_link(root: &Path, input: &str, date: &str) -> Result<PathBuf, String> {
    let url = normalize_url(input).ok_or_else(|| format!("not a web address: {input}"))?;
    let (html, final_url) = fetch(&url).map_err(|e| format!("couldn't fetch {url}: {e}"))?;
    save_html(root, &html, &final_url, date)
}

/// Saves the page HTML, from URL (save_link without the fetching).
pub fn save_html(root: &Path, html: &str, url: &str, date: &str) -> Result<PathBuf, String> {
    let text = html_text(html, url);
    if text_empty(&text) {
        return Err("no text in the page's HTML (it's made by scripts)".into());
    }
    let title = page_title(html).or_else(|| url_host(url)).unwrap_or_else(|| url.to_string());
    write_saved_page(root, &title, url, &text, date).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(resolve("/docs/intro", "https://example.com/start"), "https://example.com/docs/intro");
        assert_eq!(resolve("other.html", "https://plain.example/dir/page.html"), "https://plain.example/dir/other.html");
        assert_eq!(resolve("../up/x?q=1#f", "https://h.example/a/b/c"), "https://h.example/a/up/x?q=1#f");
        assert_eq!(resolve("//upload.wikimedia.org/x.png", "https://en.wikipedia.org/wiki/A"), "https://upload.wikimedia.org/x.png");
        assert_eq!(resolve("?only=query", "https://h.example/a/b?x=1"), "https://h.example/a/b?only=query");
        assert_eq!(resolve("https://Other.Example:443/P%20ath", "https://h.example/"), "https://Other.Example/P%20ath");
        assert_eq!(resolve("https://x.example:8443/p", "https://h.example/"), "https://x.example:8443/p");
        assert_eq!(resolve("/a/./b/../../c", "https://h.example/x"), "https://h.example/c");
        assert_eq!(resolve("HTTPS://H.EXAMPLE/P", "https://h.example/"), "https://H.EXAMPLE/P");
        assert_eq!(resolve("mailto:me@x.org", "https://h.example/"), "mailto:me@x.org");
        assert_eq!(url_host("https://user:pw@h.example:8/p").as_deref(), Some("h.example"));
    }

    #[test]
    fn entities_and_labels() {
        assert_eq!(decode_entities("a &amp;lt; &mdash; &#x263A; &#233; &bogus; &#0;"), "a &lt; — ☺ é &bogus; ");
        assert_eq!(clean_link_text("Docs (opens in a new window)"), "Docs ");
        assert_eq!(clean_link_text("label, opens in new tab"), "label ");
        assert_eq!(clean_link_text("reopens a window"), "reopens a window");
    }

    #[test]
    fn addresses() {
        assert_eq!(normalize_url("example.com/x").as_deref(), Some("https://example.com/x"));
        assert_eq!(normalize_url("http://a.b/c").as_deref(), Some("https://a.b/c"));
        assert_eq!(normalize_url("https://a.b").as_deref(), Some("https://a.b"));
        assert_eq!(normalize_url("not a url"), None);
        assert_eq!(normalize_url("localhost"), None);
    }
}
