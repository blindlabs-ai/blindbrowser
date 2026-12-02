//! Omnibox normalization, origin isolation, history stack, SameSite cookies, and origin storage.

use std::collections::BTreeMap;

const OPAQUE_ORIGIN: &str = "opaque://null";

pub fn normalize_omnibox_url(input: &str) -> String {
    let raw = input.trim();
    if raw.is_empty() {
        return "about:blank".to_string();
    }
    let low = raw.to_ascii_lowercase();
    if low.starts_with("javascript:")
        || low.starts_with("vbscript:")
        || low.starts_with("data:text/html")
    {
        return "about:blank".to_string();
    }
    if low.starts_with("https://")
        || low.starts_with("http://")
        || low.starts_with("about:")
        || low.starts_with("blind://")
    {
        return raw.to_string();
    }
    if !raw.contains(' ') && raw.contains('.') {
        format!("https://{raw}")
    } else if let Ok(tpl) = std::env::var("BLINDBROWSER_SEARCH_URL_TEMPLATE") {
        let tpl = tpl.trim();
        if tpl.is_empty() {
            "about:blank".to_string()
        } else {
            let encoded = encode_search_query(raw);
            if tpl.contains("{query}") {
                tpl.replace("{query}", &encoded)
            } else {
                format!("{tpl}{encoded}")
            }
        }
    } else {
        "about:blank".to_string()
    }
}

fn encode_search_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn extract_origin(url: &str) -> String {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return OPAQUE_ORIGIN.to_string();
    };
    let host = rest.split('/').next().unwrap_or("").trim().to_ascii_lowercase();
    if host.is_empty() {
        OPAQUE_ORIGIN.to_string()
    } else {
        format!("{}://{host}", scheme.to_ascii_lowercase())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryStack {
    entries: Vec<String>,
    index: usize,
}

impl HistoryStack {
    pub fn new(initial: &str) -> Self {
        Self { entries: vec![initial.to_string()], index: 0 }
    }
    pub fn current(&self) -> Option<&str> {
        self.entries.get(self.index).map(String::as_str)
    }
    pub fn entries(&self) -> &[String] { &self.entries }
    pub fn can_go_back(&self) -> bool { self.index > 0 }
    pub fn can_go_forward(&self) -> bool {
        self.index.saturating_add(1) < self.entries.len()
    }
    pub fn navigate(&mut self, url: &str) {
        if self.current() == Some(url) {
            return;
        }
        self.entries.truncate(self.index.saturating_add(1));
        self.entries.push(url.to_string());
        self.index = self.entries.len().saturating_sub(1);
    }
    pub fn back(&mut self) -> Option<&str> {
        if !self.can_go_back() {
            return None;
        }
        self.index = self.index.saturating_sub(1);
        self.current()
    }
    pub fn forward(&mut self) -> Option<&str> {
        if !self.can_go_forward() {
            return None;
        }
        self.index = self.index.saturating_add(1);
        self.current()
    }
    pub fn reload(&self) -> Option<&str> { self.current() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub origin: String,
    pub same_site_strict: bool,
    pub http_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    pub fn set_cookie(
        &mut self,
        origin: &str,
        name: &str,
        value: &str,
        same_site_strict: bool,
        http_only: bool,
    ) {
        let norm = extract_origin(origin);
        if norm == OPAQUE_ORIGIN || name.trim().is_empty() {
            return;
        }
        if let Some(c) = self.cookies.iter_mut().find(|c| c.origin == norm && c.name == name) {
            c.value = value.to_string();
            c.same_site_strict = same_site_strict;
            c.http_only = http_only;
        } else {
            self.cookies.push(Cookie {
                name: name.to_string(),
                value: value.to_string(),
                origin: norm,
                same_site_strict,
                http_only,
            });
        }
    }

    fn get_cookies_for_context(
        &self,
        initiator_origin: &str,
        target_origin: &str,
        include_httponly: bool,
    ) -> Vec<(String, String)> {
        let (init_o, tgt_o) = (extract_origin(initiator_origin), extract_origin(target_origin));
        if tgt_o == OPAQUE_ORIGIN {
            return Vec::new();
        }
        let same = init_o == tgt_o;
        if !include_httponly && !same {
            return Vec::new();
        }
        self.cookies
            .iter()
            .filter(|c| {
                c.origin == tgt_o
                    && (include_httponly || !c.http_only)
                    && (!c.same_site_strict || same)
            })
            .map(|c| (c.name.clone(), c.value.clone()))
            .collect()
    }

    pub fn get_for_script(&self, tab_origin: &str, target_origin: &str) -> Vec<(String, String)> {
        self.get_cookies_for_context(tab_origin, target_origin, false)
    }

    pub fn get_for_request(
        &self,
        initiator_origin: &str,
        target_origin: &str,
    ) -> Vec<(String, String)> {
        self.get_cookies_for_context(initiator_origin, target_origin, true)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginStorage {
    entries: BTreeMap<(Option<u32>, String), BTreeMap<String, String>>,
}

impl OriginStorage {
    fn set_area(&mut self, scope: Option<u32>, origin: &str, k: &str, v: &str) -> bool {
        let o = extract_origin(origin);
        if o == OPAQUE_ORIGIN {
            return false;
        }
        self.entries.entry((scope, o)).or_default().insert(k.to_string(), v.to_string());
        true
    }

    fn get_area(&self, scope: Option<u32>, origin: &str, k: &str) -> Option<&str> {
        let o = extract_origin(origin);
        (o != OPAQUE_ORIGIN)
            .then(|| self.entries.get(&(scope, o)).and_then(|m| m.get(k)).map(String::as_str))
            .flatten()
    }

    pub fn set_local(&mut self, origin: &str, k: &str, v: &str) -> bool {
        self.set_area(None, origin, k, v)
    }
    pub fn get_local(&self, origin: &str, k: &str) -> Option<&str> {
        self.get_area(None, origin, k)
    }
    pub fn set_session(&mut self, tab_id: u32, origin: &str, k: &str, v: &str) -> bool {
        self.set_area(Some(tab_id), origin, k, v)
    }
    pub fn get_session(&self, tab_id: u32, origin: &str, k: &str) -> Option<&str> {
        self.get_area(Some(tab_id), origin, k)
    }
    pub fn clear_tab_session(&mut self, tab_id: u32) {
        self.entries.retain(|(scope, _), _| *scope != Some(tab_id));
    }
}
