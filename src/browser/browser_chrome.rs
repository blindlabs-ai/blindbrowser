//! BrowserWorkspace multi-tab manager with V2 HTML5/CSS3 layout, origin storage, and history.

pub use crate::browser_events::{
    build_event_path, dispatch_dom_event, Bookmark, CowDiffEntry, DevToolsInspector,
    DomEventDispatch, EventPhase, EventStep, NetworkLogEntry, StyleBoxMetrics,
};
pub use crate::browser_storage::{
    extract_origin, normalize_omnibox_url, Cookie, CookieJar, HistoryStack, OriginStorage,
};

use crate::agent_dom::{BrowserError, BrowserTab, PageLoadReport};
use crate::css_cascade::{MediaEnv, StyleV2};
use crate::css_grid_table::{compute_box_styles, layout_document_v2};
use crate::css_layout::LayoutScene;
use crate::html5_tree::parse_html5;
use crate::html_dom::Document;
use crate::zero_js_dom::JsPolicy;

#[derive(Clone, Debug)]
pub struct TabEntry {
    pub id: u32,
    pub title: String,
    pub tab: BrowserTab,
    pub doc_v2: Document,
    pub history: HistoryStack,
    pub layout_v2: LayoutScene,
    pub styles_v2: Vec<StyleV2>,
}

#[derive(Clone, Debug)]
pub struct BrowserWorkspace {
    viewport_w: u32,
    viewport_h: u32,
    next_tab_id: u32,
    active_tab: Option<u32>,
    tabs: Vec<TabEntry>,
    bookmarks: Vec<Bookmark>,
    storage: OriginStorage,
    cookies: CookieJar,
    network_log: Vec<NetworkLogEntry>,
}

impl BrowserWorkspace {
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        Self {
            viewport_w, viewport_h, next_tab_id: 1, active_tab: None,
            tabs: Vec::new(), bookmarks: Vec::new(), storage: OriginStorage::default(),
            cookies: CookieJar::default(), network_log: Vec::new(),
        }
    }

    pub fn open_tab(&mut self, raw_url: &str) -> u32 {
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        let url = normalize_omnibox_url(raw_url);
        let doc_v2 = Document::empty();
        let env = MediaEnv::new(self.viewport_w, self.viewport_h);
        let layout_v2 = layout_document_v2(&doc_v2, "", &env);
        self.tabs.push(TabEntry {
            id, title: url.clone(), tab: BrowserTab::new(self.viewport_w, self.viewport_h),
            doc_v2, history: HistoryStack::new(&url), layout_v2, styles_v2: Vec::new(),
        });
        self.active_tab = Some(id);
        id
    }

    pub fn close_tab(&mut self, tab_id: u32) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else { return false };
        self.tabs.remove(pos);
        self.storage.clear_tab_session(tab_id);
        if self.active_tab == Some(tab_id) {
            self.active_tab = self.tabs.last().map(|t| t.id);
        }
        true
    }

    pub fn activate_tab(&mut self, tab_id: u32) -> bool {
        if self.tab_ref(tab_id).is_none() {
            return false;
        }
        self.active_tab = Some(tab_id);
        true
    }
    pub fn active_tab_id(&self) -> Option<u32> { self.active_tab }
    pub fn tabs(&self) -> &[TabEntry] { &self.tabs }
    pub fn active_tab(&self) -> Option<&TabEntry> {
        self.tab_ref(self.active_tab?)
    }
    pub fn active_tab_mut(&mut self) -> Option<&mut TabEntry> {
        let id = self.active_tab?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    pub fn bookmarks(&self) -> &[Bookmark] { &self.bookmarks }
    pub fn add_bookmark(&mut self, title: &str, url: &str) {
        self.bookmarks.push(Bookmark { title: title.to_string(), url: normalize_omnibox_url(url) });
    }
    pub fn cookies(&self) -> &CookieJar { &self.cookies }
    pub fn cookies_mut(&mut self) -> &mut CookieJar { &mut self.cookies }
    pub fn network_log(&self) -> &[NetworkLogEntry] { &self.network_log }

    pub fn navigate_active(
        &mut self,
        raw_input: &str,
        html: &str,
        css: &str,
        policy: JsPolicy,
    ) -> Result<PageLoadReport, BrowserError> {
        let url = normalize_omnibox_url(raw_input);
        let env = MediaEnv::new(self.viewport_w, self.viewport_h);
        let tab_id = match self.active_tab { Some(id) => id, None => self.open_tab(&url) };
        let Some(entry) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return Err(BrowserError::UnknownAction(tab_id));
        };
        entry.history.navigate(&url);
        let report = entry.tab.load_page(&url, html, css, policy)?;
        entry.doc_v2 = parse_html5(html);
        entry.styles_v2 = compute_box_styles(&entry.doc_v2, css, &env);
        entry.layout_v2 = layout_document_v2(&entry.doc_v2, css, &env);
        entry.title = url.clone();
        self.network_log.push(NetworkLogEntry {
            tab_id, method: "GET".to_string(), url, status: 200, blocked: false,
        });
        Ok(report)
    }

    pub fn local_storage_set(&mut self, tab_id: u32, k: &str, v: &str) -> bool {
        self.tab_url(tab_id).is_some_and(|u| self.storage.set_local(&u, k, v))
    }
    pub fn local_storage_get(&self, tab_id: u32, k: &str) -> Option<&str> {
        self.tab_url(tab_id).and_then(|u| self.storage.get_local(&u, k))
    }
    pub fn session_storage_set(&mut self, tab_id: u32, k: &str, v: &str) -> bool {
        self.tab_url(tab_id).is_some_and(|u| self.storage.set_session(tab_id, &u, k, v))
    }
    pub fn session_storage_get(&self, tab_id: u32, k: &str) -> Option<&str> {
        self.tab_url(tab_id).and_then(|u| self.storage.get_session(tab_id, &u, k))
    }
    fn tab_ref(&self, tab_id: u32) -> Option<&TabEntry> {
        self.tabs.iter().find(|t| t.id == tab_id)
    }

    fn tab_url(&self, tab_id: u32) -> Option<String> {
        self.tab_ref(tab_id).and_then(|t| t.history.current()).map(str::to_string)
    }
}
