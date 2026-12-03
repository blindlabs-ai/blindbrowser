//! Declarative WHATWG/W3C WebIDL interface inheritance DAG (~140 interfaces).
//! Materialized lazily at runtime so RegVm startup preserves zero heap allocation.

pub(crate) const WEBIDL_DAG: &[(&str, Option<&str>)] = &[
    // Core DOM, Nodes, Documents, Elements, CharacterData
    ("EventTarget", None),
    ("Node", Some("EventTarget")),
    ("Document", Some("Node")),
    ("HTMLDocument", Some("Document")),
    ("XMLDocument", Some("Document")),
    ("DocumentType", Some("Node")),
    ("DocumentFragment", Some("Node")),
    ("ShadowRoot", Some("DocumentFragment")),
    ("Element", Some("Node")),
    ("HTMLElement", Some("Element")),
    ("ElementInternals", None),
    ("SVGElement", Some("Element")),
    ("MathMLElement", Some("Element")),
    ("CharacterData", Some("Node")),
    ("Text", Some("CharacterData")),
    ("Comment", Some("CharacterData")),
    ("CDATASection", Some("Text")),
    ("ProcessingInstruction", Some("CharacterData")),
    ("Attr", Some("Node")),
    // HTML*Element hierarchy
    ("HTMLDivElement", Some("HTMLElement")),
    ("HTMLSpanElement", Some("HTMLElement")),
    ("HTMLAnchorElement", Some("HTMLElement")),
    ("HTMLAreaElement", Some("HTMLElement")),
    ("HTMLImageElement", Some("HTMLElement")),
    ("HTMLInputElement", Some("HTMLElement")),
    ("HTMLButtonElement", Some("HTMLElement")),
    ("HTMLFormElement", Some("HTMLElement")),
    ("HTMLScriptElement", Some("HTMLElement")),
    ("HTMLStyleElement", Some("HTMLElement")),
    ("HTMLLinkElement", Some("HTMLElement")),
    ("HTMLMetaElement", Some("HTMLElement")),
    ("HTMLTemplateElement", Some("HTMLElement")),
    ("HTMLSlotElement", Some("HTMLElement")),
    ("HTMLMediaElement", Some("HTMLElement")),
    ("HTMLVideoElement", Some("HTMLMediaElement")),
    ("HTMLAudioElement", Some("HTMLMediaElement")),
    ("HTMLCanvasElement", Some("HTMLElement")),
    ("HTMLIFrameElement", Some("HTMLElement")),
    ("HTMLSelectElement", Some("HTMLElement")),
    ("HTMLOptionElement", Some("HTMLElement")),
    ("HTMLTextAreaElement", Some("HTMLElement")),
    ("HTMLLabelElement", Some("HTMLElement")),
    ("HTMLTableElement", Some("HTMLElement")),
    ("HTMLTableRowElement", Some("HTMLElement")),
    ("HTMLTableCellElement", Some("HTMLElement")),
    ("HTMLUListElement", Some("HTMLElement")),
    ("HTMLOListElement", Some("HTMLElement")),
    ("HTMLLIElement", Some("HTMLElement")),
    ("HTMLHeadingElement", Some("HTMLElement")),
    ("HTMLParagraphElement", Some("HTMLElement")),
    ("HTMLPreElement", Some("HTMLElement")),
    ("HTMLBodyElement", Some("HTMLElement")),
    ("HTMLHeadElement", Some("HTMLElement")),
    ("HTMLHtmlElement", Some("HTMLElement")),
    ("HTMLUnknownElement", Some("HTMLElement")),
    ("HTMLDialogElement", Some("HTMLElement")),
    ("HTMLDetailsElement", Some("HTMLElement")),
    ("HTMLProgressElement", Some("HTMLElement")),
    ("HTMLMeterElement", Some("HTMLElement")),
    ("HTMLSourceElement", Some("HTMLElement")),
    ("HTMLTrackElement", Some("HTMLElement")),
    // DOM & UI Events hierarchy
    ("Event", None),
    ("CustomEvent", Some("Event")),
    ("UIEvent", Some("Event")),
    ("MouseEvent", Some("UIEvent")),
    ("PointerEvent", Some("MouseEvent")),
    ("KeyboardEvent", Some("UIEvent")),
    ("FocusEvent", Some("UIEvent")),
    ("InputEvent", Some("UIEvent")),
    ("WheelEvent", Some("MouseEvent")),
    ("TouchEvent", Some("UIEvent")),
    ("TransitionEvent", Some("Event")),
    ("AnimationEvent", Some("Event")),
    ("HashChangeEvent", Some("Event")),
    ("PopStateEvent", Some("Event")),
    ("MessageEvent", Some("Event")),
    ("ErrorEvent", Some("Event")),
    ("PromiseRejectionEvent", Some("Event")),
    ("ProgressEvent", Some("Event")),
    ("ClipboardEvent", Some("Event")),
    ("CloseEvent", Some("Event")),
    ("StorageEvent", Some("Event")),
    // Controllers, Messaging, Performance, Observers, Parsing, Collections
    ("AbortController", None),
    ("AbortSignal", Some("EventTarget")),
    ("MessageChannel", None),
    ("MessagePort", Some("EventTarget")),
    ("Performance", Some("EventTarget")),
    ("PerformanceObserver", None),
    ("PerformanceEntry", None),
    ("MutationObserver", None),
    ("MutationRecord", None),
    ("IntersectionObserver", None),
    ("IntersectionObserverEntry", None),
    ("ResizeObserver", None),
    ("ResizeObserverEntry", None),
    ("CustomElementRegistry", None),
    ("DOMParser", None),
    ("XMLSerializer", None),
    ("DOMException", None),
    ("Range", None),
    ("Selection", None),
    ("NodeIterator", None),
    ("TreeWalker", None),
    ("NodeFilter", None),
    ("NodeList", None),
    ("HTMLCollection", None),
    ("NamedNodeMap", None),
    ("DOMTokenList", None),
    ("DOMStringMap", None),
    // Files, Fetch, Streams, Encoding, Crypto, Media, CSS, Geometry
    ("Blob", None),
    ("File", Some("Blob")),
    ("FileReader", Some("EventTarget")),
    ("FormData", None),
    ("Headers", None),
    ("Request", None),
    ("Response", None),
    ("ReadableStream", None),
    ("ReadableStreamDefaultController", None),
    ("ReadableStreamDefaultReader", None),
    ("TextEncoder", None),
    ("TextDecoder", None),
    ("Crypto", None),
    ("SubtleCrypto", None),
    ("MediaSource", Some("EventTarget")),
    ("SourceBuffer", Some("EventTarget")),
    ("CSS", None),
    ("CSSStyleSheet", None),
    ("CSSRule", None),
    ("CSSStyleRule", Some("CSSRule")),
    ("CSSStyleDeclaration", None),
    ("FontFaceSet", Some("EventTarget")),
    ("DOMMatrixReadOnly", None),
    ("DOMMatrix", Some("DOMMatrixReadOnly")),
    ("DOMRectReadOnly", None),
    ("DOMRect", Some("DOMRectReadOnly")),
    ("CanvasRenderingContext2D", None),
    // BOM, Trusted Types, URLs, Binary Views, Collections, Intl
    ("Window", Some("EventTarget")),
    ("Screen", None),
    ("Navigator", None),
    ("Location", None),
    ("History", None),
    ("Storage", None),
    ("XMLHttpRequestEventTarget", Some("EventTarget")),
    ("XMLHttpRequest", Some("XMLHttpRequestEventTarget")),
    ("MediaQueryList", Some("EventTarget")),
    ("Animation", Some("EventTarget")),
    ("TrustedHTML", None),
    ("TrustedScript", None),
    ("TrustedScriptURL", None),
    ("TrustedTypePolicy", None),
    ("TrustedTypePolicyFactory", None),
    ("URL", None),
    ("URLSearchParams", None),
    ("ArrayBuffer", None),
    ("DataView", None),
    ("Int8Array", None),
    ("Uint8ClampedArray", None),
    ("Int16Array", None),
    ("Uint16Array", None),
    ("Int32Array", None),
    ("Uint32Array", None),
    ("Float32Array", None),
    ("Float64Array", None),
    ("BigInt64Array", None),
    ("BigUint64Array", None),
    ("WeakMap", None),
    ("WeakRef", None),
    ("WeakSet", None),
    ("Date", None),
    ("Intl", None),
];

pub(crate) fn dag_parent(name: &str) -> Option<&'static str> {
    for &(iface, parent) in WEBIDL_DAG {
        if iface == name {
            return parent;
        }
    }
    None
}

pub(crate) fn dag_inherits(child: &str, ancestor: &str) -> bool {
    let mut cur = Some(child);
    let mut found = false;
    for _ in 0..16 {
        if let Some(name) = cur {
            if name == ancestor {
                found = true;
            }
            cur = dag_parent(name);
        }
    }
    found
}

#[cfg(test)]
pub(crate) fn dag_is_acyclic() -> bool {
    for &(iface, _) in WEBIDL_DAG {
        let mut cur = Some(iface);
        let mut terminated = false;
        for _ in 0..16 {
            let Some(name) = cur else {
                terminated = true;
                break;
            };
            let parent = dag_parent(name);
            if let Some(p) = parent {
                if !WEBIDL_DAG.iter().any(|&(k, _)| k == p) {
                    return false;
                }
            }
            cur = parent;
        }
        if !terminated {
            return false;
        }
    }
    true
}

macro_rules! mixin_tokens {
    (EventTargetMethods, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!([$($acc)* "addEventListener", "removeEventListener", "dispatchEvent",], $($rest)*);
    };
    (ParentNodeMethods, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!(
            [$($acc)* "querySelector", "querySelectorAll", "prepend", "append", "replaceChildren",],
            $($rest)*
        );
    };
    (ChildNodeMethods, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!([$($acc)* "before", "after", "replaceWith", "remove",], $($rest)*);
    };
    (DocOrShadowMethods, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!(
            [$($acc)* "elementFromPoint", "elementsFromPoint", "getSelection", "getAnimations",],
            $($rest)*
        );
    };
    (UrlUtilsMethods, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!([$($acc)* "toString",], $($rest)*);
    };
    (ParentNodeAccessors, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!(
            [
                $($acc)*
                ("children", false),
                ("firstElementChild", false),
                ("lastElementChild", false),
                ("childElementCount", false),
            ],
            $($rest)*
        );
    };
    (NonDocTypeChildAccessors, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!(
            [$($acc)* ("previousElementSibling", false), ("nextElementSibling", false),],
            $($rest)*
        );
    };
    (DocOrShadowAccessors, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!(
            [
                $($acc)*
                ("activeElement", false),
                ("styleSheets", false),
                ("adoptedStyleSheets", true),
                ("fullscreenElement", false),
                ("pointerLockElement", false),
            ],
            $($rest)*
        );
    };
    (UrlUtilsAccessors, $cb:ident, [$($acc:tt)*], $($rest:tt)*) => {
        $cb!(
            [
                $($acc)*
                ("href", true),
                ("origin", false),
                ("protocol", true),
                ("username", true),
                ("password", true),
                ("host", true),
                ("hostname", true),
                ("port", true),
                ("pathname", true),
                ("search", true),
                ("hash", true),
            ],
            $($rest)*
        );
    };
}

macro_rules! webidl_join {
    ([$($acc:tt)*], $name:ident, $ty:ty;) => {
        pub const $name: &[$ty] = &[ $($acc)* ];
    };
    ([$($acc:tt)*], $name:ident, $ty:ty; @mixin $m:ident $(, $($rest:tt)*)?) => {
        mixin_tokens!($m, webidl_join, [$($acc)*], $name, $ty; $($($rest)*)?);
    };
    ([$($acc:tt)*], $name:ident, $ty:ty; $item:expr $(, $($rest:tt)*)?) => {
        webidl_join!([$($acc)* $item,], $name, $ty; $($($rest)*)?);
    };
}

macro_rules! webidl_table_def {
    ($name:ident : $ty:ty = $($body:tt)*) => {
        webidl_join!([], $name, $ty; $($body)*);
    };
}

webidl_table_def!(MIXIN_EVENT_TARGET: &str = @mixin EventTargetMethods);
webidl_table_def!(MIXIN_PARENT_NODE: &str = @mixin ParentNodeMethods);
webidl_table_def!(MIXIN_CHILD_NODE: &str = @mixin ChildNodeMethods);
webidl_table_def!(
    MIXIN_NON_DOCUMENT_TYPE_CHILD_NODE: (&str, bool) = @mixin NonDocTypeChildAccessors
);
webidl_table_def!(MIXIN_DOCUMENT_OR_SHADOW_ROOT: &str = @mixin DocOrShadowMethods);
webidl_table_def!(
    MIXIN_DOC_OR_SHADOW_ACCESSORS: (&str, bool) = @mixin DocOrShadowAccessors
);
webidl_table_def!(MIXIN_URL_UTILS: &str = @mixin UrlUtilsMethods);
webidl_table_def!(MIXIN_URL_UTILS_ACCESSORS: (&str, bool) = @mixin UrlUtilsAccessors);
webidl_table_def!(
    MIXIN_PARENT_NODE_ACCESSORS: (&str, bool) = @mixin ParentNodeAccessors
);

webidl_table_def!(
    METHODS_ELEMENT_FULL: &str =
        @mixin ParentNodeMethods,
        @mixin ChildNodeMethods,
        "getAttribute",
        "setAttribute",
        "hasAttribute",
        "removeAttribute",
        "toggleAttribute",
        "getAttributeNames",
        "hasAttributes",
        "matches",
        "closest",
        "getElementsByTagName",
        "getElementsByClassName",
        "insertAdjacentHTML",
        "insertAdjacentElement",
        "insertAdjacentText",
        "compareDocumentPosition",
        "scrollIntoView",
        "scrollTo",
        "scroll",
        "getBoundingClientRect",
        "getClientRects",
        "setText",
        "getText",
        "setValue",
        "getValue",
        "setStyle",
        "animate",
        "attachShadow"
);

webidl_table_def!(
    METHODS_DOCUMENT_FULL: &str =
        @mixin ParentNodeMethods,
        @mixin DocOrShadowMethods,
        "getElementById",
        "getElementsByTagName",
        "getElementsByClassName",
        "getElementsByName",
        "createElement",
        "createElementNS",
        "createTextNode",
        "createDocumentFragment",
        "createComment",
        "createTreeWalker",
        "createRange",
        "createEvent",
        "hasFocus",
        "write",
        "writeln",
        "importNode",
        "adoptNode"
);

webidl_table_def!(
    METHODS_DOC_FRAGMENT: &str = @mixin ParentNodeMethods, "getElementById"
);

webidl_table_def!(
    METHODS_SHADOW_ROOT_FULL: &str =
        @mixin DocOrShadowMethods,
        "getElementById",
        "querySelector",
        "querySelectorAll"
);

webidl_table_def!(METHODS_DOCUMENT_TYPE: &str = @mixin ChildNodeMethods);

webidl_table_def!(
    METHODS_CHARACTER_DATA_FULL: &str =
        @mixin ChildNodeMethods,
        "appendData",
        "deleteData",
        "insertData",
        "replaceData",
        "substringData"
);

webidl_table_def!(METHODS_URL_UTILS: &str = @mixin UrlUtilsMethods);

const NODE_ACCESSORS: &[(&str, bool)] = &[
    ("nodeType", false),
    ("nodeName", false),
    ("isConnected", false),
    ("ownerDocument", false),
    ("parentNode", false),
    ("parentElement", false),
    ("childNodes", false),
    ("firstChild", false),
    ("lastChild", false),
    ("previousSibling", false),
    ("nextSibling", false),
    ("nodeValue", true),
    ("textContent", true),
];

webidl_table_def!(
    ELEMENT_ACCESSORS: (&str, bool) =
        @mixin ParentNodeAccessors,
        @mixin NonDocTypeChildAccessors,
        ("tagName", false),
        ("localName", false),
        ("namespaceURI", false),
        ("attributes", false),
        ("classList", false),
        ("shadowRoot", false),
        ("id", true),
        ("className", true),
        ("innerHTML", true),
        ("outerHTML", true),
        ("slot", true)
);

const HTML_ELEMENT_ACCESSORS: &[(&str, bool)] = &[
    ("style", false),
    ("dataset", false),
    ("offsetWidth", false),
    ("offsetHeight", false),
    ("offsetLeft", false),
    ("offsetTop", false),
    ("clientWidth", false),
    ("clientHeight", false),
    ("scrollWidth", false),
    ("scrollHeight", false),
    ("title", true),
    ("hidden", true),
    ("tabIndex", true),
    ("innerText", true),
];

webidl_table_def!(
    CHARACTER_DATA_ACCESSORS: (&str, bool) =
        @mixin NonDocTypeChildAccessors,
        ("length", false),
        ("data", true)
);

const HTML_TEMPLATE_ACCESSORS: &[(&str, bool)] = &[("content", false)];

webidl_table_def!(
    DOCUMENT_ACCESSORS: (&str, bool) =
        @mixin ParentNodeAccessors,
        @mixin DocOrShadowAccessors,
        ("documentElement", false),
        ("head", false),
        ("body", false),
        ("URL", false),
        ("documentURI", false),
        ("readyState", false),
        ("title", true),
        ("cookie", true)
);

webidl_table_def!(
    SHADOW_ROOT_ACCESSORS: (&str, bool) =
        @mixin DocOrShadowAccessors,
        ("host", false),
        ("mode", false),
        ("delegatesFocus", false),
        ("slotAssignment", false)
);

webidl_table_def!(
    URL_OBJ_ACCESSORS: (&str, bool) = @mixin UrlUtilsAccessors, ("searchParams", false)
);

pub(crate) const DOM_IFACE_ACCESSORS: &[(&str, &[(&str, bool)])] = &[
    ("Node", NODE_ACCESSORS),
    ("Element", ELEMENT_ACCESSORS),
    ("HTMLElement", HTML_ELEMENT_ACCESSORS),
    ("HTMLAnchorElement", MIXIN_URL_UTILS_ACCESSORS),
    ("HTMLAreaElement", MIXIN_URL_UTILS_ACCESSORS),
    ("CharacterData", CHARACTER_DATA_ACCESSORS),
    ("HTMLTemplateElement", HTML_TEMPLATE_ACCESSORS),
    ("Document", DOCUMENT_ACCESSORS),
    ("DocumentFragment", MIXIN_PARENT_NODE_ACCESSORS),
    ("ShadowRoot", SHADOW_ROOT_ACCESSORS),
    ("URL", URL_OBJ_ACCESSORS),
];

