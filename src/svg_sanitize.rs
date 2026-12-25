use regex::{Regex, RegexBuilder};
use std::sync::OnceLock;

pub fn is_safe_svg_ref(val: &str) -> bool {
    let t = val.trim();
    if t.is_empty() || t.starts_with('#') {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    lower.starts_with("data:image/png;")
        || lower.starts_with("data:image/jpeg;")
        || lower.starts_with("data:image/webp;")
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
    let lower = text.to_ascii_lowercase();
    if !lower.contains("<svg") {
        return Err("File does not appear to be a valid SVG vector image.".to_string());
    }
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err("SVG files with DOCTYPE or ENTITY declarations are not allowed.".to_string());
    }

    static RX_DANGEROUS_PAIRED: OnceLock<Vec<Option<Regex>>> = OnceLock::new();
    static RX_DANGEROUS_SELF: OnceLock<Vec<Option<Regex>>> = OnceLock::new();
    static RX_ANIMATE_HREF: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_IMAGE_TAG: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_USE_TAG: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_HREF_ATTR: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_EVENT_ATTR: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_CSS_URL: OnceLock<Option<Regex>> = OnceLock::new();

    const BLOCKED_TAGS: [&str; 9] = [
        "script",
        "foreignobject",
        "iframe",
        "object",
        "embed",
        "applet",
        "meta",
        "link",
        "base",
    ];

    let mut clean = text.to_string();

    let paired = RX_DANGEROUS_PAIRED.get_or_init(|| {
        BLOCKED_TAGS
            .iter()
            .map(|t| {
                RegexBuilder::new(&format!(
                    r"<(?:[a-z0-9_-]+:)?{t}\b[^>]*>[\s\S]*?</(?:[a-z0-9_-]+:)?{t}\s*>"
                ))
                .case_insensitive(true)
                .build()
                .ok()
            })
            .collect()
    });
    for rx in paired.iter().flatten() {
        clean = rx.replace_all(&clean, "").into_owned();
    }

    let self_closing = RX_DANGEROUS_SELF.get_or_init(|| {
        BLOCKED_TAGS
            .iter()
            .map(|t| {
                RegexBuilder::new(&format!(r"<(?:[a-z0-9_-]+:)?{t}\b[^>]*/?>"))
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .collect()
    });
    for rx in self_closing.iter().flatten() {
        clean = rx.replace_all(&clean, "").into_owned();
    }

    if let Some(rx) = RX_ANIMATE_HREF
        .get_or_init(|| {
            RegexBuilder::new(
                r#"<(?:[a-z0-9_-]+:)?(?:animate|animatetransform|set)\b[^>]*\battributename\s*=\s*(?:"(?:xlink:)?href"|'(?:xlink:)?href'|(?:xlink:)?href)[^>]*?(?:/>|>[\s\S]*?</(?:[a-z0-9_-]+:)?(?:animate|animatetransform|set)\s*>)"#,
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref()
    {
        clean = rx.replace_all(&clean, "").into_owned();
    }

    let rx_href = RX_HREF_ATTR
        .get_or_init(|| {
            RegexBuilder::new(
                r#"(?P<prefix>\s+(?:xlink:href|href|src|formaction|action)\s*=\s*)(?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)'|(?P<uq>[^\s>]+))"#,
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref();

    if let Some(rx_img) = RX_IMAGE_TAG
        .get_or_init(|| {
            RegexBuilder::new(
                r"<(?:[a-z0-9_-]+:)?image\b[^>]*(?:/>|>[\s\S]*?</(?:[a-z0-9_-]+:)?image\s*>)",
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref()
    {
        clean = rx_img
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let tag = caps.get(0).map_or("", |m| m.as_str());
                let Some(hrx) = rx_href else {
                    return String::new();
                };
                for hcap in hrx.captures_iter(tag) {
                    let val = hcap
                        .name("dq")
                        .or_else(|| hcap.name("sq"))
                        .or_else(|| hcap.name("uq"))
                        .map_or("", |m| m.as_str());
                    if !is_safe_svg_ref(val) {
                        return String::new();
                    }
                }
                tag.to_string()
            })
            .into_owned();
    }

    if let Some(rx_use) = RX_USE_TAG
        .get_or_init(|| {
            RegexBuilder::new(
                r"<(?:[a-z0-9_-]+:)?use\b[^>]*(?:/>|>[\s\S]*?</(?:[a-z0-9_-]+:)?use\s*>)",
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref()
    {
        clean = rx_use
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let tag = caps.get(0).map_or("", |m| m.as_str());
                let Some(hrx) = rx_href else {
                    return String::new();
                };
                for hcap in hrx.captures_iter(tag) {
                    let val = hcap
                        .name("dq")
                        .or_else(|| hcap.name("sq"))
                        .or_else(|| hcap.name("uq"))
                        .map_or("", |m| m.as_str())
                        .trim();
                    if !val.is_empty() && !val.starts_with('#') {
                        return String::new();
                    }
                }
                tag.to_string()
            })
            .into_owned();
    }

    if let Some(rx_ev) = RX_EVENT_ATTR
        .get_or_init(|| {
            RegexBuilder::new(r#"\s+on[a-z0-9_-]*\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)"#)
                .case_insensitive(true)
                .build()
                .ok()
        })
        .as_ref()
    {
        clean = rx_ev.replace_all(&clean, "").into_owned();
    }

    if let Some(hrx) = rx_href {
        clean = hrx
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let val = caps
                    .name("dq")
                    .or_else(|| caps.name("sq"))
                    .or_else(|| caps.name("uq"))
                    .map_or("", |m| m.as_str());
                if is_safe_svg_ref(val) {
                    caps.get(0).map_or("", |m| m.as_str()).to_string()
                } else {
                    String::new()
                }
            })
            .into_owned();
    }

    if let Some(rx_url) = RX_CSS_URL
        .get_or_init(|| {
            RegexBuilder::new(r#"url\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*\)"#)
                .case_insensitive(true)
                .build()
                .ok()
        })
        .as_ref()
    {
        clean = rx_url
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let target = caps
                    .get(1)
                    .or_else(|| caps.get(2))
                    .or_else(|| caps.get(3))
                    .map_or("", |m| m.as_str())
                    .trim();
                if is_safe_svg_ref(target) {
                    caps.get(0).map_or("", |m| m.as_str()).to_string()
                } else {
                    "none".to_string()
                }
            })
            .into_owned();
    }

    if !clean.to_ascii_lowercase().contains("<svg") {
        return Err("SVG content was invalid after security sanitization.".to_string());
    }
    Ok(clean.into_bytes())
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
}
