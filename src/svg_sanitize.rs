use regex::{Regex, RegexBuilder};
use std::borrow::Cow;
use std::sync::OnceLock;

const BLOCKED_TAGS: [&[u8]; 9] = [
    b"script",
    b"foreignobject",
    b"iframe",
    b"object",
    b"embed",
    b"applet",
    b"meta",
    b"link",
    b"base",
];

/// Only 4 ASCII bytes can trigger any SVG sanitization rule:
/// `<` (tags / DOCTYPE / ENTITY), `=` (event/ref attrs), `(` (CSS url/expression), `@` (@import).
const SCAN_TRIGGERS: [u8; 256] = {
    let mut t = [0u8; 256];
    t[b'<' as usize] = 1;
    t[b'=' as usize] = 2;
    t[b'(' as usize] = 3;
    t[b'@' as usize] = 4;
    t
};

#[inline]
fn starts_with_ascii_ci(haystack: &[u8], prefix: &[u8]) -> bool {
    haystack.len() >= prefix.len() && haystack[..prefix.len()].eq_ignore_ascii_case(prefix)
}

#[inline]
fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.len() < needle.len() {
        return false;
    }
    let first = needle[0];
    let limit = haystack.len() - needle.len();
    let mut i = 0usize;
    while i <= limit {
        if haystack[i].eq_ignore_ascii_case(&first)
            && haystack[i..i + needle.len()].eq_ignore_ascii_case(needle)
        {
            return true;
        }
        i += 1;
    }
    false
}

#[inline]
fn is_tag_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

#[inline]
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn skip_ws(s: &str, mut i: usize) -> usize {
    let bytes = s.as_bytes();
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if b.is_ascii_whitespace() {
                i += 1;
            } else {
                break;
            }
        } else if let Some(ch) = s[i..].chars().next() {
            if ch.is_whitespace() {
                i += ch.len_utf8();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    i
}

#[inline]
fn skip_ws_back(s: &str, mut i: usize) -> usize {
    let bytes = s.as_bytes();
    while i > 0 {
        let b = bytes[i - 1];
        if b < 0x80 {
            if b.is_ascii_whitespace() {
                i -= 1;
            } else {
                break;
            }
        } else if let Some(ch) = s[..i].chars().next_back() {
            if ch.is_whitespace() {
                i -= ch.len_utf8();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    i
}

/// Parses an optional XML namespace prefix (`[a-zA-Z0-9_-]+:`) and local tag name
/// starting right after `<` or `</`. Returns `(local_name_bytes, end_offset)`.
#[inline]
fn parse_xml_tag_name(bytes: &[u8], start: usize) -> Option<(&[u8], usize)> {
    let mut i = start;
    while i < bytes.len() && is_tag_name_byte(bytes[i]) {
        i += 1;
    }
    if i == start {
        return None;
    }
    if bytes.get(i) == Some(&b':') {
        let local_start = i + 1;
        let mut j = local_start;
        while j < bytes.len() && is_tag_name_byte(bytes[j]) {
            j += 1;
        }
        if j == local_start {
            return None;
        }
        Some((&bytes[local_start..j], j))
    } else {
        Some((&bytes[start..i], i))
    }
}

/// Parses an attribute value starting at `start` (right after `=` and optional whitespace).
/// Returns `(unquoted_value_slice, end_offset)`.
fn parse_attr_value(s: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let first = *bytes.get(start)?;
    if first == b'"' || first == b'\'' {
        let val_start = start + 1;
        let rel_end = bytes[val_start..].iter().position(|&b| b == first)?;
        let val_end = val_start + rel_end;
        Some((&s[val_start..val_end], val_end + 1))
    } else {
        let mut i = start;
        while i < bytes.len() {
            let b = bytes[i];
            if b < 0x80 {
                if b.is_ascii_whitespace()
                    || b == b'>'
                    || (b == b'/' && bytes.get(i + 1) == Some(&b'>'))
                {
                    break;
                }
                i += 1;
            } else if let Some(ch) = s[i..].chars().next() {
                if ch.is_whitespace() {
                    break;
                }
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        if i == start {
            None
        } else {
            Some((&s[start..i], i))
        }
    }
}

/// Matches a CSS `url(...)` starting at `start` (where `bytes[start..]` starts with `url(`).
/// Returns `(inner_target, end_offset_after_closing_paren)`.
fn parse_css_url(s: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let i = skip_ws(s, start + 4);
    let first = *bytes.get(i)?;
    if first == b'"' || first == b'\'' {
        let val_start = i + 1;
        let rel_end = bytes[val_start..].iter().position(|&b| b == first)?;
        let val_end = val_start + rel_end;
        let after_quote = skip_ws(s, val_end + 1);
        if bytes.get(after_quote) == Some(&b')') {
            Some((&s[val_start..val_end], after_quote + 1))
        } else {
            None
        }
    } else {
        let rel_end = bytes[i..].iter().position(|&b| b == b')')?;
        let val_end = i + rel_end;
        Some((&s[start + 4..val_end], val_end + 1))
    }
}

#[inline]
fn is_blocked_tag_name(name: &[u8]) -> bool {
    BLOCKED_TAGS
        .iter()
        .any(|blocked| name.eq_ignore_ascii_case(blocked))
}

#[inline]
fn is_event_attr_name(name: &[u8]) -> bool {
    name.len() >= 2
        && name[0].eq_ignore_ascii_case(&b'o')
        && name[1].eq_ignore_ascii_case(&b'n')
        && name[2..].iter().all(|&b| is_tag_name_byte(b))
}

#[inline]
fn is_ref_attr_name(name: &[u8]) -> bool {
    let len = name.len();
    if len < 3 {
        return false;
    }
    match name[len - 1].to_ascii_lowercase() {
        b'f' => {
            if len == 4 {
                name.eq_ignore_ascii_case(b"href")
            } else if len > 5 && name[len - 5] == b':' {
                name[len - 4..].eq_ignore_ascii_case(b"href")
                    && name[..len - 5].iter().all(|&b| is_tag_name_byte(b))
            } else {
                false
            }
        }
        b'c' => len == 3 && name.eq_ignore_ascii_case(b"src"),
        b'n' => {
            (len == 6 && name.eq_ignore_ascii_case(b"action"))
                || (len == 10 && name.eq_ignore_ascii_case(b"formaction"))
        }
        _ => false,
    }
}

#[inline]
fn is_safe_use_ref(val: &str) -> bool {
    let t = val.trim();
    t.is_empty() || t.starts_with('#')
}

/// Checks whether `name_start` is preceded by whitespace or a `<tag/` boundary,
/// returning the drop-start offset (beginning of the whitespace run or `/` separator).
#[inline]
fn attr_separator_start(s: &str, name_start: usize) -> Option<usize> {
    if name_start == 0 {
        return None;
    }
    let bytes = s.as_bytes();
    let prev = bytes[name_start - 1];
    if prev < 0x80 {
        if prev.is_ascii_whitespace() {
            return Some(skip_ws_back(s, name_start));
        }
        if prev == b'/' && name_start >= 3 {
            // Check for `<[ns:]tag/` immediately before attribute
            let mut k = name_start - 1;
            while k > 0 && (is_tag_name_byte(bytes[k - 1]) || bytes[k - 1] == b':') {
                k -= 1;
            }
            if k > 0 && k < name_start - 1 && bytes[k - 1] == b'<' {
                return Some(name_start - 1);
            }
        }
        None
    } else {
        let ws_start = skip_ws_back(s, name_start);
        (ws_start < name_start).then_some(ws_start)
    }
}

/// Inspects an attribute centered at `=` index `eq_pos`.
/// Returns `Some((drop_start, is_unsafe, val_end))` only when the attribute is an event handler
/// or ref attribute with a valid separator and value.
#[inline]
fn inspect_attr_around_eq(s: &str, eq_pos: usize) -> Option<(usize, bool, usize)> {
    let bytes = s.as_bytes();
    let name_end = skip_ws_back(s, eq_pos);
    if name_end == 0 {
        return None;
    }
    let last_b = bytes[name_end - 1];
    if !is_tag_name_byte(last_b) {
        return None;
    }
    let mut name_start = name_end;
    while name_start > 0
        && (is_tag_name_byte(bytes[name_start - 1]) || bytes[name_start - 1] == b':')
    {
        name_start -= 1;
    }
    let name = &bytes[name_start..name_end];
    let is_event = is_event_attr_name(name);
    let is_ref = !is_event && is_ref_attr_name(name);
    if !is_event && !is_ref {
        return None;
    }
    let drop_start = attr_separator_start(s, name_start)?;
    let val_start = skip_ws(s, eq_pos + 1);
    let (val, val_end) = parse_attr_value(s, val_start)?;
    let is_unsafe = is_event || !is_safe_svg_ref(val);
    Some((drop_start, is_unsafe, val_end))
}

/// Finds the end offset of a matching closing tag `</[ns:]target_name\s*>` starting from `from`.
fn find_closing_tag_end(s: &str, from: usize, target_name: &[u8]) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let rel = bytes[i..].iter().position(|&b| b == b'<')?;
        let pos = i + rel;
        if bytes.get(pos + 1) == Some(&b'/') {
            if let Some((close_name, after_name)) = parse_xml_tag_name(bytes, pos + 2) {
                if close_name.eq_ignore_ascii_case(target_name) {
                    let gt_pos = skip_ws(s, after_name);
                    if bytes.get(gt_pos) == Some(&b'>') {
                        return Some(gt_pos + 1);
                    }
                }
            }
        }
        i = pos + 1;
    }
    None
}

/// Given an opening tag `<[ns:]tag_name` whose name ends at `tag_end`, finds the full span end
/// (either `/>` or matching `</[ns:]tag_name\s*>`).
#[inline]
fn find_tag_full_end(s: &str, tag_start: usize, tag_name: &[u8], tag_end: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let gt_rel = bytes[tag_end..].iter().position(|&b| b == b'>')?;
    let gt_pos = tag_end + gt_rel;
    let is_self_closing = gt_pos > tag_start && bytes[gt_pos - 1] == b'/';
    if is_self_closing {
        Some(gt_pos + 1)
    } else {
        Some(find_closing_tag_end(s, gt_pos + 1, tag_name).unwrap_or(gt_pos + 1))
    }
}

/// Checks every ref attribute (`href`, `*:href`, `src`, `formaction`, `action`) inside `tag`
/// against `is_allowed`. Returns `true` if all refs are safe.
fn tag_refs_all_safe(tag: &str, is_allowed: impl Fn(&str) -> bool) -> bool {
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'=') else {
            break;
        };
        let eq_pos = i + rel;
        let name_end = skip_ws_back(tag, eq_pos);
        let mut name_start = name_end;
        while name_start > 0
            && (is_tag_name_byte(bytes[name_start - 1]) || bytes[name_start - 1] == b':')
        {
            name_start -= 1;
        }
        if name_start < name_end
            && is_ref_attr_name(&bytes[name_start..name_end])
            && attr_separator_start(tag, name_start).is_some()
        {
            let val_start = skip_ws(tag, eq_pos + 1);
            if let Some((val, val_end)) = parse_attr_value(tag, val_start) {
                if !is_allowed(val) {
                    return false;
                }
                i = val_end;
                continue;
            }
        }
        i = eq_pos + 1;
    }
    true
}

/// Returns `true` if an `<animate>`, `<animateTransform>`, or `<set>` opening tag has an
/// `attributeName` targeting `href` / `*:href` or containing HTML character entities (`&#`).
fn animate_tag_is_dangerous(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    let open_end = bytes.iter().position(|&b| b == b'>').unwrap_or(bytes.len());
    let open_tag = &tag[..open_end];
    let ob = open_tag.as_bytes();
    let mut i = 0usize;
    while i < ob.len() {
        let Some(rel) = ob[i..].iter().position(|&b| b == b'=') else {
            break;
        };
        let eq_pos = i + rel;
        let name_end = skip_ws_back(open_tag, eq_pos);
        let mut name_start = name_end;
        while name_start > 0 && is_tag_name_byte(ob[name_start - 1]) {
            name_start -= 1;
        }
        if ob[name_start..name_end].eq_ignore_ascii_case(b"attributename")
            && attr_separator_start(open_tag, name_start).is_some()
        {
            let val_start = skip_ws(open_tag, eq_pos + 1);
            if let Some((val, val_end)) = parse_attr_value(open_tag, val_start) {
                let t = val.trim().as_bytes();
                if t.eq_ignore_ascii_case(b"href")
                    || (t.len() > 5
                        && t[t.len() - 5] == b':'
                        && t[t.len() - 4..].eq_ignore_ascii_case(b"href"))
                    || t.windows(2).any(|w| w == b"&#")
                {
                    return true;
                }
                i = val_end;
                continue;
            }
        }
        i = eq_pos + 1;
    }
    false
}

#[derive(Default)]
struct SvgScanFlags {
    has_svg_open: bool,
    has_doctype_or_entity: bool,
    has_blocked_tag: bool,
    has_unsafe_animate: bool,
    has_unsafe_image_tag: bool,
    has_unsafe_use_tag: bool,
    has_unsafe_attr: bool,
    has_unsafe_css_url: bool,
    has_css_import_or_expr: bool,
}

fn scan_svg_flags(s: &str) -> SvgScanFlags {
    let mut flags = SvgScanFlags::default();
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let kind = SCAN_TRIGGERS[bytes[i] as usize];
        if kind == 0 {
            i += 1;
            continue;
        }
        match kind {
            1 => {
                // `<`
                let rest = &bytes[i..];
                if starts_with_ascii_ci(rest, b"<svg") {
                    flags.has_svg_open = true;
                } else if starts_with_ascii_ci(rest, b"<!doctype")
                    || starts_with_ascii_ci(rest, b"<!entity")
                {
                    flags.has_doctype_or_entity = true;
                    return flags;
                }
                if let Some((tag_name, tag_end)) = parse_xml_tag_name(bytes, i + 1) {
                    let boundary_ok = bytes.get(tag_end).is_none_or(|&nb| !is_word_byte(nb));
                    if boundary_ok {
                        if is_blocked_tag_name(tag_name) {
                            flags.has_blocked_tag = true;
                        } else if tag_name.eq_ignore_ascii_case(b"animate")
                            || tag_name.eq_ignore_ascii_case(b"animatetransform")
                            || tag_name.eq_ignore_ascii_case(b"set")
                        {
                            if let Some(full_end) = find_tag_full_end(s, i, tag_name, tag_end) {
                                if animate_tag_is_dangerous(&s[i..full_end]) {
                                    flags.has_unsafe_animate = true;
                                }
                            }
                        } else if tag_name.eq_ignore_ascii_case(b"image") {
                            if let Some(full_end) = find_tag_full_end(s, i, tag_name, tag_end) {
                                if !tag_refs_all_safe(&s[i..full_end], is_safe_svg_ref) {
                                    flags.has_unsafe_image_tag = true;
                                }
                            }
                        } else if tag_name.eq_ignore_ascii_case(b"use") {
                            if let Some(full_end) = find_tag_full_end(s, i, tag_name, tag_end) {
                                if !tag_refs_all_safe(&s[i..full_end], is_safe_use_ref) {
                                    flags.has_unsafe_use_tag = true;
                                }
                            }
                        }
                    }
                }
            }
            2 => {
                // `=`
                if let Some((_, true, _)) = inspect_attr_around_eq(s, i) {
                    flags.has_unsafe_attr = true;
                }
            }
            3 => {
                // `(`
                if i >= 3 && bytes[i - 3..i].eq_ignore_ascii_case(b"url") {
                    if let Some((target, _)) = parse_css_url(s, i - 3) {
                        if !is_safe_svg_ref(target.trim()) {
                            flags.has_unsafe_css_url = true;
                        }
                    }
                } else {
                    let expr_end = skip_ws_back(s, i);
                    if expr_end >= 10
                        && bytes[expr_end - 10..expr_end].eq_ignore_ascii_case(b"expression")
                    {
                        flags.has_css_import_or_expr = true;
                    }
                }
            }
            _ => {
                // `@`
                if starts_with_ascii_ci(&bytes[i..], b"@import") {
                    flags.has_css_import_or_expr = true;
                }
            }
        }
        i += 1;
    }

    flags
}

/// Strips all paired, self-closing, and unclosed occurrences of `BLOCKED_TAGS` in one linear pass.
/// Loops up to 4 rounds if a removal reconstitutes another blocked tag (e.g. `<scr<script></script>ipt>`).
fn strip_blocked_tags<'a>(mut input: Cow<'a, str>) -> Cow<'a, str> {
    for _round in 0..4 {
        let bytes = input.as_bytes();
        let mut out: Option<String> = None;
        let mut last = 0usize;
        let mut i = 0usize;

        while i < bytes.len() {
            let Some(rel) = bytes[i..].iter().position(|&b| b == b'<') else {
                break;
            };
            let tag_start = i + rel;
            if let Some((tag_name, tag_end)) = parse_xml_tag_name(bytes, tag_start + 1) {
                let boundary_ok = bytes.get(tag_end).is_none_or(|&nb| !is_word_byte(nb));
                if boundary_ok && is_blocked_tag_name(tag_name) {
                    if let Some(drop_end) = find_tag_full_end(&input, tag_start, tag_name, tag_end)
                    {
                        let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                        buf.push_str(&input[last..tag_start]);
                        i = drop_end;
                        last = drop_end;
                        continue;
                    }
                }
            }
            i = tag_start + 1;
        }

        let Some(mut buf) = out else {
            break;
        };
        buf.push_str(&input[last..]);
        input = Cow::Owned(buf);
    }
    input
}

/// Strips `<animate>`, `<animateTransform>`, and `<set>` tags that target `href` / `*:href`
/// or use HTML character entities in `attributeName`.
fn strip_animate_href_tags<'a>(input: Cow<'a, str>) -> Cow<'a, str> {
    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let tag_start = i + rel;
        if let Some((tag_name, tag_end)) = parse_xml_tag_name(bytes, tag_start + 1) {
            let boundary_ok = bytes.get(tag_end).is_none_or(|&nb| !is_word_byte(nb));
            if boundary_ok
                && (tag_name.eq_ignore_ascii_case(b"animate")
                    || tag_name.eq_ignore_ascii_case(b"animatetransform")
                    || tag_name.eq_ignore_ascii_case(b"set"))
            {
                if let Some(full_end) = find_tag_full_end(&input, tag_start, tag_name, tag_end) {
                    if animate_tag_is_dangerous(&input[tag_start..full_end]) {
                        let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                        buf.push_str(&input[last..tag_start]);
                        i = full_end;
                        last = full_end;
                        continue;
                    }
                    i = full_end;
                    continue;
                }
            }
        }
        i = tag_start + 1;
    }

    match out {
        Some(mut buf) => {
            buf.push_str(&input[last..]);
            Cow::Owned(buf)
        }
        None => input,
    }
}

/// Drops `<[ns:]target_tag .../>` or `<[ns:]target_tag ...>...</[ns:]target_tag>` whenever
/// any ref attribute inside fails `is_allowed`. Returns `Cow::Borrowed` if every tag is safe.
fn sanitize_filtered_tags<'a>(
    input: Cow<'a, str>,
    target_tag: &[u8],
    is_allowed: impl Fn(&str) -> bool,
) -> Cow<'a, str> {
    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let tag_start = i + rel;
        if let Some((tag_name, tag_end)) = parse_xml_tag_name(bytes, tag_start + 1) {
            let boundary_ok = bytes.get(tag_end).is_none_or(|&nb| !is_word_byte(nb));
            if boundary_ok && tag_name.eq_ignore_ascii_case(target_tag) {
                if let Some(full_end) = find_tag_full_end(&input, tag_start, tag_name, tag_end) {
                    if !tag_refs_all_safe(&input[tag_start..full_end], &is_allowed) {
                        let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                        buf.push_str(&input[last..tag_start]);
                        i = full_end;
                        last = full_end;
                        continue;
                    }
                    i = full_end;
                    continue;
                }
            }
        }
        i = tag_start + 1;
    }

    match out {
        Some(mut buf) => {
            buf.push_str(&input[last..]);
            Cow::Owned(buf)
        }
        None => input,
    }
}

/// Strips all `on*=` event handler attributes and unsafe `href`/`*:href`/`src`/`formaction`/`action`
/// attributes in a single `=`-driven pass, keeping `Cow::Borrowed` when nothing is modified.
fn sanitize_event_and_ref_attrs<'a>(input: Cow<'a, str>) -> Cow<'a, str> {
    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'=') else {
            break;
        };
        let eq_pos = i + rel;
        if let Some((drop_start, true, val_end)) = inspect_attr_around_eq(&input, eq_pos) {
            if drop_start >= last {
                let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                buf.push_str(&input[last..drop_start]);
                last = val_end;
                i = val_end;
                continue;
            }
        }
        i = eq_pos + 1;
    }

    match out {
        Some(mut buf) => {
            buf.push_str(&input[last..]);
            Cow::Owned(buf)
        }
        None => input,
    }
}

/// Replaces unsafe CSS `url(...)` references with `none` in a single `(`-driven pass,
/// keeping `Cow::Borrowed` when all `url(...)` references are safe.
fn sanitize_css_urls<'a>(input: Cow<'a, str>) -> Cow<'a, str> {
    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'(') else {
            break;
        };
        let paren_pos = i + rel;
        if paren_pos >= 3 && bytes[paren_pos - 3..paren_pos].eq_ignore_ascii_case(b"url") {
            let url_start = paren_pos - 3;
            if url_start >= last {
                if let Some((target, end)) = parse_css_url(&input, url_start) {
                    if !is_safe_svg_ref(target.trim()) {
                        let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                        buf.push_str(&input[last..url_start]);
                        buf.push_str("none");
                        last = end;
                    }
                    i = end;
                    continue;
                }
            }
        }
        i = paren_pos + 1;
    }

    match out {
        Some(mut buf) => {
            buf.push_str(&input[last..]);
            Cow::Owned(buf)
        }
        None => input,
    }
}

fn apply_cow_regex_replace<'a>(input: Cow<'a, str>, rx: &Regex, rep: &str) -> Cow<'a, str> {
    match rx.replace_all(&input, rep) {
        Cow::Borrowed(_) => input,
        Cow::Owned(s) => Cow::Owned(s),
    }
}

pub fn is_safe_svg_ref(val: &str) -> bool {
    let t = val.trim();
    if t.is_empty() || t.starts_with('#') {
        return true;
    }
    let b = t.as_bytes();
    starts_with_ascii_ci(b, b"data:image/png;")
        || starts_with_ascii_ci(b, b"data:image/jpeg;")
        || starts_with_ascii_ci(b, b"data:image/webp;")
}

pub fn sanitize_svg_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("Selected SVG file is empty.".to_string());
    }
    if bytes.len() > 5 * 1024 * 1024 {
        return Err("SVG file must be smaller than 5 MB.".to_string());
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| "SVG file must be valid UTF-8 text.".to_string())?;

    let flags = scan_svg_flags(text);
    if flags.has_doctype_or_entity {
        return Err("SVG files with DOCTYPE or ENTITY declarations are not allowed.".to_string());
    }
    if !flags.has_svg_open {
        return Err("File does not appear to be a valid SVG vector image.".to_string());
    }

    static RX_CSS_IMPORT: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_CSS_EXPRESSION: OnceLock<Option<Regex>> = OnceLock::new();

    let mut clean = Cow::Borrowed(text);
    let mut tags_mutated = false;

    if flags.has_blocked_tag {
        let next = strip_blocked_tags(clean);
        if matches!(next, Cow::Owned(_)) {
            tags_mutated = true;
        }
        clean = next;
    }

    if flags.has_unsafe_animate || tags_mutated {
        let was_owned = matches!(clean, Cow::Owned(_));
        clean = strip_animate_href_tags(clean);
        if !was_owned && matches!(clean, Cow::Owned(_)) {
            tags_mutated = true;
        }
    }

    if flags.has_unsafe_image_tag || tags_mutated {
        let was_owned = matches!(clean, Cow::Owned(_));
        clean = sanitize_filtered_tags(clean, b"image", is_safe_svg_ref);
        if !was_owned && matches!(clean, Cow::Owned(_)) {
            tags_mutated = true;
        }
    }

    if flags.has_unsafe_use_tag || tags_mutated {
        let was_owned = matches!(clean, Cow::Owned(_));
        clean = sanitize_filtered_tags(clean, b"use", is_safe_use_ref);
        if !was_owned && matches!(clean, Cow::Owned(_)) {
            tags_mutated = true;
        }
    }

    // If any tag removal mutated the document, re-run attribute and CSS passes unconditionally
    // to defeat split/reconstitution payloads like `<svg on<script></script>load="alert(1)">`.
    if flags.has_unsafe_attr || tags_mutated {
        clean = sanitize_event_and_ref_attrs(clean);
    }

    if flags.has_unsafe_css_url || tags_mutated {
        clean = sanitize_css_urls(clean);
    }

    if (flags.has_css_import_or_expr || tags_mutated)
        && contains_ascii_ci(clean.as_bytes(), b"@import")
    {
        if let Some(rx) = RX_CSS_IMPORT
            .get_or_init(|| {
                RegexBuilder::new(r"@import\s+[^;}\n]+;?")
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .as_ref()
        {
            clean = apply_cow_regex_replace(clean, rx, "");
        }
    }

    if (flags.has_css_import_or_expr || tags_mutated)
        && contains_ascii_ci(clean.as_bytes(), b"expression")
    {
        if let Some(rx) = RX_CSS_EXPRESSION
            .get_or_init(|| {
                RegexBuilder::new(r"expression\s*\([^)]*\)")
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .as_ref()
        {
            clean = apply_cow_regex_replace(clean, rx, "none");
        }
    }

    match clean {
        Cow::Borrowed(orig) => Ok(orig.as_bytes().to_vec()),
        Cow::Owned(s) => {
            if !contains_ascii_ci(s.as_bytes(), b"<svg") {
                return Err("SVG content was invalid after security sanitization.".to_string());
            }
            Ok(s.into_bytes())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_svg_strips_dangerous_tags_handlers_and_external_refs() {
        let dirty = br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"><script>evil()</script><foreignObject><div onclick="x()">hi</div></foreignObject><image href="https://evil.example/a.png"/><image xlink:href="data:image/png;base64,AA=="/><use href="https://evil.example/s.svg#x"/><a href="javascript:alert(2)"><rect fill="url(https://evil.example/p)" width="10" height="10"/></a><animate attributeName="href" to="javascript:alert(3)"/></svg>"#;
        let out = String::from_utf8(sanitize_svg_bytes(dirty).unwrap()).unwrap();
        let lower = out.to_ascii_lowercase();
        assert!(lower.contains("<svg"));
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("<foreignobject"));
        assert!(!lower.contains("onload="));
        assert!(!lower.contains("onclick="));
        assert!(!lower.contains("javascript:"));
        assert!(!lower.contains("https://evil.example"));
        assert!(!lower.contains("<animate"));
        assert!(lower.contains("data:image/png;base64,aa=="));

        assert!(sanitize_svg_bytes(
            b"<!DOCTYPE svg [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]><svg>&xxe;</svg>"
        )
        .is_err());
    }

    #[test]
    fn sanitize_svg_blocks_obfuscated_xss_variants_and_preserves_clean_svg() {
        // Entity-obfuscated javascript:, mixed-case <ScRiPt>, slash-separated event handler,
        // nested reconstitution, CSS @import / expression(), custom namespace href, <set>, etc.
        let tricky = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink"><style>@import url("https://evil.example/a.css"); .a{width:expression(alert(1)); fill:URL( 'JaVaScRiPt:alert(2)' );}</style><ScRiPt>alert(3)</ScRiPt><scr<script></script>ipt>alert(4)</script><svg/onload="alert(5)"/><a href="&#x6a;avascript:alert(6)" x:href="vbscript:msgbox(1)"><rect style="fill:url(&#x6a;avascript:alert(7))" width="10" height="10"/></a><set attributeName="&#x68;ref" to="javascript:alert(8)"/><iframe src="https://evil.example"></iframe><embed src="https://evil.example/a.swf"/><object data="https://evil.example/o"></object><use href="data:image/png;base64,AA=="/><use href="#safe-dot"/></svg>"##;
        let out = String::from_utf8(sanitize_svg_bytes(tricky).unwrap()).unwrap();
        let lower = out.to_ascii_lowercase();
        assert!(lower.contains("<svg"));
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("alert("));
        assert!(!lower.contains("onload="));
        assert!(!lower.contains("javascript:"));
        assert!(!lower.contains("vbscript:"));
        assert!(!lower.contains("&#x6a;"));
        assert!(!lower.contains("@import"));
        assert!(!lower.contains("expression("));
        assert!(!lower.contains("<set"));
        assert!(!lower.contains("<iframe"));
        assert!(!lower.contains("<embed"));
        assert!(!lower.contains("<object"));
        assert!(!lower.contains("data:image/png;base64,aa=="));
        assert!(lower.contains(r##"<use href="#safe-dot"/>"##));

        // Clean SVG with local fragment url(#bg), <use href="#dot"/>, and safe <animate> passes through intact
        let clean = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="bg"/><circle id="dot" r="4"/></defs><rect width="64" height="64" fill="url(#bg)"/><use href="#dot" x="8" y="8"/><animate attributeName="opacity" from="0" to="1" dur="1s"/></svg>"##;
        let clean_out = sanitize_svg_bytes(clean).unwrap();
        assert_eq!(clean_out, clean);
    }
}
