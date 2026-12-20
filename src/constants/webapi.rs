//! Shared WebIDL class tags, internal slot keys, prototype method lists,
//! and standard DOM/WebAPI property-key tables.

pub use super::vm_sentinels::{
    CLS_ELEMENT, CLS_NODE, CLS_WEBSOCKET, KEY_ASYNC_FETCH_FLAG, KEY_COOP_LOOP_FLAG, KEY_KIND,
    KEY_TA_ARR, KEY_TA_KIND, KEY_TA_LEN, KEY_TA_OFFSET, KEY_WEAK_MAP_ID, KEY_WEAK_REF_TARGET,
    KEY_WEAK_SET_ID, KEY_WS_SINK,
};

pub const CLS_LOCAL_STORAGE: &str = "\x01localStorage";
pub const CLS_SESSION_STORAGE: &str = "\x01sessionStorage";
pub const CLS_PERFORMANCE: &str = "\x01performance";
pub const CLS_URL: &str = "\x01URL";
pub const CLS_URL_SEARCH_PARAMS: &str = "\x01URLSearchParams";
pub const CLS_ABORT_CONTROLLER: &str = "\x01AbortController";
pub const CLS_ABORT_SIGNAL: &str = "\x01AbortSignal";
pub const CLS_TEXT_ENCODER: &str = "\x01TextEncoder";
pub const CLS_TEXT_DECODER: &str = "\x01TextDecoder";
pub const CLS_XHR: &str = "\x01XMLHttpRequest";
pub const CLS_DATE: &str = "\x01Date";
pub const CLS_SYS_DISPATCH: &str = "\x01SysDispatch";
pub const CLS_STORAGE: &str = "\x01Storage";
pub const CLS_HTML_MEDIA_ELEMENT: &str = "\x01HTMLMediaElement";
pub const CLS_EVENT: &str = "\x01Event";
pub const CLS_CUSTOM_EVENT: &str = "\x01CustomEvent";
pub const CLS_READABLE_STREAM: &str = "\x01ReadableStream";
pub const CLS_RS_CONTROLLER: &str = "\x01ReadableStreamDefaultController";
pub const CLS_RS_READER: &str = "\x01ReadableStreamDefaultReader";
pub const CLS_FONT_FACE_SET: &str = "\x01FontFaceSet";
pub const CLS_RESIZE_OBSERVER: &str = "\x01ResizeObserver";
pub const CLS_MUTATION_OBSERVER: &str = "\x01MutationObserver";
pub const CLS_INTERSECTION_OBSERVER: &str = "\x01IntersectionObserver";
pub const CLS_DOM_STRING_MAP: &str = "\x01DOMStringMap";
pub const CLS_CSS_STYLE_DECL: &str = "\x01CSSStyleDeclaration";
pub const CLS_HTML_SCRIPT_EL: &str = "\x01HTMLScriptElement";
pub const CLS_ARRAY_BUFFER: &str = "\x01ArrayBuffer";
pub const CLS_F32_ARR: &str = "\x01Float32Array";
pub const CLS_F64_ARR: &str = "\x01Float64Array";
pub const CLS_I32_ARR: &str = "\x01Int32Array";
pub const CLS_U32_ARR: &str = "\x01Uint32Array";
pub const CLS_I16_ARR: &str = "\x01Int16Array";
pub const CLS_U16_ARR: &str = "\x01Uint16Array";
pub const CLS_I8_ARR: &str = "\x01Int8Array";
pub const CLS_U8C_ARR: &str = "\x01Uint8ClampedArray";
pub const CLS_NODE_FILTER: &str = "\x01NodeFilter";
pub const CLS_WEAK_MAP: &str = "\x01WeakMap";
pub const CLS_WEAK_REF: &str = "\x01WeakRef";
pub const CLS_WEAK_SET: &str = "\x01WeakSet";
pub const CLS_EVENT_TARGET: &str = "\x01EventTarget";
pub const CLS_HTML_ELEMENT: &str = "\x01HTMLElement";
pub const CLS_DOCUMENT: &str = "\x01Document";
pub const CLS_HTML_DOCUMENT: &str = "\x01HTMLDocument";
pub const CLS_WINDOW: &str = "\x01Window";
pub const CLS_DOCUMENT_FRAGMENT: &str = "\x01DocumentFragment";
pub const CLS_CHARACTER_DATA: &str = "\x01CharacterData";
pub const CLS_TEXT: &str = "\x01Text";
pub const CLS_COMMENT: &str = "\x01Comment";
pub const CLS_CUSTOM_ELEMENT_REGISTRY: &str = "\x01CustomElementRegistry";
pub const CLS_CUSTOM_ELEMENTS: &str = "\x01customElements";
pub const CLS_HEADERS: &str = "\x01Headers";
pub const CLS_DOM_TOKEN_LIST: &str = "\x01DOMTokenList";
pub const CLS_NAMED_NODE_MAP: &str = "\x01NamedNodeMap";
pub const CLS_MEDIA_QUERY_LIST: &str = "\x01MediaQueryList";
pub const CLS_TEXT_ENC_STREAM: &str = "\x01TextEncoderStream";
pub const CLS_TEXT_DEC_STREAM: &str = "\x01TextDecoderStream";
pub const CLS_RESPONSE: &str = "\x01Response";
pub const CLS_REQUEST: &str = "\x01Request";
pub const CLS_HISTORY: &str = "\x01History";
pub const CLS_TRUSTED_TYPES: &str = "\x01TrustedTypePolicyFactory";
pub const CLS_TRUSTED_POLICY: &str = "\x01TrustedTypePolicy";
pub const CLS_TRUSTED_HTML: &str = "\x01TrustedHTML";
pub const CLS_TRUSTED_SCRIPT: &str = "\x01TrustedScript";
pub const CLS_TRUSTED_SCRIPT_URL: &str = "\x01TrustedScriptURL";
pub const CLS_MEDIA_SOURCE: &str = "\x01MediaSource";
pub const CLS_SOURCE_BUFFER: &str = "\x01SourceBuffer";
pub const CLS_SHADOW_ROOT: &str = "\x01ShadowRoot";
pub const CLS_CSS_STYLE_SHEET: &str = "\x01CSSStyleSheet";
pub const CLS_UI_EVENT: &str = "\x01UIEvent";
pub const CLS_MOUSE_EVENT: &str = "\x01MouseEvent";
pub const CLS_KEYBOARD_EVENT: &str = "\x01KeyboardEvent";
pub const CLS_CDATA_SECTION: &str = "\x01CDATASection";
pub const CLS_PROC_INSTR: &str = "\x01ProcessingInstruction";
pub const CLS_HTML_SLOT_EL: &str = "\x01HTMLSlotElement";
pub const CLS_HTML_TEMPLATE_EL: &str = "\x01HTMLTemplateElement";
pub const CLS_ATTR: &str = "\x01Attr";
pub const CLS_TREE_WALKER: &str = "\x01TreeWalker";
pub const CLS_MESSAGE_CHANNEL: &str = "\x01MessageChannel";
pub const CLS_MESSAGE_PORT: &str = "\x01MessagePort";
pub const CLS_ANIMATION: &str = "\x01Animation";
pub const CLS_DATA_VIEW: &str = "\x01DataView";
pub const CLS_BI64_ARR: &str = "\x01BigInt64Array";
pub const CLS_BU64_ARR: &str = "\x01BigUint64Array";
pub const CLS_BLOB: &str = "\x01Blob";
pub const CLS_FILE: &str = "\x01File";
pub const CLS_FORM_DATA: &str = "\x01FormData";
pub const CLS_DOM_PARSER: &str = "\x01DOMParser";
pub const CLS_XML_SERIALIZER: &str = "\x01XMLSerializer";
pub const CLS_DOM_EXCEPTION: &str = "\x01DOMException";
pub const CLS_DOM_RECT_RO: &str = "\x01DOMRectReadOnly";
pub const CLS_DOM_RECT: &str = "\x01DOMRect";
pub const CLS_DOM_MATRIX_RO: &str = "\x01DOMMatrixReadOnly";
pub const CLS_DOM_MATRIX: &str = "\x01DOMMatrix";
pub const CLS_RANGE: &str = "\x01Range";
pub const CLS_PERF_OBSERVER: &str = "\x01PerformanceObserver";
pub const CLS_PERF_ENTRY: &str = "\x01PerformanceEntry";
pub const CLS_WRITABLE_STREAM: &str = "\x01WritableStream";
pub const CLS_TRANSFORM_STREAM: &str = "\x01TransformStream";
pub const CLS_COMPRESSION_STREAM: &str = "\x01CompressionStream";
pub const CLS_DECOMPRESSION_STREAM: &str = "\x01DecompressionStream";
pub const CLS_FILE_READER: &str = "\x01FileReader";
pub const CLS_OFFSCREEN_CANVAS: &str = "\x01OffscreenCanvas";
pub const CLS_FONT_FACE: &str = "\x01FontFace";
pub const CLS_CSS: &str = "\x01CSS";
pub const CLS_INTL: &str = "\x01Intl";
pub const CLS_INTL_DTF: &str = "\x01IntlDateTimeFormat";
pub const CLS_INTL_NF: &str = "\x01IntlNumberFormat";
pub const CLS_ERROR_EVENT: &str = "\x01ErrorEvent";
pub const CLS_FOCUS_EVENT: &str = "\x01FocusEvent";
pub const CLS_POINTER_EVENT: &str = "\x01PointerEvent";
pub const CLS_INPUT_EVENT: &str = "\x01InputEvent";
pub const CLS_WHEEL_EVENT: &str = "\x01WheelEvent";
pub const CLS_TOUCH_EVENT: &str = "\x01TouchEvent";
pub const CLS_TRANSITION_EVENT: &str = "\x01TransitionEvent";
pub const CLS_ANIMATION_EVENT: &str = "\x01AnimationEvent";
pub const CLS_HASHCHANGE_EVENT: &str = "\x01HashChangeEvent";
pub const CLS_POPSTATE_EVENT: &str = "\x01PopStateEvent";
pub const CLS_MESSAGE_EVENT: &str = "\x01MessageEvent";
pub const CLS_PROM_REJ_EVENT: &str = "\x01PromiseRejectionEvent";
pub const CLS_PROGRESS_EVENT: &str = "\x01ProgressEvent";
pub const CLS_CLIPBOARD_EVENT: &str = "\x01ClipboardEvent";
pub const CLS_CLOSE_EVENT: &str = "\x01CloseEvent";
pub const CLS_STORAGE_EVENT: &str = "\x01StorageEvent";

pub const KEY_CL_ELEM: &str = "\x01cl_elem";
pub const KEY_NNM_ELEM: &str = "\x01nnm_elem";
pub const KEY_PERF_ENTRIES: &str = "\x01perf_entries";
pub const KEY_USP_ENTRIES: &str = "\x01usp_entries";
pub const KEY_USP_OWNER: &str = "\x01usp_owner";
pub const KEY_HDR_ENTRIES: &str = "\x01hdr_entries";
pub const KEY_CE_PREFIX: &str = "\x01ce_reg:";
pub const KEY_WEB_ATTRS: &str = "\x01web_attrs";
pub const KEY_ABORT_LISTENERS: &str = "\x01abort_listeners";
pub const KEY_XHR_METHOD: &str = "\x01xhr_method";
pub const KEY_XHR_URL: &str = "\x01xhr_url";
pub const KEY_XHR_ABORTED: &str = "\x01xhr_aborted";
pub const KEY_XHR_HEADERS: &str = "\x01xhr_headers";
pub const KEY_XHR_LISTENERS: &str = "\x01xhr_listeners";
pub const KEY_DATE_MS: &str = "\x01date_ms";
pub const KEY_PERF_EPOCH: &str = "\x01perf_epoch_ms";
pub const KEY_PERF_LAST: &str = "\x01perf_last_ms";
pub const KEY_FINALLY_FULFILL_PROTO: &str = "\x01finally_fulfill_pid";
pub const KEY_FINALLY_REJECT_PROTO: &str = "\x01finally_reject_pid";
pub const KEY_CONST_RET_PROTO: &str = "\x01const_ret_pid";
pub const KEY_RAF_TRAMP_PROTO: &str = "\x01raf_tramp_pid";
pub const KEY_RS_QUEUE: &str = "\x01rs_queue";
pub const KEY_RS_CLOSED: &str = "\x01rs_closed";
pub const KEY_RS_ERRORED: &str = "\x01rs_errored";
pub const KEY_RS_ERR_VAL: &str = "\x01rs_err_val";
pub const KEY_RS_CTRL: &str = "\x01rs_ctrl";
pub const KEY_RS_STREAM: &str = "\x01rs_stream";
pub const KEY_FD_ENTRIES: &str = "\x01fd_entries";
pub const KEY_PO_INSTANCES: &str = "\x01po_instances";
pub const KEY_CSS_SUPPORTS_FN: &str = "\x01fn_css_supports";
pub const KEY_CSS_ESCAPE_FN: &str = "\x01fn_css_escape";
pub const KEY_INTL_GCL_FN: &str = "\x01fn_intl_gcl";
pub const KEY_INTL_SLO_FN: &str = "\x01fn_intl_slo";
pub const KEY_INTL_DTF_CTOR: &str = "\x01intl_dtf_ctor";
pub const KEY_INTL_NF_CTOR: &str = "\x01intl_nf_ctor";
pub const KEY_INTL_KIND: &str = "\x01intl_kind";
pub const KEY_PO_TYPES_ARR: &str = "\x01po_types_arr";
pub const KEY_ST_ELEM: &str = "\x01st_elem";
pub const KEY_ST_INSTANCES: &str = "\x01st_instances";
pub const KEY_ST_LAST_CSS: &str = "\x01st_last_css";
pub const KEY_ST_SNAP: &str = "\x01st_snap";
pub const KEY_DOC_FONTS: &str = "\x01doc_fonts";
pub const KEY_DOC_CUR_SCRIPT: &str = "\x01doc_cur_script";
pub const KEY_DOC_IMPL: &str = "\x01doc_impl";
pub const KEY_PENDING_FETCH_SEQ: &str = "\x01pending_fetch_seq";
pub const KEY_PENDING_FETCH_Q: &str = "\x01pending_fetch_q";
pub const KEY_FETCH_WAITERS: &str = "\x01fetch_waiters";
pub const KEY_MEDIA_CHUNK_Q: &str = "\x01media_chunk_q";
pub const KEY_TRUSTED_TYPES_SINGLETON: &str = "\x01trusted_types_obj";
pub const KEY_HISTORY_SINGLETON: &str = "\x01history_obj";
pub const KEY_HISTORY_ENTRIES: &str = "\x01history_entries";
pub const KEY_HISTORY_INDEX: &str = "\x01history_index";
pub const KEY_RESP_U8A: &str = "\x01resp_u8a";
pub const KEY_RESP_USED: &str = "\x01resp_used";
pub const KEY_TT_VAL: &str = "\x01tt_val";
pub const KEY_TT_POLICY_RULES: &str = "\x01tt_rules";
pub const KEY_XHR_RESP_HEADERS: &str = "\x01xhr_resp_headers";
pub const KEY_OBJECT_URLS: &str = "\x01object_urls";
pub const KEY_OBJECT_URL_SEQ: &str = "\x01object_url_seq";
pub const KEY_MS_BUFFERS: &str = "\x01ms_buffers";
pub const KEY_MS_OWNER: &str = "\x01ms_owner";
pub const KEY_SB_MIME: &str = "\x01sb_mime";
pub const KEY_SB_TS_OFFSET: &str = "\x01sb_ts_offset";
pub const KEY_CSS_SHEET_TEXT: &str = "\x01css_sheet_text";
pub const KEY_CSS_RULES: &str = "\x01css_rules";
pub const KEY_URL_CREATE_OBJ_FN: &str = "\x01fn_url_create_obj";
pub const KEY_URL_REVOKE_OBJ_FN: &str = "\x01fn_url_revoke_obj";
pub const KEY_MS_IS_TYPE_FN: &str = "\x01fn_ms_is_type";
pub const KEY_AB_IS_VIEW_FN: &str = "\x01fn_ab_is_view";
pub const KEY_CE_WAITERS: &str = "\x01ce_waiters";
pub const KEY_MO_INSTANCES: &str = "\x01mo_instances";
pub const KEY_IO_INSTANCES: &str = "\x01io_instances";
pub const KEY_RO_INSTANCES: &str = "\x01ro_instances";
pub const KEY_MC_PEER: &str = "\x01mc_peer";
pub const KEY_MC_CLOSED: &str = "\x01mc_closed";
pub const KEY_MC_STARTED: &str = "\x01mc_started";
pub const KEY_MC_DELIVER_FN: &str = "\x01fn_mc_deliver";
pub const KEY_ANIM_FINISH_FIRED: &str = "\x01anim_finish_fired";
pub const KEY_ANIM_FINISH_FN: &str = "\x01fn_anim_finish";

pub const METHODS_EVENT_TARGET: &[&str] = &["addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_NODE: &[&str] = &["appendChild", "removeChild", "insertBefore", "replaceChild", "cloneNode", "contains", "isSameNode", "isEqualNode", "hasChildNodes", "getRootNode"];
pub const METHODS_ELEMENT: &[&str] = &["getAttribute", "setAttribute", "hasAttribute", "removeAttribute", "toggleAttribute", "getAttributeNames", "hasAttributes", "matches", "closest", "querySelector", "querySelectorAll", "getElementsByTagName", "getElementsByClassName", "remove", "prepend", "append", "before", "after", "replaceWith", "insertAdjacentHTML", "insertAdjacentElement", "insertAdjacentText", "scrollIntoView", "scrollTo", "scroll", "getBoundingClientRect", "getClientRects", "setText", "getText", "setValue", "getValue", "setStyle", "animate", "attachShadow"];
pub const METHODS_HTML_ELEMENT: &[&str] = &["focus", "blur", "click"];
pub const METHODS_HTML_MEDIA: &[&str] = &["load", "pause", "play", "canPlayType"];
pub const METHODS_CHARACTER_DATA: &[&str] = &["appendData", "deleteData", "insertData", "replaceData", "substringData", "remove", "before", "after", "replaceWith"];
pub const METHODS_DOCUMENT: &[&str] = &[
    "getElementById", "querySelector", "querySelectorAll", "getElementsByTagName",
    "getElementsByClassName", "getElementsByName", "createElement", "createElementNS",
    "createTextNode", "createDocumentFragment", "createComment", "createTreeWalker",
    "createRange", "createEvent", "hasFocus", "getSelection", "elementFromPoint",
    "elementsFromPoint", "getAnimations", "write", "writeln", "importNode", "adoptNode",
];
pub const METHODS_WINDOW: &[&str] = &["matchMedia", "getComputedStyle", "scrollTo", "scroll", "scrollBy", "focus", "blur"];
pub const METHODS_HEADERS: &[&str] = &["get", "set", "has", "delete", "append", "forEach", "entries", "keys", "values", "getSetCookie"];
pub const METHODS_URL: &[&str] = &["toString", "toJSON"];
pub const METHODS_USP: &[&str] = &["get", "getAll", "set", "append", "delete", "has", "keys", "values", "entries", "forEach", "sort", "toString"];
pub const METHODS_DOM_TOKEN_LIST: &[&str] = &["add", "remove", "toggle", "contains", "replace", "item", "toString", "forEach", "entries", "keys", "values", "Symbol(Symbol.iterator)"];
pub const METHODS_NAMED_NODE_MAP: &[&str] = &["item", "getNamedItem", "getNamedItemNS", "setNamedItem", "removeNamedItem", "Symbol(Symbol.iterator)"];
pub const METHODS_CUSTOM_ELEM_REG: &[&str] = &["get", "define", "whenDefined", "upgrade"];
pub const METHODS_EVENT: &[&str] = &["preventDefault", "stopPropagation", "stopImmediatePropagation", "initEvent"];
pub const METHODS_STORAGE: &[&str] = &["getItem", "setItem", "removeItem", "clear", "key"];
pub const METHODS_ABORT_CTRL: &[&str] = &["abort"];
pub const METHODS_TEXT_ENC: &[&str] = &["encode", "encodeInto"];
pub const METHODS_TEXT_DEC: &[&str] = &["decode"];
pub const METHODS_XHR: &[&str] = &["open", "setRequestHeader", "send", "abort", "getResponseHeader", "getAllResponseHeaders", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_CSS_STYLE: &[&str] = &["setProperty", "getPropertyValue", "removeProperty", "item"];
pub const METHODS_PERF: &[&str] = &["now", "mark", "measure", "getEntriesByName", "getEntriesByType", "clearMarks", "clearMeasures"];
pub const METHODS_OBSERVER: &[&str] = &["observe", "unobserve", "disconnect", "takeRecords"];
pub const METHODS_READABLE_STREAM: &[&str] = &["getReader", "cancel", "tee", "pipeThrough", "pipeTo"];
pub const METHODS_RS_CTRL: &[&str] = &["enqueue", "close", "error"];
pub const METHODS_RS_READER: &[&str] = &["read", "releaseLock", "cancel"];
pub const METHODS_FONT_FACE_SET: &[&str] = &["add", "delete", "clear", "has", "check", "load"];
pub const METHODS_ARRAY_BUF: &[&str] = &["slice"];
pub const METHODS_TYPED_ARR: &[&str] = &["slice", "subarray", "set", "forEach", "map", "filter", "reduce", "indexOf", "includes", "join", "fill", "at", "Symbol(Symbol.iterator)"];
pub const METHODS_DATA_VIEW: &[&str] = &["getInt8", "getUint8", "getInt16", "getUint16", "getInt32", "getUint32", "getFloat32", "getFloat64", "getBigInt64", "getBigUint64", "setInt8", "setUint8", "setInt16", "setUint16", "setInt32", "setUint32", "setFloat32", "setFloat64", "setBigInt64", "setBigUint64"];
pub const METHODS_BLOB: &[&str] = &["text", "arrayBuffer", "bytes", "slice", "stream"];
pub const METHODS_FORM_DATA: &[&str] = &["append", "set", "get", "getAll", "has", "delete", "entries", "keys", "values", "forEach", "Symbol(Symbol.iterator)"];
pub const METHODS_DOM_PARSER: &[&str] = &["parseFromString"];
pub const METHODS_XML_SERIALIZER: &[&str] = &["serializeToString"];
pub const METHODS_DOM_RECT: &[&str] = &["toJSON"];
pub const METHODS_RANGE: &[&str] = &["setStart", "setEnd", "setStartBefore", "setStartAfter", "setEndBefore", "setEndAfter", "collapse", "selectNode", "selectNodeContents", "cloneRange", "deleteContents", "extractContents", "createContextualFragment", "getBoundingClientRect", "getClientRects"];
pub const METHODS_INTL_FMT: &[&str] = &["format", "formatToParts", "resolvedOptions"];
pub const METHODS_FONT_FACE: &[&str] = &["load"];
pub const METHODS_FILE_READER: &[&str] = &["readAsText", "readAsArrayBuffer", "readAsDataURL", "abort", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_OFFSCREEN_CANVAS: &[&str] = &["getContext", "convertToBlob", "transferToImageBitmap", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_WRITABLE_STREAM: &[&str] = &["getWriter", "abort", "close"];
pub const METHODS_WEAK_MAP: &[&str] = &["get", "set", "has", "delete"];
pub const METHODS_WEAK_REF: &[&str] = &["deref"];
pub const METHODS_WEAK_SET: &[&str] = &["add", "has", "delete"];
pub const METHODS_WEBSOCKET: &[&str] = &["send", "close", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_RESPONSE: &[&str] = &["text", "json", "arrayBuffer", "bytes", "blob", "clone"];
pub const METHODS_HISTORY: &[&str] = &["pushState", "replaceState", "back", "forward", "go"];
pub const METHODS_TRUSTED_TYPES: &[&str] = &["createPolicy", "isHTML", "isScript", "isScriptURL", "getAttributeType", "getPropertyType"];
pub const METHODS_TRUSTED_POLICY: &[&str] = &["createHTML", "createScript", "createScriptURL"];
pub const METHODS_TRUSTED_VALUE: &[&str] = &["toString", "valueOf", "toJSON"];
pub const METHODS_SHADOW_ROOT: &[&str] = &["getElementById", "querySelector", "querySelectorAll"];
pub const METHODS_HTML_SLOT: &[&str] = &["assignedNodes", "assignedElements"];
pub const METHODS_REQUEST: &[&str] = &["text", "json", "arrayBuffer", "bytes", "blob", "clone"];
pub const METHODS_MEDIA_SOURCE: &[&str] = &["addSourceBuffer", "removeSourceBuffer", "endOfStream", "setLiveSeekableRange", "clearLiveSeekableRange", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_SOURCE_BUFFER: &[&str] = &["appendBuffer", "abort", "remove", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_CSS_STYLE_SHEET: &[&str] = &["replaceSync", "replace", "insertRule", "deleteRule"];
pub const METHODS_MESSAGE_PORT: &[&str] = &["postMessage", "start", "close", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_ANIMATION: &[&str] = &["cancel", "finish", "pause", "play", "reverse", "updatePlaybackRate", "persist", "commitStyles", "addEventListener", "removeEventListener", "dispatchEvent"];
pub const METHODS_TREE_WALKER: &[&str] = &["nextNode", "previousNode", "parentNode", "firstChild", "lastChild", "previousSibling", "nextSibling"];

pub const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub const RECT_KEYS: &[&str] = &["top", "left", "right", "bottom", "width", "height", "x", "y"];
pub const MODIFIER_KEYS: &[&str] = &["ctrlKey", "shiftKey", "altKey", "metaKey"];
pub const MOUSE_COORD_KEYS: &[&str] = &["clientX", "clientY", "screenX", "screenY", "pageX", "pageY", "button", "buttons"];
pub const WHEEL_DELTA_KEYS: &[&str] = &["deltaX", "deltaY", "deltaZ", "deltaMode"];
pub const TOUCH_LIST_KEYS: &[&str] = &["touches", "targetTouches", "changedTouches"];
pub const FN_METHODS: &[&str] = &[
    "call",
    "apply",
    "bind",
    "toString",
    "Symbol(Symbol.hasInstance)",
];
pub const NUM_PREDICATES: &[&str] = &["isNaN", "isFinite", "isInteger", "isSafeInteger"];
pub const PERF_ENTRY_TYPES: &[&str] = &["mark", "measure", "navigation", "resource"];
pub const STORAGE_EVENT_KEYS: &[&str] = &["key", "oldValue", "newValue", "url"];
pub const RANGE_KEYS: &[&str] = &["startContainer", "endContainer", "commonAncestorContainer", "startOffset", "endOffset", "collapsed"];
pub const IFRAME_REFLECTED_ATTRS: &[(&str, &str)] = &[
    ("srcdoc", "srcdoc"), ("sandbox", "sandbox"), ("allow", "allow"),
    ("scrolling", "scrolling"), ("width", "width"), ("height", "height"),
    ("frameBorder", "frameborder"),
];
pub const REFLECT_METHODS: &[&str] = &[
    "apply", "construct", "defineProperty", "deleteProperty", "get",
    "getOwnPropertyDescriptor", "getPrototypeOf", "has", "isExtensible",
    "ownKeys", "preventExtensions", "set", "setPrototypeOf",
];
