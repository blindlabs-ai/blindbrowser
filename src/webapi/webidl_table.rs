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
    ("WritableStream", None),
    ("TransformStream", None),
    ("CompressionStream", None),
    ("DecompressionStream", None),
    ("TextEncoder", None),
    ("TextDecoder", None),
    ("TextEncoderStream", None),
    ("TextDecoderStream", None),
    ("Crypto", None),
    ("SubtleCrypto", None),
    ("MediaSource", Some("EventTarget")),
    ("SourceBuffer", Some("EventTarget")),
    ("CSS", None),
    ("CSSStyleSheet", None),
    ("CSSRule", None),
    ("CSSStyleRule", Some("CSSRule")),
    ("CSSStyleDeclaration", None),
    ("FontFace", None),
    ("FontFaceSet", Some("EventTarget")),
    ("DOMMatrixReadOnly", None),
    ("DOMMatrix", Some("DOMMatrixReadOnly")),
    ("DOMRectReadOnly", None),
    ("DOMRect", Some("DOMRectReadOnly")),
    ("OffscreenCanvas", Some("EventTarget")),
    ("CanvasRenderingContext2D", None),
    // BOM, Trusted Types, URLs, Binary Views, Collections, Intl
    ("Window", Some("EventTarget")),
    ("Screen", None),
    ("Navigator", None),
    ("Location", None),
    ("History", None),
    ("Storage", None),
    ("WebSocket", Some("EventTarget")),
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

