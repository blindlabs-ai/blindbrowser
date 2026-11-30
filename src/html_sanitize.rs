//! Strict fail-closed HTML tag/attribute/URL sanitizer and attribute lexer.

pub(crate) fn is_blocked_tag(tag: &str) -> bool {
    matches!(tag, "iframe" | "object" | "embed" | "applet" | "base")
}

pub(crate) fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "input" | "br" | "hr" | "img" | "meta" | "link" | "area" | "col" | "source" | "wbr"
    )
}

pub(crate) fn is_zerojs_script_type(ty: &str) -> bool {
    let essence = ty
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        essence.as_str(),
        "" | "text/zerojs"
            | "application/ecmascript"
            | "application/javascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript"
    )
}

pub(crate) fn is_zerojs_script_language(lang: &str) -> bool {
    let low = lang.trim().to_ascii_lowercase();
    matches!(
        low.as_str(),
        "" | "zerojs"
            | "javascript"
            | "javascript1.0"
            | "javascript1.1"
            | "javascript1.2"
            | "javascript1.3"
            | "javascript1.4"
            | "javascript1.5"
            | "javascript1.6"
            | "javascript1.7"
            | "ecmascript"
            | "jscript"
            | "livescript"
    )
}

pub(crate) fn is_allowed_script_attrs(attrs: &[(String, String)]) -> bool {
    if let Some((_, raw_ty)) = attrs.iter().find(|(k, _)| k == "type") {
        let decoded = crate::html5_entities::decode_html_entities(raw_ty);
        if !decoded.trim().is_empty() {
            return is_zerojs_script_type(&decoded);
        }
    }
    if let Some((_, raw_lang)) = attrs.iter().find(|(k, _)| k == "language") {
        let decoded = crate::html5_entities::decode_html_entities(raw_lang);
        return is_zerojs_script_language(&decoded);
    }
    true
}

pub(crate) fn parse_html_comment(html: &str, start: usize) -> (&str, usize) {
    let body_start = start.saturating_add(4);
    let Some(rest) = html.get(body_start..) else {
        return ("", html.len());
    };
    if rest.starts_with('>') {
        return ("", body_start.saturating_add(1));
    }
    if rest.starts_with("->") {
        return ("", body_start.saturating_add(2));
    }
    match rest.find("-->") {
        Some(off) => (
            rest.get(..off).unwrap_or(""),
            body_start.saturating_add(off).saturating_add(3),
        ),
        None => (rest, html.len()),
    }
}

pub(crate) fn is_blocked_attr(low: &str) -> bool {
    low.starts_with("on") || low == "srcdoc"
}

pub(crate) fn is_url_attr(low: &str) -> bool {
    matches!(low, "href" | "src" | "action" | "formaction" | "xlink:href" | "poster" | "data")
}

pub(crate) fn is_dangerous_url(value: &str) -> bool {
    let normalized: String = value
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_ascii_control())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    normalized.starts_with("javascript:")
        || normalized.starts_with("vbscript:")
        || normalized.starts_with("data:text/html")
        || normalized.starts_with("data:image/svg")
}

pub(crate) fn sanitize_inline_style(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("javascript:")
        || low.contains("vbscript:")
        || low.contains("expression(")
        || low.contains("url(")
    {
        return String::new();
    }
    raw.trim().to_string()
}

pub(crate) fn parse_attrs(input: &str) -> Vec<(String, String)> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i: usize = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes.get(i).copied().unwrap_or(0).is_ascii_whitespace() {
            i = i.saturating_add(1);
        }
        let k_start = i;
        while i < bytes.len() {
            let b = bytes.get(i).copied().unwrap_or(0);
            if b.is_ascii_whitespace() || b == b'=' {
                break;
            }
            i = i.saturating_add(1);
        }
        let key = input.get(k_start..i).unwrap_or("").trim().to_ascii_lowercase();
        if key.is_empty() {
            i = i.saturating_add(1);
            continue;
        }
        while i < bytes.len() && bytes.get(i).copied().unwrap_or(0).is_ascii_whitespace() {
            i = i.saturating_add(1);
        }
        if bytes.get(i).copied() != Some(b'=') {
            out.push((key, String::new()));
            continue;
        }
        i = i.saturating_add(1);
        while i < bytes.len() && bytes.get(i).copied().unwrap_or(0).is_ascii_whitespace() {
            i = i.saturating_add(1);
        }
        let val = if let Some(q @ (b'"' | b'\'')) = bytes.get(i).copied() {
            i = i.saturating_add(1);
            let v_start = i;
            while i < bytes.len() && bytes.get(i).copied().unwrap_or(0) != q {
                i = i.saturating_add(1);
            }
            let v = input.get(v_start..i).unwrap_or("").to_string();
            i = i.saturating_add(1);
            v
        } else {
            let v_start = i;
            while i < bytes.len() && !bytes.get(i).copied().unwrap_or(0).is_ascii_whitespace() {
                i = i.saturating_add(1);
            }
            input.get(v_start..i).unwrap_or("").to_string()
        };
        out.push((key, val));
    }
    out
}

pub(crate) fn decode_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}
