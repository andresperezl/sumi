//! Reference sanitizer: finds every way an SVG can make Inkscape read a file or the network and
//! refuses what is not `#fragment`, `data:` or a file under an allowed directory. The sync copy in
//! the scratch directory names each file by the very path that was checked.
//!
//! How Inkscape 1.4 reads a reference: `href` is a URL (decoded once, cut at `?`/`#`; `..` is
//! lexical in relative ones but follows symlinks in absolute ones), `sodipodi:absref` is a plain
//! path. An `<image href>` that names an existing file as written is taken as that file.
//!
//! The scan runs on the parsed tree (entities already expanded), so a reference hidden behind an
//! internal entity, a different namespace prefix or CSS escapes is still seen. Anything that
//! cannot be verified is reported, never skipped.

use roxmltree::{Document, Node, NodeType, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const MAX_DEPTH: usize = 4;
const MAX_NESTED_BYTES: usize = 64 * 1024 * 1024;

/// Attribute local names that name a resource (any namespace prefix).
const REF_ATTRS: &[&str] = &["href", "absref", "src"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Report offences only.
    Check,
    /// Rewrite relative local references to be relative to `rel_to` (a copy written elsewhere).
    Relative,
    /// Replace local images with their data, and treat the rest as `Relative` does.
    Embed,
    /// Rewrite every local reference to the checked path (sync copy for Inkscape).
    Scratch,
    /// Rewrite references Inkscape wrote (relative to the scratch dir) to be relative to `rel_to`
    /// when they fall under it, absolute otherwise.
    FromInkscape,
}

pub(crate) struct Ctx<'a> {
    /// Directory relative references resolve against.
    pub base: Option<&'a Path>,
    /// Canonical directories references may point into (the base is always allowed too).
    pub allowed: Vec<PathBuf>,
    /// FromInkscape, Relative, Embed: directory the output should be relative to.
    pub rel_to: Option<&'a Path>,
    /// FromInkscape: what the document said for the files named in the sync copy.
    pub originals: Option<&'a Originals>,
}

/// (file, `?`/`#` suffix, plain path rather than URL) to the reference as the document wrote it.
pub(crate) type Originals = HashMap<(PathBuf, String, bool), String>;

impl<'a> Ctx<'a> {
    pub fn new(base: Option<&'a Path>, allowed: &[PathBuf]) -> Self {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for d in allowed.iter().map(PathBuf::as_path).chain(base) {
            if let Ok(c) = sumi_core::paths::canonical(d)
                && !dirs.contains(&c)
            {
                dirs.push(c);
            }
        }
        Self {
            base,
            allowed: dirs,
            rel_to: None,
            originals: None,
        }
    }
}

pub(crate) struct Scan {
    pub offences: Vec<String>,
    edits: Vec<(Range<usize>, String)>,
    pub originals: Originals,
}

impl Scan {
    fn empty() -> Scan {
        Scan {
            offences: Vec::new(),
            edits: Vec::new(),
            originals: Originals::new(),
        }
    }
}

impl Scan {
    pub fn apply(&self, svg: &str) -> String {
        apply_edits(svg, &self.edits)
    }
    pub fn changed(&self) -> bool {
        !self.edits.is_empty()
    }
}

pub(crate) fn apply_edits(svg: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut sorted: Vec<&(Range<usize>, String)> = edits.iter().collect();
    sorted.sort_by_key(|e| e.0.start);
    let mut out = String::with_capacity(svg.len() + 64);
    let mut pos = 0;
    for (r, new) in sorted {
        if r.start < pos {
            continue;
        }
        out.push_str(&svg[pos..r.start]);
        out.push_str(new);
        pos = r.end;
    }
    out.push_str(&svg[pos..]);
    out
}

pub(crate) fn scan(svg: &str, ctx: &Ctx, mode: Mode) -> Scan {
    let mut s = Scan::empty();
    let mut visited = HashSet::new();
    scan_doc(svg, ctx, mode, 0, &mut visited, &mut s, "");
    s.offences.dedup();
    s
}

fn scan_doc(
    svg: &str,
    ctx: &Ctx,
    mode: Mode,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Scan,
    prefix: &str,
) {
    check_doctype(svg, out, prefix);
    if let Err(e) = super::svgdoc::check_depth(svg) {
        out.offences
            .push(format!("{prefix}document cannot be verified: {e}"));
        return;
    }
    let opts = ParsingOptions {
        allow_dtd: true,
        nodes_limit: 4_000_000,
    };
    let doc = match Document::parse_with_options(svg, opts) {
        Ok(d) => d,
        Err(e) => {
            out.offences
                .push(format!("{prefix}document cannot be verified: {e}"));
            return;
        }
    };
    let mut site = Site {
        ctx,
        mode,
        depth,
        visited,
        out,
        prefix,
    };
    for node in doc.descendants() {
        match node.node_type() {
            NodeType::Element => site.element(&node),
            NodeType::PI => site.pi(&node),
            _ => {}
        }
    }
}

struct Site<'a, 'b> {
    ctx: &'a Ctx<'a>,
    mode: Mode,
    depth: usize,
    visited: &'b mut HashSet<PathBuf>,
    out: &'b mut Scan,
    prefix: &'b str,
}

/// How a reference is read.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Url,
    /// `<image href>` and `<feImage href>`: an existing file wins over the URL reading.
    Image,
    /// `sodipodi:absref`.
    Plain,
}

struct Local {
    /// Lexically normalized.
    abs: PathBuf,
    /// The file Inkscape reads when handed this reference, symlinks resolved.
    target: PathBuf,
    relative: bool,
    suffix: String,
    encoded: bool,
}

enum Class {
    Fine,
    Local(Local),
    Bad(String),
}

impl Site<'_, '_> {
    fn element(&mut self, node: &Node) {
        let tag = node.tag_name();
        let name = tag.name();
        let is_svg_a = name == "a" && tag.namespace() == Some(SVG_NS);
        for a in node.attributes() {
            let local = a.name();
            let value = a.value();
            if local == "base" && a.namespace() == Some(XML_NS) {
                self.bad(name, "xml:base", value, "xml:base is not supported");
                continue;
            }
            if REF_ATTRS.contains(&local) {
                if is_svg_a && local == "href" {
                    continue;
                }
                let kind = if local == "absref" {
                    Kind::Plain
                } else if local == "href" && matches!(name, "image" | "feImage") {
                    Kind::Image
                } else {
                    Kind::Url
                };
                self.reference(name, local, value, kind, Some(a.range_value()));
            } else if !matches!(local, "d" | "points") && may_hold_css_ref(value) {
                self.css(name, local, value, Some(a.range_value()));
            }
        }
        if name == "style" {
            for c in node.children().filter(|c| c.is_text()) {
                let range = c.range();
                self.css(name, "<text>", c.text().unwrap_or(""), Some(range));
            }
        }
    }

    fn pi(&mut self, node: &Node) {
        let Some(pi) = node.pi() else { return };
        if !pi.target.eq_ignore_ascii_case("xml-stylesheet") {
            return;
        }
        let value = pi.value.unwrap_or("");
        match pi_href(value) {
            Some(h) => match self.classify(&h, Kind::Url) {
                Class::Fine => {}
                _ => self.bad("xml-stylesheet", "href", &h, "external stylesheet"),
            },
            None if value.to_ascii_lowercase().contains("href") => self.bad(
                "xml-stylesheet",
                "href",
                value,
                "unparseable stylesheet reference",
            ),
            None => {}
        }
    }

    fn bad(&mut self, tag: &str, attr: &str, value: &str, why: &str) {
        let shown: String = value.chars().take(120).collect();
        self.out
            .offences
            .push(format!("{}<{tag}> {attr}=\"{shown}\": {why}", self.prefix));
    }

    fn reference(
        &mut self,
        tag: &str,
        attr: &str,
        value: &str,
        kind: Kind,
        range: Option<Range<usize>>,
    ) {
        match self.classify(value, kind) {
            Class::Fine => {}
            Class::Bad(why) => self.bad(tag, attr, value, &why),
            Class::Local(l) => {
                if let Some(new) = self.rewrite(&l, value, kind == Kind::Plain)
                    && let Some(r) = range
                    && new != value
                {
                    self.out.edits.push((r, xml_escape(&new)));
                }
            }
        }
    }

    /// Scan CSS text. `whole_range` is the raw range of the attribute value or text node; when a
    /// rewrite is needed the whole range is replaced by the escaped new text.
    fn css(&mut self, tag: &str, attr: &str, text: &str, whole_range: Option<Range<usize>>) {
        let escaped = text.contains('\\');
        let (work, hits) = css_refs(text);
        for why in &hits.hard {
            self.bad(tag, attr, text, why);
        }
        let mut replacements: Vec<(Range<usize>, String)> = Vec::new();
        for (range, value) in hits.refs {
            match self.classify(&value, Kind::Url) {
                Class::Fine => {}
                Class::Bad(why) => self.bad(tag, attr, &value, &why),
                Class::Local(l) => {
                    if escaped {
                        if l.relative || self.mode == Mode::FromInkscape {
                            self.bad(
                                tag,
                                attr,
                                &value,
                                "relative reference hidden by CSS escapes",
                            );
                        }
                    } else if let Some(new) = self.rewrite(&l, &value, false) {
                        replacements.push((range, new));
                    }
                }
            }
        }
        if !replacements.is_empty()
            && let Some(r) = whole_range
        {
            let new = apply_edits(&work, &replacements);
            self.out.edits.push((r, xml_escape(&new)));
        }
    }

    fn rewrite(&mut self, l: &Local, value: &str, plain: bool) -> Option<String> {
        let key = |path: &Path| (path.to_path_buf(), l.suffix.clone(), plain);
        let path = match self.mode {
            Mode::Check => return None,
            Mode::Scratch => {
                if self.depth > 0 {
                    return None;
                }
                let Some(target) = l.target.to_str() else {
                    self.out
                        .offences
                        .push(format!("{value}: the file name is not valid UTF-8"));
                    return None;
                };
                self.out
                    .originals
                    .entry(key(&l.target))
                    .or_insert_with(|| value.to_string());
                let target = url_slashes(target);
                let mut s = if plain { target } else { file_url(&target) };
                s.push_str(&l.suffix);
                return Some(s);
            }
            Mode::Relative | Mode::Embed => {
                if self.mode == Mode::Embed
                    && l.suffix.is_empty()
                    && let Some(uri) = data_uri_of(&l.target)
                {
                    return Some(uri);
                }
                if !l.relative {
                    return None;
                }
                relative_path(&l.abs, self.ctx.rel_to?)
            }
            Mode::FromInkscape => {
                if let Some(o) = self.ctx.originals.and_then(|m| m.get(&key(&l.target))) {
                    return Some(o.clone());
                }
                match self.ctx.rel_to.and_then(|b| l.abs.strip_prefix(b).ok()) {
                    Some(rel) => rel.to_path_buf(),
                    None => l.abs.clone(),
                }
            }
        };
        let mut s = url_slashes(&path.to_string_lossy());
        if l.encoded && !plain {
            s = percent_encode_path(&s);
        }
        s.push_str(&l.suffix);
        Some(s)
    }

    fn classify(&mut self, raw: &str, kind: Kind) -> Class {
        let r = raw.trim_matches(|c: char| c.is_ascii_whitespace());
        // A plain path has no fragments, schemes or trimming.
        if kind == Kind::Plain && !raw.is_empty() {
            return if raw.chars().any(char::is_control) {
                Class::Bad("control character in path".into())
            } else {
                self.local(raw, String::new(), false)
            };
        }
        if r.is_empty() || r.starts_with('#') {
            return Class::Fine;
        }
        if r.chars().any(|c| c.is_control()) {
            return Class::Bad("control character in reference".into());
        }
        if r.contains('\\') {
            return Class::Bad("backslash in reference".into());
        }
        // Referenced SVG files are read as they are, spaces included.
        if self.depth > 0 && r != raw && !r.starts_with("data:") {
            return Class::Bad("spaces around a reference".into());
        }
        if let Some(scheme_len) = scheme_len(r) {
            let scheme = r[..scheme_len].to_ascii_lowercase();
            return match scheme.as_str() {
                "data" => self.data_uri(r),
                "file" => {
                    let rest = &r[scheme_len + 1..];
                    let path = match rest.strip_prefix("//") {
                        Some(p) => {
                            let p = p.strip_prefix("localhost").unwrap_or(p);
                            if !p.starts_with('/') {
                                return Class::Bad("file URL with a host".into());
                            }
                            p
                        }
                        None => rest,
                    };
                    self.url(path)
                }
                other => Class::Bad(format!("{other}: URLs are not allowed")),
            };
        }
        // Only the document itself: elsewhere Inkscape reads the reference unrewritten.
        if kind == Kind::Image
            && self.depth == 0
            && self.mode != Mode::FromInkscape
            && is_file_as_written(self.ctx.base, raw)
        {
            let encoded = raw != percent_encode_path(raw);
            return self.local(raw, String::new(), encoded);
        }
        self.url(r)
    }

    fn data_uri(&mut self, r: &str) -> Class {
        let Some(comma) = r.find(',') else {
            return Class::Bad("malformed data: URI".into());
        };
        let meta = r[5..comma].to_ascii_lowercase();
        let payload = &r[comma + 1..];
        let b64 = meta.split(';').any(|p| p.trim() == "base64");
        // Sniff the first bytes; only XML-looking payloads can carry references.
        let head = if b64 {
            base64_decode(&payload[..payload.len().min(96)], true)
        } else {
            percent_decode_bytes(&payload[..payload.len().min(96)])
        };
        let trimmed: Vec<u8> = head
            .iter()
            .copied()
            .skip_while(|b| b.is_ascii_whitespace())
            .take(8)
            .collect();
        let looks_xml = trimmed.first() == Some(&b'<')
            || head.starts_with(&[0xEF, 0xBB, 0xBF])
            || head.starts_with(&[0xFF, 0xFE])
            || head.starts_with(&[0xFE, 0xFF])
            || head.starts_with(&[0x1f, 0x8b])
            || meta.contains("svg")
            || meta.contains("xml");
        if !looks_xml {
            return Class::Fine;
        }
        if self.depth >= MAX_DEPTH {
            return Class::Bad("data: URIs nested too deeply".into());
        }
        if payload.len() > MAX_NESTED_BYTES * 2 {
            return Class::Bad("data: URI too large to verify".into());
        }
        let bytes = if b64 {
            base64_decode(payload, false)
        } else {
            percent_decode_bytes(payload)
        };
        if bytes.starts_with(&[0x1f, 0x8b]) {
            return Class::Bad("compressed data: URI cannot be verified".into());
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return Class::Bad("data: URI with non-UTF-8 XML cannot be verified".into());
        };
        let nested_ctx = Ctx {
            base: None,
            allowed: Vec::new(),
            rel_to: None,
            originals: None,
        };
        let mut nested = Scan::empty();
        let mut seen = HashSet::new();
        scan_doc(
            &text,
            &nested_ctx,
            Mode::Check,
            self.depth + 1,
            &mut seen,
            &mut nested,
            "inside data: URI: ",
        );
        match nested.offences.into_iter().next() {
            Some(o) => Class::Bad(o),
            None => Class::Fine,
        }
    }

    fn url(&mut self, url: &str) -> Class {
        let end = url.find(['?', '#']).unwrap_or(url.len());
        let (p, suffix) = url.split_at(end);
        match String::from_utf8(percent_decode_bytes(p)) {
            Ok(d) => self.local(
                sumi_core::sys::url_path(&d),
                suffix.to_string(),
                p.contains('%'),
            ),
            Err(_) => Class::Bad("reference is not valid UTF-8".into()),
        }
    }

    fn local(&mut self, path: &str, suffix: String, encoded: bool) -> Class {
        // A backslash is a separator only on Windows; references never get here with one.
        if path.contains('\0')
            || path
                .chars()
                .any(|c| c == '\\' && !std::path::is_separator(c))
        {
            return Class::Bad("invalid character in path".into());
        }
        let candidate = Path::new(path);
        let relative = !candidate.is_absolute();
        let joined = if relative {
            // In FromInkscape mode Inkscape resolved against the scratch dir (ctx.base).
            match self.ctx.base {
                Some(b) => b.join(candidate),
                None => {
                    return Class::Bad(
                        "relative reference but the document has no directory (save it first)"
                            .into(),
                    );
                }
            }
        } else {
            candidate.to_path_buf()
        };
        // Before anything touches it: a network path alone would make the machine log in there.
        if let Some(why) = sumi_core::sys::path_offence(&joined) {
            return Class::Bad(why.into());
        }
        let Some(abs) = normalize(&joined) else {
            return Class::Bad("path escapes the filesystem root".into());
        };
        let lexical = canonical_prefix(&abs);
        // `link/..` is the parent of the link's target to the kernel.
        let kernel = sumi_core::paths::canonical(&joined).ok();
        if let Some(why) = kernel.as_deref().and_then(sumi_core::sys::path_offence) {
            return Class::Bad(why.into());
        }
        for p in std::iter::once(&lexical).chain(&kernel) {
            if !self.ctx.allowed.iter().any(|d| p.starts_with(d)) {
                return Class::Bad("outside the allowed directories".into());
            }
            if let Err(why) = self.nested_file(p) {
                return Class::Bad(why);
            }
        }
        let target = match kernel {
            Some(k) if !relative => k,
            _ => lexical,
        };
        Class::Local(Local {
            abs,
            target,
            relative: relative || self.mode == Mode::FromInkscape,
            suffix,
            encoded,
        })
    }

    /// An allowed local SVG can reference more files: verify it with the same rules.
    fn nested_file(&mut self, canon: &Path) -> Result<(), String> {
        let Ok(meta) = std::fs::metadata(canon) else {
            return Ok(());
        };
        if !meta.is_file() {
            return Ok(());
        }
        let name = canon
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let mut head = [0u8; 512];
        let n = std::fs::File::open(canon)
            .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
            .unwrap_or(0);
        let head = &head[..n];
        let gz = head.starts_with(&[0x1f, 0x8b]);
        let looks_xml = head
            .iter()
            .copied()
            .find(|b| !b.is_ascii_whitespace())
            .is_some_and(|b| b == b'<')
            || head.starts_with(&[0xEF, 0xBB, 0xBF])
            || name.ends_with(".svg")
            || name.ends_with(".svgz");
        if !gz && !looks_xml {
            return Ok(());
        }
        if !self.visited.insert(canon.to_path_buf()) {
            return Ok(());
        }
        if self.depth >= MAX_DEPTH {
            return Err("referenced SVG files nested too deeply".into());
        }
        if meta.len() as usize > MAX_NESTED_BYTES {
            return Err("referenced SVG file too large to verify".into());
        }
        let bytes = if gz {
            super::gunzip_file(canon, MAX_NESTED_BYTES)
                .map_err(|e| format!("referenced compressed SVG cannot be verified: {e}"))?
        } else {
            std::fs::read(canon).map_err(|e| format!("cannot read referenced file: {e}"))?
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return Err("referenced file is not UTF-8 XML".into());
        };
        let dir = canon.parent().map(Path::to_path_buf);
        let nested_ctx = Ctx {
            base: dir.as_deref(),
            allowed: self.ctx.allowed.clone(),
            rel_to: None,
            originals: None,
        };
        let mut nested = Scan::empty();
        let prefix = format!("inside {}: ", canon.display());
        scan_doc(
            &text,
            &nested_ctx,
            Mode::Check,
            self.depth + 1,
            self.visited,
            &mut nested,
            &prefix,
        );
        match nested.offences.into_iter().next() {
            Some(o) => Err(o),
            None => Ok(()),
        }
    }
}

// ---- DOCTYPE

/// DOCTYPE offences only (cheap text scan; works on documents that do not even parse).
pub(crate) fn doctype_offences(svg: &str) -> Vec<String> {
    let mut s = Scan::empty();
    check_doctype(svg, &mut s, "");
    s.offences
}

fn check_doctype(svg: &str, out: &mut Scan, prefix: &str) {
    let mut from = 0;
    while let Some(i) = svg[from..].find("<!DOCTYPE") {
        let start = from + i;
        from = start + 9;
        let rest = &svg[from..];
        // External subset: SYSTEM "..." or PUBLIC "pub" "sys" before any '['.
        let head_end = rest.find(['[', '>']).unwrap_or(rest.len());
        let head = &rest[..head_end];
        if let Some(k) = head.find("SYSTEM").or_else(|| head.find("PUBLIC")) {
            let lits = quoted_literals(&head[k..]);
            let system = lits.last().cloned().unwrap_or_default();
            let public = if head[k..].starts_with("PUBLIC") {
                lits.first().cloned().unwrap_or_default()
            } else {
                String::new()
            };
            let well_known = public.starts_with("-//W3C//DTD SVG")
                && (system.starts_with("http://www.w3.org/")
                    || system.starts_with("https://www.w3.org/"));
            if !well_known {
                out.offences.push(format!(
                    "{prefix}DOCTYPE with an external DTD ({})",
                    system.chars().take(80).collect::<String>()
                ));
            }
        }
    }
    let mut from = 0;
    while let Some(i) = svg[from..].find("<!ENTITY") {
        let start = from + i + 8;
        from = start;
        let decl_end = entity_decl_end(&svg[start..]);
        let decl = &svg[start..start + decl_end];
        let mut tokens = decl.split_whitespace();
        let mut first = tokens.next();
        if first == Some("%") {
            first = tokens.next();
        }
        let _name = first;
        let kind = tokens.next().unwrap_or("");
        if kind.starts_with("SYSTEM") || kind.starts_with("PUBLIC") {
            out.offences.push(format!(
                "{prefix}DOCTYPE declares an external entity: {}",
                decl.trim().chars().take(100).collect::<String>()
            ));
        }
    }
}

pub(crate) fn entity_decl_end(s: &str) -> usize {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return i,
            _ => {}
        }
    }
    s.len()
}

fn quoted_literals(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if (c == '"' || c == '\'')
            && let Some(end) = s[i + 1..].find(c)
        {
            out.push(s[i + 1..i + 1 + end].to_string());
            for _ in 0..end + 1 {
                chars.next();
            }
        }
    }
    out
}

// ---- CSS

fn may_hold_css_ref(v: &str) -> bool {
    if v.len() < 4 {
        return false;
    }
    let l = v.to_ascii_lowercase();
    v.contains('\\')
        || l.contains("url")
        || l.contains("import")
        || l.contains("image(")
        || l.contains("image-set")
        || l.contains("src")
}

struct CssHits {
    refs: Vec<(Range<usize>, String)>,
    hard: Vec<String>,
}

/// Returns the (unescaped) text and the references found in it with ranges into that text.
fn css_refs(text: &str) -> (String, CssHits) {
    let work = css_unescape(text);
    let lower = work.to_ascii_lowercase();
    let mut hits = CssHits {
        refs: Vec::new(),
        hard: Vec::new(),
    };
    for f in ["image(", "image-set(", "cross-fade(", "element("] {
        if lower.contains(f) {
            hits.hard.push(format!("CSS {f} is not allowed"));
        }
    }
    let b = work.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if lower[i..].starts_with("url(") {
            let mut j = i + 4;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let (start, end, next) = if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                let q = b[j];
                let s = j + 1;
                let mut e = s;
                while e < b.len() && b[e] != q {
                    e += 1;
                }
                (s, e, e + 1)
            } else {
                let s = j;
                let mut e = s;
                while e < b.len() && b[e] != b')' {
                    e += 1;
                }
                (s, e, e)
            };
            if end > b.len() || start > end {
                hits.hard.push("unterminated url()".into());
                break;
            }
            let (s2, e2) = trim_range(&work, start, end);
            hits.refs.push((s2..e2, work[s2..e2].to_string()));
            i = next.max(i + 4);
            continue;
        }
        if lower[i..].starts_with("@import") {
            let mut j = i + 7;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                let q = b[j];
                let s = j + 1;
                let mut e = s;
                while e < b.len() && b[e] != q {
                    e += 1;
                }
                if e <= b.len() {
                    hits.refs.push((s..e, work[s..e].to_string()));
                    i = e + 1;
                    continue;
                }
            } else if !lower[j..].starts_with("url(") {
                hits.hard.push("@import without a parseable target".into());
            }
            i = j.max(i + 7);
            continue;
        }
        i += 1;
    }
    (work, hits)
}

fn trim_range(s: &str, start: usize, end: usize) -> (usize, usize) {
    let seg = &s[start..end];
    let lead = seg.len() - seg.trim_start().len();
    let trail = seg.len() - seg.trim_end().len();
    (start + lead, end.saturating_sub(trail).max(start + lead))
}

/// Decode CSS escapes: `\75 rl(` -> `url(`, `\(` -> `(`.
pub(crate) fn css_unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 {
            match it.peek() {
                Some(h) if h.is_ascii_hexdigit() => {
                    hex.push(*h);
                    it.next();
                }
                _ => break,
            }
        }
        if hex.is_empty() {
            match it.next() {
                Some('\n') | None => {}
                Some(o) => out.push(o),
            }
        } else {
            if matches!(it.peek(), Some(w) if w.is_ascii_whitespace()) {
                it.next();
            }
            let cp = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
            out.push(
                char::from_u32(cp)
                    .filter(|c| *c != '\0')
                    .unwrap_or('\u{FFFD}'),
            );
        }
    }
    out
}

pub(crate) fn lower_unescaped(s: &str) -> String {
    css_unescape(s).to_ascii_lowercase()
}

fn pi_href(value: &str) -> Option<String> {
    let l = value.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = l[from..].find("href") {
        let at = from + i;
        let rest = value[at + 4..].trim_start();
        if let Some(rest) = rest.strip_prefix('=') {
            let rest = rest.trim_start();
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                let end = rest[1..].find(q)?;
                return Some(rest[1..1 + end].to_string());
            }
        }
        from = at + 4;
    }
    None
}

// ---- paths and encodings

/// References are URLs, whose separator is `/` everywhere.
fn url_slashes(p: &str) -> String {
    match std::path::MAIN_SEPARATOR {
        '/' => p.to_string(),
        sep => p.replace(sep, "/"),
    }
}

fn scheme_len(r: &str) -> Option<usize> {
    let mut chars = r.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    for (i, c) in chars {
        // `C:/x` is a drive on Windows, as Inkscape reads it there.
        if c == ':' && i == 1 && cfg!(windows) && r[2..].starts_with('/') {
            return None;
        }
        if c == ':' {
            return Some(i);
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return None;
        }
    }
    None
}

fn is_file_as_written(base: Option<&Path>, raw: &str) -> bool {
    let p = Path::new(raw);
    let joined = match base {
        Some(b) => b.join(p),
        None if p.is_absolute() => p.to_path_buf(),
        None => return false,
    };
    normalize(&joined).is_some_and(|p| p.is_file())
}

/// The file an `<image href>` names, as `scan` reads it.
pub(crate) fn image_path(base: Option<&Path>, href: &str) -> Option<PathBuf> {
    let join = |p: &str| base.map_or_else(|| PathBuf::from(p), |b| b.join(p));
    if scheme_len(href).is_none() && is_file_as_written(base, href) {
        return Some(join(href));
    }
    let url = href
        .strip_prefix("file://")
        .map(|p| p.strip_prefix("localhost").unwrap_or(p))
        .unwrap_or(href);
    let cut = &url[..url.find(['?', '#']).unwrap_or(url.len())];
    Some(join(&String::from_utf8(percent_decode_bytes(cut)).ok()?))
}

/// How Inkscape is given an absolute path: as is, but on Windows `C:/x` is not read as a file, only
/// `file:///C:/x` is.
fn file_url(path: &str) -> String {
    match path.as_bytes() {
        [drive, b':', b'/', ..] if cfg!(windows) && drive.is_ascii_alphabetic() => {
            format!("file:///{}:{}", *drive as char, url_encode_path(&path[2..]))
        }
        _ => url_encode_path(path),
    }
}

/// Everything but unreserved characters and `/`, so that Inkscape decodes it to exactly `s`.
fn url_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !c.is_ascii() || c.is_ascii_alphanumeric() || "-._~/".contains(c) {
            out.push(c);
        } else {
            let _ = write!(out, "%{:02X}", c as u32);
        }
    }
    out
}

fn normalize(p: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => out.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
                if out.as_os_str().is_empty() {
                    return None;
                }
            }
            Component::Normal(s) => out.push(s),
        }
    }
    Some(out)
}

/// Canonicalize the longest existing prefix (resolving symlinks) and append the rest.
fn canonical_prefix(p: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = sumi_core::paths::canonical(&cur) {
            let mut out = c;
            for r in rest.iter().rev() {
                out.push(r);
            }
            return out;
        }
        match (cur.file_name().map(|n| n.to_os_string()), cur.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                cur = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

pub(crate) fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = |c: u8| (c as char).to_digit(16);
            if let (Some(a), Some(c)) = (h(b[i + 1]), h(b[i + 2])) {
                out.push((a * 16 + c) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// `file` as seen from the directory `from`. Symlinked directories are resolved, because `..` is
/// taken from where they really are.
fn relative_path(file: &Path, from: &Path) -> PathBuf {
    let real = |p: &Path| sumi_core::paths::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    let from = real(from);
    let file = match (file.parent(), file.file_name()) {
        (Some(dir), Some(name)) => real(dir).join(name),
        _ => file.to_path_buf(),
    };
    let shared = from
        .components()
        .zip(file.components())
        .take_while(|(a, b)| a == b)
        .count();
    let up = from.components().skip(shared).map(|_| "..");
    up.map(PathBuf::from)
        .chain(
            file.components()
                .skip(shared)
                .map(|c| PathBuf::from(c.as_os_str())),
        )
        .collect()
}

fn data_uri_of(file: &Path) -> Option<String> {
    use base64::Engine as _;
    let data = std::fs::read(file).ok()?;
    let kind = match data.get(..12)? {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, 0xff, ..] => "jpeg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "webp",
        _ => return None,
    };
    let data = base64::engine::general_purpose::STANDARD.encode(data);
    Some(format!("data:image/{kind};base64,{data}"))
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            ' ' | '%' | '#' | '?' | '"' | '<' | '>' | '(' | ')' | '\'' => {
                let mut buf = [0u8; 4];
                for b in ch.encode_utf8(&mut buf).bytes() {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn base64_decode(s: &str, lenient_tail: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => {
                if lenient_tail {
                    break;
                }
                continue;
            }
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

pub(crate) fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offences(svg: &str, base: Option<&Path>) -> Vec<String> {
        let ctx = Ctx::new(base, &[]);
        scan(svg, &ctx, Mode::Check).offences
    }

    fn wrap(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#
        )
    }

    #[test]
    fn plain_files_urls_and_css_are_refused() {
        for body in [
            r#"<image href="/etc/hostname"/>"#,
            r#"<image xlink:href="file:///etc/x"/>"#,
            r#"<image xlink:href="FILE:///etc/x"/>"#,
            r#"<image href="http://example.com/a.png"/>"#,
            r#"<image href=" https://example.com/a.png"/>"#,
            r#"<image href="//evil/share/x.png"/>"#,
            r#"<use href="/etc/other.svg#a"/>"#,
            r#"<feImage href="/etc/passwd"/>"#,
            r#"<rect style="fill:url(http://x/y)"/>"#,
            r#"<rect style="fill:URL( 'http://x/y' )"/>"#,
            r#"<rect fill="url(/etc/passwd#a)"/>"#,
            r#"<rect filter="url(file:///etc/x.svg#f)"/>"#,
            r#"<rect style="fill:u\72l(http://x/y)"/>"#,
            r#"<rect style="fill:\75 rl(http://x/y)"/>"#,
            r#"<rect style="background:image-set('a.png' 1x)"/>"#,
            r#"<style>@import url(/etc/x);</style>"#,
            r#"<style>@import "http://x/y.css";</style>"#,
            r#"<style>@IMPORT 'x.css';</style>"#,
            r#"<style>.a{fill:url(http://x)}</style>"#,
            r#"<style><![CDATA[ .a{fill:url(/etc/hostname)} ]]></style>"#,
            r#"<image sodipodi:absref="/etc/hostname" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"/>"#,
            r#"<image x:href="/etc/hostname" xmlns:x="http://www.w3.org/1999/xlink"/>"#,
            r#"<image href="data:text/html,x"/><image href="ftp://a/b"/>"#,
            r#"<image href="/tmp/../etc/hostname"/>"#,
            r#"<image href="%2Fetc%2Fhostname"/>"#,
            r#"<image href="a&#x09;b:c"/>"#,
            r#"<g xml:base="/etc/"><image href="hostname"/></g>"#,
            r#"<image href="relative.png"/>"#,
            r#"<script href="http://x/y.js"/>"#,
        ] {
            assert!(
                !offences(&wrap(body), None).is_empty(),
                "should refuse: {body}"
            );
        }
    }

    #[test]
    fn fragments_data_and_local_files_are_allowed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), [0x89, b'P', b'N', b'G']).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/b.png"), [0x89, b'P', b'N', b'G']).unwrap();
        for body in [
            r##"<use href="#a"/>"##,
            r##"<use xlink:href="#a"/>"##,
            r##"<rect fill="url(#g)" style="clip-path:url('#c');filter:url(&quot;#f&quot;)"/>"##,
            r#"<image href="data:image/png;base64,iVBORw0KGgo="/>"#,
            r#"<image href="a.png"/>"#,
            r#"<image href="sub/b.png?x=1"/>"#,
            r#"<image href="./sub/../a.png"/>"#,
            r##"<a href="http://example.com/">x</a>"##,
            r#"<style>.a{fill:red} @media print{.b{stroke:blue}}</style>"#,
            r#"<text>url(http://x) is only text</text>"#,
        ] {
            assert!(
                offences(&wrap(body), Some(dir.path())).is_empty(),
                "should allow: {body}: {:?}",
                offences(&wrap(body), Some(dir.path()))
            );
        }
        // References are URLs: forward slashes, and `file:///C:/` on Windows.
        let slashed = dir.path().display().to_string().replace('\\', "/");
        let abs = format!(r#"<image href="{slashed}/a.png"/>"#);
        assert!(offences(&wrap(&abs), Some(dir.path())).is_empty());
        let host = if cfg!(windows) { "file:///" } else { "file://" };
        let url = format!(r#"<image href="{host}{slashed}/a.png"/>"#);
        assert!(offences(&wrap(&url), Some(dir.path())).is_empty());
    }

    #[test]
    fn traversal_and_symlinks_are_caught() {
        let dir = tempfile::tempdir().unwrap();
        let doc_dir = dir.path().join("doc");
        std::fs::create_dir(&doc_dir).unwrap();
        std::fs::write(dir.path().join("secret.png"), b"x").unwrap();
        sumi_core::sys::symlink(dir.path().join("secret.png"), doc_dir.join("link.png")).unwrap();
        sumi_core::sys::symlink(dir.path(), doc_dir.join("up")).unwrap();
        for body in [
            r#"<image href="../secret.png"/>"#,
            r#"<image href="link.png"/>"#,
            r#"<image href="up/secret.png"/>"#,
            r#"<image href="sub/../../secret.png"/>"#,
            r#"<image href="%2e%2e/secret.png"/>"#,
            r#"<image href="a/%2E%2E/%2e%2e/secret.png"/>"#,
        ] {
            assert!(
                !offences(&wrap(body), Some(&doc_dir)).is_empty(),
                "should refuse: {body}"
            );
        }
    }

    #[test]
    fn entities_hide_nothing() {
        let svg = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY p "/etc/hostname">]><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><image href="&p;"/></svg>"#;
        assert!(!offences(svg, None).is_empty());
        let sys = r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/hostname">]><svg xmlns="http://www.w3.org/2000/svg"><text>&x;</text></svg>"#;
        let o = offences(sys, None);
        assert!(o.iter().any(|m| m.contains("external entity")), "{o:?}");
        let public = r#"<!DOCTYPE svg [<!ENTITY % x PUBLIC "a" "http://x/y.dtd"> %x;]><svg xmlns="http://www.w3.org/2000/svg"/>"#;
        assert!(!offences(public, None).is_empty());
        let ext = r#"<!DOCTYPE svg SYSTEM "file:///etc/passwd"><svg xmlns="http://www.w3.org/2000/svg"/>"#;
        assert!(!offences(ext, None).is_empty());
        let w3c = r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><svg xmlns="http://www.w3.org/2000/svg"/>"#;
        assert!(offences(w3c, None).is_empty());
        let internal =
            r#"<!DOCTYPE svg [<!ENTITY ns "http://www.w3.org/2000/svg">]><svg xmlns="&ns;"/>"#;
        assert!(offences(internal, None).is_empty());
    }

    #[test]
    fn malformed_documents_are_refused() {
        assert!(!offences("<svg><image href='/etc/x'", None).is_empty());
        assert!(!offences("not xml", None).is_empty());
    }

    #[test]
    fn xml_stylesheet_instruction() {
        let svg = r#"<?xml-stylesheet type="text/css" href="/etc/x.css"?><svg xmlns="http://www.w3.org/2000/svg"/>"#;
        assert!(!offences(svg, None).is_empty());
        let ok = r##"<?xml-stylesheet type="text/css" href="#s"?><svg xmlns="http://www.w3.org/2000/svg"/>"##;
        assert!(offences(ok, None).is_empty());
    }

    #[test]
    fn nested_data_svg_is_scanned() {
        let inner =
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="/etc/hostname"/></svg>"#;
        let uri = format!(
            "data:image/svg+xml;utf8,{}",
            inner.replace('<', "%3C").replace('>', "%3E")
        );
        assert!(!offences(&wrap(&format!(r#"<image href="{uri}"/>"#)), None).is_empty());
        // mislabeled media type, base64 payload
        let b64 = b64_encode(inner.as_bytes());
        let uri = format!("data:image/png;base64,{b64}");
        assert!(!offences(&wrap(&format!(r#"<image href="{uri}"/>"#)), None).is_empty());
        let good = b64_encode(br#"<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>"#);
        let uri = format!("data:image/svg+xml;base64,{good}");
        assert!(offences(&wrap(&format!(r#"<image href="{uri}"/>"#)), None).is_empty());
    }

    #[test]
    fn nested_local_svg_is_scanned() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("evil.svg"),
            wrap(r#"<image href="/etc/hostname"/>"#),
        )
        .unwrap();
        std::fs::write(dir.path().join("fine.svg"), wrap(r#"<rect/>"#)).unwrap();
        let o = offences(&wrap(r#"<image href="evil.svg"/>"#), Some(dir.path()));
        assert!(!o.is_empty(), "{o:?}");
        assert!(offences(&wrap(r#"<use href="fine.svg#a"/>"#), Some(dir.path())).is_empty());
    }

    #[test]
    fn relative_references_are_rewritten_both_ways() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("my img.png"), b"x").unwrap();
        let base = sumi_core::paths::canonical(dir.path()).unwrap();
        let svg = wrap(
            r##"<image href="my%20img.png#x"/><rect style="fill:url(my%20img.png)"/><use href="#k"/>"##,
        );
        let mut ctx = Ctx::new(Some(&base), &[]);
        let dest = base.join("out/deep");
        ctx.rel_to = Some(&dest);
        let s = scan(&svg, &ctx, Mode::Relative);
        assert!(s.offences.is_empty(), "{:?}", s.offences);
        let moved = s.apply(&svg);
        assert!(moved.contains(r#"href="../../my%20img.png#x""#), "{moved}");
        assert!(moved.contains("url(../../my%20img.png)"), "{moved}");
        assert!(moved.contains(r##"href="#k""##));
        // Inkscape wrote refs relative to a scratch dir next to the doc dir.
        let scratch = base.parent().unwrap().to_path_buf();
        let name = base.file_name().unwrap().to_string_lossy().to_string();
        let out = wrap(&format!(r#"<image href="{name}/my%20img.png"/>"#));
        let mut ctx2 = Ctx::new(Some(&scratch), std::slice::from_ref(&base));
        ctx2.rel_to = Some(&base);
        let s2 = scan(&out, &ctx2, Mode::FromInkscape);
        assert!(s2.offences.is_empty(), "{:?}", s2.offences);
        assert!(s2.apply(&out).contains(r#"href="my%20img.png""#));
    }

    fn b64_encode(b: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut o = String::new();
        for ch in b.chunks(3) {
            let n = (ch[0] as u32) << 16
                | (*ch.get(1).unwrap_or(&0) as u32) << 8
                | *ch.get(2).unwrap_or(&0) as u32;
            o.push(T[(n >> 18) as usize & 63] as char);
            o.push(T[(n >> 12) as usize & 63] as char);
            o.push(if ch.len() > 1 {
                T[(n >> 6) as usize & 63] as char
            } else {
                '='
            });
            o.push(if ch.len() > 2 {
                T[n as usize & 63] as char
            } else {
                '='
            });
        }
        o
    }
}
