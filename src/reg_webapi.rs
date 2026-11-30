//! Core Web Platform APIs for ZeroJS/ZeroTS V2:
//! `URL`, `URLSearchParams`, `AbortController`/`AbortSignal`, `TextEncoder`/`TextDecoder`,
//! `XMLHttpRequest`, `Promise.finally` wrappers, `Date.now()`, `performance.now()`,
//! and `requestAnimationFrame`/`cancelAnimationFrame`.

#[path = "webidl_table.rs"]
mod webidl_table;
#[path = "webapi_dataview.rs"]
mod webapi_dataview;
#[path = "webapi_typed_arrays.rs"]
mod webapi_typed_arrays;
#[path = "webapi_media.rs"]
mod webapi_media;
#[path = "webapi_platform.rs"]
mod webapi_platform;
#[path = "webapi_geom.rs"]
mod webapi_geom;
#[path = "webapi_streams_intl.rs"]
mod webapi_streams_intl;

use webapi_dataview::{
    cache_ab_for_u8a, call_array_buffer_method, call_data_view_method, init_array_buffer,
    init_data_view, is_array_buffer_view, throw_range_error,
};
use webapi_media::{
    call_animation_method, call_media_source_method, call_message_channel_method,
    call_message_port_method, call_source_buffer_method, deliver_message_port_msg,
    finish_animation_microtask, init_media_source_obj, init_message_channel, is_mse_type_supported,
    make_animation_obj,
};
pub(crate) use webapi_media::take_media_chunks_vm;
use webapi_typed_arrays::{
    call_typed_array_method, format_typed_array_str, init_typed_array, ta_meta,
};
pub(crate) use webapi_typed_arrays::{
    get_typed_array_index, set_typed_array_index, webapi_construct_u8a_view,
    webapi_is_typed_array_kind, webapi_u8a_ctor_prop, webapi_u8a_prop, webapi_u8a_subarray,
};
pub(crate) use webapi_geom::make_document_range;
use webapi_geom::{
    call_dom_rect_method, call_range_method, init_dom_matrix_obj, init_dom_rect_obj,
    init_range_obj, make_dom_matrix_from_arg, make_dom_rect_from_obj, make_dom_rect_obj,
};
use webapi_platform::{
    call_blob_method, call_dom_parser_method, call_form_data_method,
    call_xml_serializer_method, init_blob_obj, init_dom_exception_obj, init_form_data_obj,
    init_tagged_obj, init_event_subclass,
};
use webapi_streams_intl::{
    call_file_reader_method, call_font_face_method, call_intl_fmt_method,
    call_offscreen_canvas_method, call_writable_stream_method, call_writable_writer_method,
    css_escape_impl, css_supports_impl, init_file_reader_obj, init_font_face_obj,
    init_intl_fmt_obj, init_offscreen_canvas_obj, init_writable_stream,
    intl_canonical_locales, intl_supported_locales_of, make_intl_formatter,
};

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_bytecode::{CallSite, ClassSpec, Inst, RegOp, RegProto, RegProtoCode, UpvalDesc};
use crate::reg_intrinsics::reg_storage::{call_storage_method, storage_get_item_opt, storage_length};
use crate::reg_intrinsics_std::{
    apply_char_data_method, check_url_hygiene, coll_live_pairs, doc_create_element_checked,
    doc_create_element_checked_inert, elems_to_arr, ht_delete, ht_lookup, ht_upsert,
    is_object_proto_method, resolve_page_url, url_origin, validate_create_tag_opts,
};
use crate::reg_vm::{Microtask, NativeFn, PromHandler, RegClosure, RegVm, TimerEntry};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{check_egress_url, url_has_path_smuggling};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const CLS_LOCAL_STORAGE: &str = "\x01localStorage";
pub(crate) const CLS_SESSION_STORAGE: &str = "\x01sessionStorage";
pub(crate) const CLS_PERFORMANCE: &str = "\x01performance";
pub(crate) const CLS_URL: &str = "\x01URL";
pub(crate) const CLS_URL_SEARCH_PARAMS: &str = "\x01URLSearchParams";
pub(crate) const CLS_ABORT_CONTROLLER: &str = "\x01AbortController";
pub(crate) const CLS_ABORT_SIGNAL: &str = "\x01AbortSignal";
pub(crate) const CLS_TEXT_ENCODER: &str = "\x01TextEncoder";
pub(crate) const CLS_TEXT_DECODER: &str = "\x01TextDecoder";
pub(crate) const CLS_XHR: &str = "\x01XMLHttpRequest";
pub(crate) const CLS_DATE: &str = "\x01Date";
pub(crate) const CLS_SYS_DISPATCH: &str = "\x01SysDispatch";
pub(crate) const CLS_STORAGE: &str = "\x01Storage";
pub(crate) const CLS_HTML_MEDIA_ELEMENT: &str = "\x01HTMLMediaElement";
pub(crate) const CLS_EVENT: &str = "\x01Event";
pub(crate) const CLS_CUSTOM_EVENT: &str = "\x01CustomEvent";
pub(crate) const CLS_READABLE_STREAM: &str = "\x01ReadableStream";
pub(crate) const CLS_RS_CONTROLLER: &str = "\x01ReadableStreamDefaultController";
pub(crate) const CLS_RS_READER: &str = "\x01ReadableStreamDefaultReader";
pub(crate) const CLS_FONT_FACE_SET: &str = "\x01FontFaceSet";
pub(crate) const CLS_RESIZE_OBSERVER: &str = "\x01ResizeObserver";
pub(crate) const CLS_MUTATION_OBSERVER: &str = "\x01MutationObserver";
pub(crate) const CLS_INTERSECTION_OBSERVER: &str = "\x01IntersectionObserver";
pub(crate) const CLS_DOM_STRING_MAP: &str = "\x01DOMStringMap";
pub(crate) const CLS_CSS_STYLE_DECL: &str = "\x01CSSStyleDeclaration";
pub(crate) const CLS_HTML_SCRIPT_EL: &str = "\x01HTMLScriptElement";
pub(crate) const CLS_ARRAY_BUFFER: &str = "\x01ArrayBuffer";
pub(crate) const CLS_F32_ARR: &str = "\x01Float32Array";
pub(crate) const CLS_F64_ARR: &str = "\x01Float64Array";
pub(crate) const CLS_I32_ARR: &str = "\x01Int32Array";
pub(crate) const CLS_U32_ARR: &str = "\x01Uint32Array";
pub(crate) const CLS_I16_ARR: &str = "\x01Int16Array";
pub(crate) const CLS_U16_ARR: &str = "\x01Uint16Array";
pub(crate) const CLS_I8_ARR: &str = "\x01Int8Array";
pub(crate) const CLS_U8C_ARR: &str = "\x01Uint8ClampedArray";
pub(crate) const CLS_NODE_FILTER: &str = "\x01NodeFilter";
pub(crate) const CLS_WEAK_MAP: &str = "\x01WeakMap";
pub(crate) const CLS_WEAK_REF: &str = "\x01WeakRef";
pub(crate) const CLS_WEAK_SET: &str = "\x01WeakSet";
pub(crate) const CLS_EVENT_TARGET: &str = "\x01EventTarget";
pub(crate) const CLS_NODE: &str = "\x01Node";
pub(crate) const CLS_ELEMENT: &str = "\x01Element";
pub(crate) const CLS_HTML_ELEMENT: &str = "\x01HTMLElement";
pub(crate) const CLS_DOCUMENT: &str = "\x01Document";
pub(crate) const CLS_HTML_DOCUMENT: &str = "\x01HTMLDocument";
pub(crate) const CLS_WINDOW: &str = "\x01Window";
pub(crate) const CLS_DOCUMENT_FRAGMENT: &str = "\x01DocumentFragment";
pub(crate) const CLS_CHARACTER_DATA: &str = "\x01CharacterData";
pub(crate) const CLS_TEXT: &str = "\x01Text";
pub(crate) const CLS_COMMENT: &str = "\x01Comment";
pub(crate) const CLS_CUSTOM_ELEMENT_REGISTRY: &str = "\x01CustomElementRegistry";
pub(crate) const CLS_CUSTOM_ELEMENTS: &str = "\x01customElements";
pub(crate) const CLS_HEADERS: &str = "\x01Headers";
pub(crate) const CLS_DOM_TOKEN_LIST: &str = "\x01DOMTokenList";
pub(crate) const CLS_MEDIA_QUERY_LIST: &str = "\x01MediaQueryList";
pub(crate) const CLS_TEXT_ENC_STREAM: &str = "\x01TextEncoderStream";
pub(crate) const CLS_TEXT_DEC_STREAM: &str = "\x01TextDecoderStream";
pub(crate) const CLS_WEBSOCKET: &str = "\x01WebSocket";
pub(crate) const CLS_RESPONSE: &str = "\x01Response";
pub(crate) const CLS_REQUEST: &str = "\x01Request";
pub(crate) const CLS_HISTORY: &str = "\x01History";
pub(crate) const CLS_TRUSTED_TYPES: &str = "\x01TrustedTypePolicyFactory";
pub(crate) const CLS_TRUSTED_POLICY: &str = "\x01TrustedTypePolicy";
pub(crate) const CLS_TRUSTED_HTML: &str = "\x01TrustedHTML";
pub(crate) const CLS_TRUSTED_SCRIPT: &str = "\x01TrustedScript";
pub(crate) const CLS_TRUSTED_SCRIPT_URL: &str = "\x01TrustedScriptURL";
pub(crate) const CLS_MEDIA_SOURCE: &str = "\x01MediaSource";
pub(crate) const CLS_SOURCE_BUFFER: &str = "\x01SourceBuffer";
pub(crate) const CLS_SHADOW_ROOT: &str = "\x01ShadowRoot";
pub(crate) const CLS_CSS_STYLE_SHEET: &str = "\x01CSSStyleSheet";
pub(crate) const CLS_UI_EVENT: &str = "\x01UIEvent";
pub(crate) const CLS_MOUSE_EVENT: &str = "\x01MouseEvent";
pub(crate) const CLS_KEYBOARD_EVENT: &str = "\x01KeyboardEvent";
pub(crate) const CLS_CDATA_SECTION: &str = "\x01CDATASection";
pub(crate) const CLS_PROC_INSTR: &str = "\x01ProcessingInstruction";
pub(crate) const CLS_HTML_SLOT_EL: &str = "\x01HTMLSlotElement";
pub(crate) const CLS_HTML_TEMPLATE_EL: &str = "\x01HTMLTemplateElement";
pub(crate) const CLS_ATTR: &str = "\x01Attr";
pub(crate) const CLS_TREE_WALKER: &str = "\x01TreeWalker";
pub(crate) const CLS_MESSAGE_CHANNEL: &str = "\x01MessageChannel";
pub(crate) const CLS_MESSAGE_PORT: &str = "\x01MessagePort";
pub(crate) const CLS_ANIMATION: &str = "\x01Animation";
pub(crate) const CLS_DATA_VIEW: &str = "\x01DataView";
pub(crate) const CLS_BI64_ARR: &str = "\x01BigInt64Array";
pub(crate) const CLS_BU64_ARR: &str = "\x01BigUint64Array";
pub(crate) const CLS_BLOB: &str = "\x01Blob";
pub(crate) const CLS_FILE: &str = "\x01File";
pub(crate) const CLS_FORM_DATA: &str = "\x01FormData";
pub(crate) const CLS_DOM_PARSER: &str = "\x01DOMParser";
pub(crate) const CLS_XML_SERIALIZER: &str = "\x01XMLSerializer";
pub(crate) const CLS_DOM_EXCEPTION: &str = "\x01DOMException";
pub(crate) const CLS_DOM_RECT_RO: &str = "\x01DOMRectReadOnly";
pub(crate) const CLS_DOM_RECT: &str = "\x01DOMRect";
pub(crate) const CLS_DOM_MATRIX_RO: &str = "\x01DOMMatrixReadOnly";
pub(crate) const CLS_DOM_MATRIX: &str = "\x01DOMMatrix";
pub(crate) const CLS_RANGE: &str = "\x01Range";
pub(crate) const CLS_PERF_OBSERVER: &str = "\x01PerformanceObserver";
pub(crate) const CLS_PERF_ENTRY: &str = "\x01PerformanceEntry";
pub(crate) const CLS_WRITABLE_STREAM: &str = "\x01WritableStream";
pub(crate) const CLS_TRANSFORM_STREAM: &str = "\x01TransformStream";
pub(crate) const CLS_COMPRESSION_STREAM: &str = "\x01CompressionStream";
pub(crate) const CLS_DECOMPRESSION_STREAM: &str = "\x01DecompressionStream";
pub(crate) const CLS_FILE_READER: &str = "\x01FileReader";
pub(crate) const CLS_OFFSCREEN_CANVAS: &str = "\x01OffscreenCanvas";
pub(crate) const CLS_FONT_FACE: &str = "\x01FontFace";
pub(crate) const CLS_CSS: &str = "\x01CSS";
pub(crate) const CLS_INTL: &str = "\x01Intl";
pub(crate) const CLS_INTL_DTF: &str = "\x01IntlDateTimeFormat";
pub(crate) const CLS_INTL_NF: &str = "\x01IntlNumberFormat";
pub(crate) const CLS_ERROR_EVENT: &str = "\x01ErrorEvent";
pub(crate) const CLS_FOCUS_EVENT: &str = "\x01FocusEvent";
pub(crate) const CLS_POINTER_EVENT: &str = "\x01PointerEvent";
pub(crate) const CLS_INPUT_EVENT: &str = "\x01InputEvent";
pub(crate) const CLS_WHEEL_EVENT: &str = "\x01WheelEvent";
pub(crate) const CLS_TOUCH_EVENT: &str = "\x01TouchEvent";
pub(crate) const CLS_TRANSITION_EVENT: &str = "\x01TransitionEvent";
pub(crate) const CLS_ANIMATION_EVENT: &str = "\x01AnimationEvent";
pub(crate) const CLS_HASHCHANGE_EVENT: &str = "\x01HashChangeEvent";
pub(crate) const CLS_POPSTATE_EVENT: &str = "\x01PopStateEvent";
pub(crate) const CLS_MESSAGE_EVENT: &str = "\x01MessageEvent";
pub(crate) const CLS_PROM_REJ_EVENT: &str = "\x01PromiseRejectionEvent";
pub(crate) const CLS_PROGRESS_EVENT: &str = "\x01ProgressEvent";
pub(crate) const CLS_CLIPBOARD_EVENT: &str = "\x01ClipboardEvent";
pub(crate) const CLS_CLOSE_EVENT: &str = "\x01CloseEvent";
pub(crate) const CLS_STORAGE_EVENT: &str = "\x01StorageEvent";

pub(crate) const KEY_ASYNC_FETCH_FLAG: &str = "\x01async_fetch";
pub(crate) const KEY_COOP_LOOP_FLAG: &str = "\x01coop_event_loop";

const KEY_KIND: &str = "\x01kind";
const KEY_CL_ELEM: &str = "\x01cl_elem";
const KEY_PERF_ENTRIES: &str = "\x01perf_entries";
const KEY_USP_ENTRIES: &str = "\x01usp_entries";
const KEY_USP_OWNER: &str = "\x01usp_owner";
const KEY_HDR_ENTRIES: &str = "\x01hdr_entries";
const KEY_CE_PREFIX: &str = "\x01ce_reg:";
const KEY_WEB_ATTRS: &str = "\x01web_attrs";
const KEY_ABORT_LISTENERS: &str = "\x01abort_listeners";
const KEY_XHR_METHOD: &str = "\x01xhr_method";
const KEY_XHR_URL: &str = "\x01xhr_url";
const KEY_XHR_ABORTED: &str = "\x01xhr_aborted";
const KEY_XHR_HEADERS: &str = "\x01xhr_headers";
const KEY_XHR_LISTENERS: &str = "\x01xhr_listeners";
const KEY_DATE_MS: &str = "\x01date_ms";
const KEY_PERF_EPOCH: &str = "\x01perf_epoch_ms";
const KEY_PERF_LAST: &str = "\x01perf_last_ms";
const KEY_FINALLY_FULFILL_PROTO: &str = "\x01finally_fulfill_pid";
const KEY_FINALLY_REJECT_PROTO: &str = "\x01finally_reject_pid";
const KEY_CONST_RET_PROTO: &str = "\x01const_ret_pid";
const KEY_RAF_TRAMP_PROTO: &str = "\x01raf_tramp_pid";
const KEY_RS_QUEUE: &str = "\x01rs_queue";
const KEY_RS_CLOSED: &str = "\x01rs_closed";
const KEY_RS_ERRORED: &str = "\x01rs_errored";
const KEY_RS_ERR_VAL: &str = "\x01rs_err_val";
const KEY_RS_CTRL: &str = "\x01rs_ctrl";
pub(super) const KEY_RS_STREAM: &str = "\x01rs_stream";
const KEY_TA_ARR: &str = "\x01ta_arr";
const KEY_TA_KIND: &str = "\x01ta_kind";
const KEY_TA_OFFSET: &str = "\x01ta_offset";
const KEY_TA_LEN: &str = "\x01ta_len";
pub(super) const KEY_FD_ENTRIES: &str = "\x01fd_entries";
const KEY_PO_INSTANCES: &str = "\x01po_instances";
const KEY_CSS_SUPPORTS_FN: &str = "\x01fn_css_supports";
const KEY_CSS_ESCAPE_FN: &str = "\x01fn_css_escape";
const KEY_INTL_GCL_FN: &str = "\x01fn_intl_gcl";
const KEY_INTL_SLO_FN: &str = "\x01fn_intl_slo";
const KEY_INTL_DTF_CTOR: &str = "\x01intl_dtf_ctor";
const KEY_INTL_NF_CTOR: &str = "\x01intl_nf_ctor";
pub(super) const KEY_INTL_KIND: &str = "\x01intl_kind";
const KEY_PO_TYPES_ARR: &str = "\x01po_types_arr";
const KEY_ST_ELEM: &str = "\x01st_elem";
const KEY_ST_INSTANCES: &str = "\x01st_instances";
const KEY_ST_LAST_CSS: &str = "\x01st_last_css";
const KEY_ST_SNAP: &str = "\x01st_snap";
const KEY_DOC_FONTS: &str = "\x01doc_fonts";
const KEY_DOC_CUR_SCRIPT: &str = "\x01doc_cur_script";
const KEY_DOC_IMPL: &str = "\x01doc_impl";
const KEY_WEAK_MAP_ID: &str = "\x01wm_id";
const KEY_WEAK_REF_TARGET: &str = "\x01wr_target";
const KEY_WEAK_SET_ID: &str = "\x01ws_id";
const KEY_PENDING_FETCH_SEQ: &str = "\x01pending_fetch_seq";
const KEY_PENDING_FETCH_Q: &str = "\x01pending_fetch_q";
const KEY_FETCH_WAITERS: &str = "\x01fetch_waiters";
const KEY_MEDIA_CHUNK_Q: &str = "\x01media_chunk_q";
const KEY_TRUSTED_TYPES_SINGLETON: &str = "\x01trusted_types_obj";
const KEY_HISTORY_SINGLETON: &str = "\x01history_obj";
const KEY_HISTORY_ENTRIES: &str = "\x01history_entries";
const KEY_HISTORY_INDEX: &str = "\x01history_index";
const KEY_RESP_U8A: &str = "\x01resp_u8a";
const KEY_RESP_USED: &str = "\x01resp_used";
const KEY_TT_VAL: &str = "\x01tt_val";
const KEY_TT_POLICY_RULES: &str = "\x01tt_rules";
const KEY_XHR_RESP_HEADERS: &str = "\x01xhr_resp_headers";
const KEY_OBJECT_URLS: &str = "\x01object_urls";
const KEY_OBJECT_URL_SEQ: &str = "\x01object_url_seq";
const KEY_MS_BUFFERS: &str = "\x01ms_buffers";
const KEY_MS_OWNER: &str = "\x01ms_owner";
const KEY_SB_MIME: &str = "\x01sb_mime";
const KEY_SB_TS_OFFSET: &str = "\x01sb_ts_offset";
const KEY_CSS_SHEET_TEXT: &str = "\x01css_sheet_text";
const KEY_CSS_RULES: &str = "\x01css_rules";
const KEY_URL_CREATE_OBJ_FN: &str = "\x01fn_url_create_obj";
const KEY_URL_REVOKE_OBJ_FN: &str = "\x01fn_url_revoke_obj";
const KEY_MS_IS_TYPE_FN: &str = "\x01fn_ms_is_type";
const KEY_AB_IS_VIEW_FN: &str = "\x01fn_ab_is_view";
const KEY_CE_WAITERS: &str = "\x01ce_waiters";
const KEY_MO_INSTANCES: &str = "\x01mo_instances";
const KEY_IO_INSTANCES: &str = "\x01io_instances";
const KEY_RO_INSTANCES: &str = "\x01ro_instances";
const KEY_MC_PEER: &str = "\x01mc_peer";
const KEY_MC_CLOSED: &str = "\x01mc_closed";
const KEY_MC_STARTED: &str = "\x01mc_started";
const KEY_MC_DELIVER_FN: &str = "\x01fn_mc_deliver";
const KEY_ANIM_FINISH_FIRED: &str = "\x01anim_finish_fired";
const KEY_ANIM_FINISH_FN: &str = "\x01fn_anim_finish";

type WebApiCtorInitFn = fn(&mut RegVm, JsWord, &[JsWord], Option<&mut Document>) -> Result<JsWord, JsTrap>;
type WebApiMethodFn = fn(&mut RegVm, JsWord, u32, &str, &[JsWord], Option<&mut Document>) -> Result<JsWord, JsTrap>;

struct WebApiCtorDesc {
    global_name: &'static str,
    internal_tag: &'static str,
    parent_global: Option<&'static str>,
    hook_name: &'static str,
    argc: u8,
    check_absent: bool,
    subclass_only: bool,
    init: Option<WebApiCtorInitFn>,
    proto_methods: &'static [&'static str],
}

struct WebApiKindDesc {
    kind: &'static str,
    call: WebApiMethodFn,
}

struct GlobalFnDesc {
    global_name: &'static str,
    hook_name: &'static str,
    argc: u8,
}

const METHODS_EVENT_TARGET: &[&str] = &["addEventListener", "removeEventListener", "dispatchEvent"];
const METHODS_NODE: &[&str] = &[
    "appendChild", "removeChild", "insertBefore", "replaceChild", "cloneNode",
    "contains", "isSameNode", "isEqualNode", "hasChildNodes", "getRootNode",
];
const METHODS_ELEMENT: &[&str] = &[
    "getAttribute", "setAttribute", "hasAttribute", "removeAttribute", "toggleAttribute",
    "getAttributeNames", "hasAttributes", "matches", "closest",
    "querySelector", "querySelectorAll", "getElementsByTagName", "getElementsByClassName",
    "remove", "prepend", "append", "before", "after", "replaceWith",
    "insertAdjacentHTML", "insertAdjacentElement", "insertAdjacentText",
    "scrollIntoView", "scrollTo", "scroll", "getBoundingClientRect", "getClientRects",
    "setText", "getText", "setValue", "getValue", "setStyle", "animate",
];
const METHODS_HTML_ELEMENT: &[&str] = &["focus", "blur", "click"];
const METHODS_HTML_MEDIA: &[&str] = &["load", "pause", "play", "canPlayType"];
const METHODS_CHARACTER_DATA: &[&str] = &[
    "appendData", "deleteData", "insertData", "replaceData", "substringData",
    "remove", "before", "after", "replaceWith",
];
const METHODS_DOCUMENT: &[&str] = &[
    "getElementById", "querySelector", "querySelectorAll", "getElementsByTagName",
    "getElementsByClassName", "getElementsByName", "createElement", "createElementNS",
    "createTextNode", "createDocumentFragment", "createComment", "createTreeWalker",
    "createRange", "createEvent", "hasFocus", "getSelection", "elementFromPoint", "getAnimations",
    "write", "writeln", "importNode", "adoptNode",
];
const METHODS_WINDOW: &[&str] = &["matchMedia", "getComputedStyle", "scrollTo", "scroll", "scrollBy", "focus", "blur"];
const METHODS_HEADERS: &[&str] = &["get", "set", "has", "delete", "append", "forEach", "entries", "keys", "values", "getSetCookie"];
const METHODS_URL: &[&str] = &["toString", "toJSON"];
const METHODS_USP: &[&str] = &["get", "getAll", "set", "append", "delete", "has", "keys", "values", "entries", "forEach", "sort", "toString"];
const METHODS_DOM_TOKEN_LIST: &[&str] = &["add", "remove", "toggle", "contains", "replace", "item", "toString", "forEach", "entries", "keys", "values"];
const METHODS_CUSTOM_ELEM_REG: &[&str] = &["get", "define", "whenDefined", "upgrade"];
const METHODS_EVENT: &[&str] = &["preventDefault", "stopPropagation", "stopImmediatePropagation", "initEvent"];
const METHODS_STORAGE: &[&str] = &["getItem", "setItem", "removeItem", "clear", "key"];
const METHODS_ABORT_CTRL: &[&str] = &["abort"];
const METHODS_TEXT_ENC: &[&str] = &["encode", "encodeInto"];
const METHODS_TEXT_DEC: &[&str] = &["decode"];
const METHODS_XHR: &[&str] = &["open", "setRequestHeader", "send", "abort", "getResponseHeader", "getAllResponseHeaders", "addEventListener", "removeEventListener", "dispatchEvent"];
const METHODS_CSS_STYLE: &[&str] = &["setProperty", "getPropertyValue", "removeProperty", "item"];
const METHODS_PERF: &[&str] = &["now", "mark", "measure", "getEntriesByName", "getEntriesByType", "clearMarks", "clearMeasures"];
const METHODS_OBSERVER: &[&str] = &["observe", "unobserve", "disconnect", "takeRecords"];
const METHODS_READABLE_STREAM: &[&str] = &["getReader", "cancel", "tee", "pipeThrough", "pipeTo"];
const METHODS_RS_CTRL: &[&str] = &["enqueue", "close", "error"];
const METHODS_RS_READER: &[&str] = &["read", "releaseLock", "cancel"];
const METHODS_FONT_FACE_SET: &[&str] = &["add", "delete", "clear", "has", "check", "load"];
const METHODS_ARRAY_BUF: &[&str] = &["slice"];
const METHODS_TYPED_ARR: &[&str] = &[
    "slice", "subarray", "set", "forEach", "map", "filter", "reduce",
    "indexOf", "includes", "join", "fill", "at", "Symbol(Symbol.iterator)",
];
const METHODS_DATA_VIEW: &[&str] = &[
    "getInt8", "getUint8", "getInt16", "getUint16", "getInt32", "getUint32",
    "getFloat32", "getFloat64", "getBigInt64", "getBigUint64",
    "setInt8", "setUint8", "setInt16", "setUint16", "setInt32", "setUint32",
    "setFloat32", "setFloat64", "setBigInt64", "setBigUint64",
];
const METHODS_BLOB: &[&str] = &["text", "arrayBuffer", "bytes", "slice", "stream"];
const METHODS_FORM_DATA: &[&str] = &[
    "append", "set", "get", "getAll", "has", "delete",
    "entries", "keys", "values", "forEach", "Symbol(Symbol.iterator)",
];
const METHODS_DOM_PARSER: &[&str] = &["parseFromString"];
const METHODS_XML_SERIALIZER: &[&str] = &["serializeToString"];
const METHODS_DOM_RECT: &[&str] = &["toJSON"];
const METHODS_RANGE: &[&str] = &[
    "setStart", "setEnd", "setStartBefore", "setStartAfter", "setEndBefore", "setEndAfter",
    "collapse", "selectNode", "selectNodeContents", "cloneRange", "deleteContents",
    "extractContents", "createContextualFragment", "getBoundingClientRect", "getClientRects",
];
const METHODS_INTL_FMT: &[&str] = &["format", "formatToParts", "resolvedOptions"];
const METHODS_FONT_FACE: &[&str] = &["load"];
const METHODS_FILE_READER: &[&str] = &[
    "readAsText", "readAsArrayBuffer", "readAsDataURL", "abort",
    "addEventListener", "removeEventListener", "dispatchEvent",
];
const METHODS_OFFSCREEN_CANVAS: &[&str] = &[
    "getContext", "convertToBlob", "transferToImageBitmap",
    "addEventListener", "removeEventListener", "dispatchEvent",
];
const METHODS_WRITABLE_STREAM: &[&str] = &["getWriter", "abort", "close"];
const METHODS_WEAK_MAP: &[&str] = &["get", "set", "has", "delete"];
const METHODS_WEAK_REF: &[&str] = &["deref"];
const METHODS_WEAK_SET: &[&str] = &["add", "has", "delete"];
const METHODS_WEBSOCKET: &[&str] = &["send", "close", "addEventListener", "removeEventListener", "dispatchEvent"];
const METHODS_RESPONSE: &[&str] = &["text", "json", "arrayBuffer", "bytes", "blob", "clone"];
const METHODS_HISTORY: &[&str] = &["pushState", "replaceState", "back", "forward", "go"];
const METHODS_TRUSTED_TYPES: &[&str] = &["createPolicy", "isHTML", "isScript", "isScriptURL", "getAttributeType", "getPropertyType"];
const METHODS_TRUSTED_POLICY: &[&str] = &["createHTML", "createScript", "createScriptURL"];
const METHODS_TRUSTED_VALUE: &[&str] = &["toString", "valueOf", "toJSON"];
const METHODS_SHADOW_ROOT: &[&str] = &["getElementById", "querySelector", "querySelectorAll"];
const METHODS_HTML_SLOT: &[&str] = &["assignedNodes", "assignedElements"];
const METHODS_REQUEST: &[&str] = &["text", "json", "arrayBuffer", "bytes", "blob", "clone"];
const METHODS_MEDIA_SOURCE: &[&str] = &[
    "addSourceBuffer", "removeSourceBuffer", "endOfStream",
    "setLiveSeekableRange", "clearLiveSeekableRange",
    "addEventListener", "removeEventListener", "dispatchEvent",
];
const METHODS_SOURCE_BUFFER: &[&str] = &[
    "appendBuffer", "abort", "remove",
    "addEventListener", "removeEventListener", "dispatchEvent",
];
const METHODS_CSS_STYLE_SHEET: &[&str] = &["replaceSync", "replace", "insertRule", "deleteRule"];
const METHODS_MESSAGE_PORT: &[&str] = &[
    "postMessage", "start", "close",
    "addEventListener", "removeEventListener", "dispatchEvent",
];
const METHODS_ANIMATION: &[&str] = &[
    "cancel", "finish", "pause", "play", "reverse",
    "updatePlaybackRate", "persist", "commitStyles",
    "addEventListener", "removeEventListener", "dispatchEvent",
];

const WEBAPI_CTORS: &[WebApiCtorDesc] = &[
    WebApiCtorDesc { global_name: "EventTarget", internal_tag: CLS_EVENT_TARGET, parent_global: None, hook_name: "\x01ctor_event_target", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "EventTarget")), proto_methods: METHODS_EVENT_TARGET },
    WebApiCtorDesc { global_name: "Node", internal_tag: CLS_NODE, parent_global: Some("EventTarget"), hook_name: "\x01ctor_node", argc: 0, check_absent: false, subclass_only: true, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "Node")), proto_methods: METHODS_NODE },
    WebApiCtorDesc { global_name: "Element", internal_tag: CLS_ELEMENT, parent_global: Some("Node"), hook_name: "\x01ctor_element", argc: 0, check_absent: false, subclass_only: true, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "Element")), proto_methods: METHODS_ELEMENT },
    WebApiCtorDesc { global_name: "HTMLElement", internal_tag: CLS_HTML_ELEMENT, parent_global: Some("Element"), hook_name: "\x01ctor_html_element", argc: 0, check_absent: false, subclass_only: true, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "HTMLElement")), proto_methods: METHODS_HTML_ELEMENT },
    WebApiCtorDesc { global_name: "DocumentFragment", internal_tag: CLS_DOCUMENT_FRAGMENT, parent_global: Some("Node"), hook_name: "\x01ctor_doc_frag", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "DocumentFragment")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ShadowRoot", internal_tag: CLS_SHADOW_ROOT, parent_global: Some("DocumentFragment"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_SHADOW_ROOT },
    WebApiCtorDesc { global_name: "CharacterData", internal_tag: CLS_CHARACTER_DATA, parent_global: Some("Node"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_CHARACTER_DATA },
    WebApiCtorDesc { global_name: "Text", internal_tag: CLS_TEXT, parent_global: Some("CharacterData"), hook_name: "\x01ctor_text", argc: 1, check_absent: false, subclass_only: false, init: Some(init_char_data_text), proto_methods: &[] },
    WebApiCtorDesc { global_name: "Comment", internal_tag: CLS_COMMENT, parent_global: Some("CharacterData"), hook_name: "\x01ctor_comment", argc: 1, check_absent: false, subclass_only: false, init: Some(init_char_data_comment), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CDATASection", internal_tag: CLS_CDATA_SECTION, parent_global: Some("CharacterData"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "ProcessingInstruction", internal_tag: CLS_PROC_INSTR, parent_global: Some("CharacterData"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Attr", internal_tag: CLS_ATTR, parent_global: Some("Node"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "TreeWalker", internal_tag: CLS_TREE_WALKER, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &["nextNode", "previousNode", "parentNode", "firstChild", "lastChild", "previousSibling", "nextSibling"] },
    WebApiCtorDesc { global_name: "HTMLSlotElement", internal_tag: CLS_HTML_SLOT_EL, parent_global: Some("HTMLElement"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_HTML_SLOT },
    WebApiCtorDesc { global_name: "HTMLTemplateElement", internal_tag: CLS_HTML_TEMPLATE_EL, parent_global: Some("HTMLElement"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Document", internal_tag: CLS_DOCUMENT, parent_global: Some("Node"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_DOCUMENT },
    WebApiCtorDesc { global_name: "HTMLDocument", internal_tag: CLS_HTML_DOCUMENT, parent_global: Some("Document"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Window", internal_tag: CLS_WINDOW, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_WINDOW },
    WebApiCtorDesc { global_name: "CustomElementRegistry", internal_tag: CLS_CUSTOM_ELEMENT_REGISTRY, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_CUSTOM_ELEM_REG },
    WebApiCtorDesc { global_name: "customElements", internal_tag: CLS_CUSTOM_ELEMENTS, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Headers", internal_tag: CLS_HEADERS, parent_global: None, hook_name: "\x01ctor_headers", argc: 1, check_absent: false, subclass_only: false, init: Some(init_headers_obj), proto_methods: METHODS_HEADERS },
    WebApiCtorDesc { global_name: "DOMTokenList", internal_tag: CLS_DOM_TOKEN_LIST, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_DOM_TOKEN_LIST },
    WebApiCtorDesc { global_name: "MediaQueryList", internal_tag: CLS_MEDIA_QUERY_LIST, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "localStorage", internal_tag: CLS_LOCAL_STORAGE, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "sessionStorage", internal_tag: CLS_SESSION_STORAGE, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Storage", internal_tag: CLS_STORAGE, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_STORAGE },
    WebApiCtorDesc { global_name: "HTMLMediaElement", internal_tag: CLS_HTML_MEDIA_ELEMENT, parent_global: Some("HTMLElement"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_HTML_MEDIA },
    WebApiCtorDesc { global_name: "performance", internal_tag: CLS_PERFORMANCE, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_PERF },
    WebApiCtorDesc { global_name: "URL", internal_tag: CLS_URL, parent_global: None, hook_name: "\x01ctor_url", argc: 2, check_absent: false, subclass_only: false, init: Some(|vm, inst, args, _| init_url_obj(vm, inst, args)), proto_methods: METHODS_URL },
    WebApiCtorDesc { global_name: "URLSearchParams", internal_tag: CLS_URL_SEARCH_PARAMS, parent_global: None, hook_name: "\x01ctor_usp", argc: 1, check_absent: false, subclass_only: false, init: Some(|vm, inst, args, _| init_usp_obj(vm, inst, args.first().copied(), None)), proto_methods: METHODS_USP },
    WebApiCtorDesc { global_name: "AbortController", internal_tag: CLS_ABORT_CONTROLLER, parent_global: None, hook_name: "\x01ctor_abort_ctrl", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_abort_ctrl(vm, inst)), proto_methods: METHODS_ABORT_CTRL },
    WebApiCtorDesc { global_name: "AbortSignal", internal_tag: CLS_ABORT_SIGNAL, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "NodeFilter", internal_tag: CLS_NODE_FILTER, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "TextEncoder", internal_tag: CLS_TEXT_ENCODER, parent_global: None, hook_name: "\x01ctor_text_enc", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_text_encoder(vm, inst)), proto_methods: METHODS_TEXT_ENC },
    WebApiCtorDesc { global_name: "TextDecoder", internal_tag: CLS_TEXT_DECODER, parent_global: None, hook_name: "\x01ctor_text_dec", argc: 2, check_absent: false, subclass_only: false, init: Some(|vm, inst, args, _| init_text_decoder(vm, inst, args)), proto_methods: METHODS_TEXT_DEC },
    WebApiCtorDesc { global_name: "TextEncoderStream", internal_tag: CLS_TEXT_ENC_STREAM, parent_global: None, hook_name: "\x01ctor_text_enc_stream", argc: 0, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "TextDecoderStream", internal_tag: CLS_TEXT_DEC_STREAM, parent_global: None, hook_name: "\x01ctor_text_dec_stream", argc: 2, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "XMLHttpRequest", internal_tag: CLS_XHR, parent_global: Some("EventTarget"), hook_name: "\x01ctor_xhr", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_xhr(vm, inst)), proto_methods: METHODS_XHR },
    WebApiCtorDesc { global_name: "Date", internal_tag: CLS_DATE, parent_global: None, hook_name: "\x01ctor_date", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_date(vm, inst, args)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "Event", internal_tag: CLS_EVENT, parent_global: None, hook_name: "\x01ctor_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_event_obj(vm, inst, args, false)), proto_methods: METHODS_EVENT },
    WebApiCtorDesc { global_name: "CustomEvent", internal_tag: CLS_CUSTOM_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_custom_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_event_obj(vm, inst, args, true)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "UIEvent", internal_tag: CLS_UI_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_ui_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_ui_event_obj(vm, inst, args, "UIEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "MouseEvent", internal_tag: CLS_MOUSE_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_mouse_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_ui_event_obj(vm, inst, args, "MouseEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "KeyboardEvent", internal_tag: CLS_KEYBOARD_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_keyboard_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_ui_event_obj(vm, inst, args, "KeyboardEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ReadableStream", internal_tag: CLS_READABLE_STREAM, parent_global: None, hook_name: "\x01ctor_readable_stream", argc: 2, check_absent: true, subclass_only: false, init: Some(init_readable_stream), proto_methods: METHODS_READABLE_STREAM },
    WebApiCtorDesc { global_name: "ReadableStreamDefaultController", internal_tag: CLS_RS_CONTROLLER, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_RS_CTRL },
    WebApiCtorDesc { global_name: "ReadableStreamDefaultReader", internal_tag: CLS_RS_READER, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_RS_READER },
    WebApiCtorDesc { global_name: "FontFaceSet", internal_tag: CLS_FONT_FACE_SET, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_FONT_FACE_SET },
    WebApiCtorDesc { global_name: "ResizeObserver", internal_tag: CLS_RESIZE_OBSERVER, parent_global: None, hook_name: "\x01ctor_resize_observer", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "ResizeObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "MutationObserver", internal_tag: CLS_MUTATION_OBSERVER, parent_global: None, hook_name: "\x01ctor_mutation_observer", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "MutationObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "IntersectionObserver", internal_tag: CLS_INTERSECTION_OBSERVER, parent_global: None, hook_name: "\x01ctor_intersection_observer", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "IntersectionObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "DOMStringMap", internal_tag: CLS_DOM_STRING_MAP, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "CSSStyleDeclaration", internal_tag: CLS_CSS_STYLE_DECL, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_CSS_STYLE },
    WebApiCtorDesc { global_name: "HTMLScriptElement", internal_tag: CLS_HTML_SCRIPT_EL, parent_global: Some("HTMLElement"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "ArrayBuffer", internal_tag: CLS_ARRAY_BUFFER, parent_global: None, hook_name: "\x01ctor_array_buffer", argc: 1, check_absent: true, subclass_only: false, init: Some(init_array_buffer), proto_methods: METHODS_ARRAY_BUF },
    WebApiCtorDesc { global_name: "Float32Array", internal_tag: CLS_F32_ARR, parent_global: None, hook_name: "\x01ctor_ta_f32", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Float32Array", 4)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Float64Array", internal_tag: CLS_F64_ARR, parent_global: None, hook_name: "\x01ctor_ta_f64", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Float64Array", 8)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Int32Array", internal_tag: CLS_I32_ARR, parent_global: None, hook_name: "\x01ctor_ta_i32", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Int32Array", 4)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Uint32Array", internal_tag: CLS_U32_ARR, parent_global: None, hook_name: "\x01ctor_ta_u32", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Uint32Array", 4)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Int16Array", internal_tag: CLS_I16_ARR, parent_global: None, hook_name: "\x01ctor_ta_i16", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Int16Array", 2)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Uint16Array", internal_tag: CLS_U16_ARR, parent_global: None, hook_name: "\x01ctor_ta_u16", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Uint16Array", 2)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Int8Array", internal_tag: CLS_I8_ARR, parent_global: None, hook_name: "\x01ctor_ta_i8", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Int8Array", 1)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Uint8ClampedArray", internal_tag: CLS_U8C_ARR, parent_global: None, hook_name: "\x01ctor_ta_u8c", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Uint8ClampedArray", 1)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "WeakMap", internal_tag: CLS_WEAK_MAP, parent_global: None, hook_name: "\x01ctor_weak_map", argc: 1, check_absent: true, subclass_only: false, init: Some(init_weak_map), proto_methods: METHODS_WEAK_MAP },
    WebApiCtorDesc { global_name: "WeakRef", internal_tag: CLS_WEAK_REF, parent_global: None, hook_name: "\x01ctor_weak_ref", argc: 1, check_absent: true, subclass_only: false, init: Some(init_weak_ref), proto_methods: METHODS_WEAK_REF },
    WebApiCtorDesc { global_name: "WeakSet", internal_tag: CLS_WEAK_SET, parent_global: None, hook_name: "\x01ctor_weak_set", argc: 1, check_absent: true, subclass_only: false, init: Some(init_weak_set), proto_methods: METHODS_WEAK_SET },
    WebApiCtorDesc { global_name: "WebSocket", internal_tag: CLS_WEBSOCKET, parent_global: Some("EventTarget"), hook_name: "\x01ctor_websocket", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_websocket_obj(vm, inst, args)), proto_methods: METHODS_WEBSOCKET },
    WebApiCtorDesc { global_name: "Response", internal_tag: CLS_RESPONSE, parent_global: None, hook_name: "\x01ctor_response", argc: 2, check_absent: true, subclass_only: false, init: Some(init_response_obj), proto_methods: METHODS_RESPONSE },
    WebApiCtorDesc { global_name: "Request", internal_tag: CLS_REQUEST, parent_global: None, hook_name: "\x01ctor_request", argc: 2, check_absent: true, subclass_only: false, init: Some(init_request_obj), proto_methods: METHODS_REQUEST },
    WebApiCtorDesc { global_name: "MediaSource", internal_tag: CLS_MEDIA_SOURCE, parent_global: Some("EventTarget"), hook_name: "\x01ctor_media_source", argc: 0, check_absent: true, subclass_only: false, init: Some(init_media_source_obj), proto_methods: METHODS_MEDIA_SOURCE },
    WebApiCtorDesc { global_name: "SourceBuffer", internal_tag: CLS_SOURCE_BUFFER, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_SOURCE_BUFFER },
    WebApiCtorDesc { global_name: "CSSStyleSheet", internal_tag: CLS_CSS_STYLE_SHEET, parent_global: None, hook_name: "\x01ctor_css_style_sheet", argc: 1, check_absent: true, subclass_only: false, init: Some(init_css_style_sheet_obj), proto_methods: METHODS_CSS_STYLE_SHEET },
    WebApiCtorDesc { global_name: "History", internal_tag: CLS_HISTORY, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_HISTORY },
    WebApiCtorDesc { global_name: "TrustedTypePolicyFactory", internal_tag: CLS_TRUSTED_TYPES, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_TYPES },
    WebApiCtorDesc { global_name: "TrustedTypePolicy", internal_tag: CLS_TRUSTED_POLICY, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_POLICY },
    WebApiCtorDesc { global_name: "TrustedHTML", internal_tag: CLS_TRUSTED_HTML, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_VALUE },
    WebApiCtorDesc { global_name: "TrustedScript", internal_tag: CLS_TRUSTED_SCRIPT, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_VALUE },
    WebApiCtorDesc { global_name: "TrustedScriptURL", internal_tag: CLS_TRUSTED_SCRIPT_URL, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_VALUE },
    WebApiCtorDesc { global_name: "MessageChannel", internal_tag: CLS_MESSAGE_CHANNEL, parent_global: None, hook_name: "\x01ctor_message_channel", argc: 0, check_absent: true, subclass_only: false, init: Some(|vm, inst, _, _| init_message_channel(vm, inst)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "MessagePort", internal_tag: CLS_MESSAGE_PORT, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_MESSAGE_PORT },
    WebApiCtorDesc { global_name: "Animation", internal_tag: CLS_ANIMATION, parent_global: Some("EventTarget"), hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_ANIMATION },
    WebApiCtorDesc { global_name: "DataView", internal_tag: CLS_DATA_VIEW, parent_global: None, hook_name: "\x01ctor_data_view", argc: 3, check_absent: true, subclass_only: false, init: Some(init_data_view), proto_methods: METHODS_DATA_VIEW },
    WebApiCtorDesc { global_name: "BigInt64Array", internal_tag: CLS_BI64_ARR, parent_global: None, hook_name: "\x01ctor_ta_bi64", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "BigInt64Array", 8)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "BigUint64Array", internal_tag: CLS_BU64_ARR, parent_global: None, hook_name: "\x01ctor_ta_bu64", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "BigUint64Array", 8)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Blob", internal_tag: CLS_BLOB, parent_global: None, hook_name: "\x01ctor_blob", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_blob_obj(vm, i, a, false)), proto_methods: METHODS_BLOB },
    WebApiCtorDesc { global_name: "File", internal_tag: CLS_FILE, parent_global: Some("Blob"), hook_name: "\x01ctor_file", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_blob_obj(vm, i, a, true)), proto_methods: METHODS_BLOB },
    WebApiCtorDesc { global_name: "FormData", internal_tag: CLS_FORM_DATA, parent_global: None, hook_name: "\x01ctor_form_data", argc: 1, check_absent: true, subclass_only: false, init: Some(init_form_data_obj), proto_methods: METHODS_FORM_DATA },
    WebApiCtorDesc { global_name: "DOMParser", internal_tag: CLS_DOM_PARSER, parent_global: None, hook_name: "\x01ctor_dom_parser", argc: 0, check_absent: true, subclass_only: false, init: Some(|vm, i, _, _| init_tagged_obj(vm, i, "DOMParser")), proto_methods: METHODS_DOM_PARSER },
    WebApiCtorDesc { global_name: "XMLSerializer", internal_tag: CLS_XML_SERIALIZER, parent_global: None, hook_name: "\x01ctor_xml_serializer", argc: 0, check_absent: true, subclass_only: false, init: Some(|vm, i, _, _| init_tagged_obj(vm, i, "XMLSerializer")), proto_methods: METHODS_XML_SERIALIZER },
    WebApiCtorDesc { global_name: "DOMException", internal_tag: CLS_DOM_EXCEPTION, parent_global: None, hook_name: "\x01ctor_dom_exception", argc: 2, check_absent: true, subclass_only: false, init: Some(init_dom_exception_obj), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DOMRectReadOnly", internal_tag: CLS_DOM_RECT_RO, parent_global: None, hook_name: "\x01ctor_dom_rect_ro", argc: 4, check_absent: true, subclass_only: false, init: Some(init_dom_rect_obj), proto_methods: METHODS_DOM_RECT },
    WebApiCtorDesc { global_name: "DOMRect", internal_tag: CLS_DOM_RECT, parent_global: Some("DOMRectReadOnly"), hook_name: "\x01ctor_dom_rect", argc: 4, check_absent: true, subclass_only: false, init: Some(init_dom_rect_obj), proto_methods: METHODS_DOM_RECT },
    WebApiCtorDesc { global_name: "DOMMatrixReadOnly", internal_tag: CLS_DOM_MATRIX_RO, parent_global: None, hook_name: "\x01ctor_dom_matrix_ro", argc: 1, check_absent: true, subclass_only: false, init: Some(init_dom_matrix_obj), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DOMMatrix", internal_tag: CLS_DOM_MATRIX, parent_global: Some("DOMMatrixReadOnly"), hook_name: "\x01ctor_dom_matrix", argc: 1, check_absent: true, subclass_only: false, init: Some(init_dom_matrix_obj), proto_methods: &[] },
    WebApiCtorDesc { global_name: "Range", internal_tag: CLS_RANGE, parent_global: None, hook_name: "\x01ctor_range", argc: 0, check_absent: true, subclass_only: false, init: Some(init_range_obj), proto_methods: METHODS_RANGE },
    WebApiCtorDesc { global_name: "PerformanceObserver", internal_tag: CLS_PERF_OBSERVER, parent_global: None, hook_name: "\x01ctor_perf_observer", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "PerformanceObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "PerformanceEntry", internal_tag: CLS_PERF_ENTRY, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "WritableStream", internal_tag: CLS_WRITABLE_STREAM, parent_global: None, hook_name: "\x01ctor_writable_stream", argc: 2, check_absent: true, subclass_only: false, init: Some(init_writable_stream), proto_methods: METHODS_WRITABLE_STREAM },
    WebApiCtorDesc { global_name: "TransformStream", internal_tag: CLS_TRANSFORM_STREAM, parent_global: None, hook_name: "\x01ctor_transform_stream", argc: 3, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CompressionStream", internal_tag: CLS_COMPRESSION_STREAM, parent_global: None, hook_name: "\x01ctor_compression_stream", argc: 1, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DecompressionStream", internal_tag: CLS_DECOMPRESSION_STREAM, parent_global: None, hook_name: "\x01ctor_decompression_stream", argc: 1, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "FileReader", internal_tag: CLS_FILE_READER, parent_global: Some("EventTarget"), hook_name: "\x01ctor_file_reader", argc: 0, check_absent: true, subclass_only: false, init: Some(init_file_reader_obj), proto_methods: METHODS_FILE_READER },
    WebApiCtorDesc { global_name: "OffscreenCanvas", internal_tag: CLS_OFFSCREEN_CANVAS, parent_global: Some("EventTarget"), hook_name: "\x01ctor_offscreen_canvas", argc: 2, check_absent: true, subclass_only: false, init: Some(init_offscreen_canvas_obj), proto_methods: METHODS_OFFSCREEN_CANVAS },
    WebApiCtorDesc { global_name: "FontFace", internal_tag: CLS_FONT_FACE, parent_global: None, hook_name: "\x01ctor_font_face", argc: 3, check_absent: true, subclass_only: false, init: Some(init_font_face_obj), proto_methods: METHODS_FONT_FACE },
    WebApiCtorDesc { global_name: "CSS", internal_tag: CLS_CSS, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Intl", internal_tag: CLS_INTL, parent_global: None, hook_name: "\x01illegal_ctor", argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "ErrorEvent", internal_tag: CLS_ERROR_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_error_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "ErrorEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "FocusEvent", internal_tag: CLS_FOCUS_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_focus_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_ui_event_obj(vm, i, a, "FocusEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "PointerEvent", internal_tag: CLS_POINTER_EVENT, parent_global: Some("MouseEvent"), hook_name: "\x01ctor_pointer_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_ui_event_obj(vm, i, a, "PointerEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "InputEvent", internal_tag: CLS_INPUT_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_input_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_ui_event_obj(vm, i, a, "InputEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "WheelEvent", internal_tag: CLS_WHEEL_EVENT, parent_global: Some("MouseEvent"), hook_name: "\x01ctor_wheel_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_ui_event_obj(vm, i, a, "WheelEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "TouchEvent", internal_tag: CLS_TOUCH_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_touch_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_ui_event_obj(vm, i, a, "TouchEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "TransitionEvent", internal_tag: CLS_TRANSITION_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_transition_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "TransitionEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "AnimationEvent", internal_tag: CLS_ANIMATION_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_animation_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "AnimationEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "HashChangeEvent", internal_tag: CLS_HASHCHANGE_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_hashchange_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "HashChangeEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "PopStateEvent", internal_tag: CLS_POPSTATE_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_popstate_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "PopStateEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "MessageEvent", internal_tag: CLS_MESSAGE_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_message_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "MessageEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "PromiseRejectionEvent", internal_tag: CLS_PROM_REJ_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_prom_rej_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "PromiseRejectionEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ProgressEvent", internal_tag: CLS_PROGRESS_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_progress_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "ProgressEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ClipboardEvent", internal_tag: CLS_CLIPBOARD_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_clipboard_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "ClipboardEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CloseEvent", internal_tag: CLS_CLOSE_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_close_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "CloseEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "StorageEvent", internal_tag: CLS_STORAGE_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_storage_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_subclass(vm, i, a, "StorageEvent")), proto_methods: &[] },
];

const GLOBAL_FN_DESCS: &[GlobalFnDesc] = &[
    GlobalFnDesc { global_name: "requestAnimationFrame", hook_name: "\x01raf", argc: 1 },
    GlobalFnDesc { global_name: "cancelAnimationFrame", hook_name: "\x01cancel_raf", argc: 1 },
    GlobalFnDesc { global_name: "requestIdleCallback", hook_name: "\x01ric", argc: 1 },
    GlobalFnDesc { global_name: "cancelIdleCallback", hook_name: "\x01cancel_raf", argc: 1 },
    GlobalFnDesc { global_name: "setInterval", hook_name: "\x01set_interval", argc: 2 },
    GlobalFnDesc { global_name: "decodeURI", hook_name: "\x01decode_uri", argc: 1 },
    GlobalFnDesc { global_name: "encodeURI", hook_name: "\x01encode_uri", argc: 1 },
    GlobalFnDesc { global_name: "atob", hook_name: "\x01atob", argc: 1 },
    GlobalFnDesc { global_name: "btoa", hook_name: "\x01btoa", argc: 1 },
    GlobalFnDesc { global_name: "matchMedia", hook_name: "\x01match_media", argc: 1 },
    GlobalFnDesc { global_name: "getComputedStyle", hook_name: "\x01get_computed_style", argc: 1 },
];

const WEBAPI_KINDS: &[WebApiKindDesc] = &[
    WebApiKindDesc { kind: "URL", call: |vm, _r, oid, n, _a, _d| call_url_method(vm, oid, n) },
    WebApiKindDesc { kind: "URLSearchParams", call: |vm, _r, oid, n, a, d| call_usp_method(vm, oid, n, a, d) },
    WebApiKindDesc { kind: "Headers", call: call_headers_method },
    WebApiKindDesc { kind: "AbortController", call: |vm, _r, oid, n, a, d| call_abort_ctrl_method(vm, oid, n, a, d) },
    WebApiKindDesc { kind: "AbortSignal", call: |vm, _r, oid, n, a, _d| call_abort_signal_method(vm, oid, n, a) },
    WebApiKindDesc { kind: "TextEncoder", call: |vm, _r, _o, n, a, _d| call_text_encoder_method(vm, n, a) },
    WebApiKindDesc { kind: "TextDecoder", call: |vm, _r, oid, n, a, _d| call_text_decoder_method(vm, oid, n, a) },
    WebApiKindDesc { kind: "XMLHttpRequest", call: |vm, recv, oid, n, a, d| call_xhr_method(vm, recv, oid, n, a, d) },
    WebApiKindDesc { kind: "Date", call: call_date_ms_method },
    WebApiKindDesc { kind: "DOMTokenList", call: |vm, r, oid, n, a, d| call_dom_token_list_method(vm, r, oid, n, a, d) },
    WebApiKindDesc { kind: "Event", call: call_event_method },
    WebApiKindDesc { kind: "ReadableStream", call: call_readable_stream_method },
    WebApiKindDesc { kind: "ReadableStreamDefaultController", call: call_rs_controller_method },
    WebApiKindDesc { kind: "ReadableStreamDefaultReader", call: call_rs_reader_method },
    WebApiKindDesc { kind: "FontFaceSet", call: call_font_face_set_method },
    WebApiKindDesc { kind: "Observer", call: call_observer_method },
    WebApiKindDesc { kind: "MediaQueryList", call: call_inert_event_target_method },
    WebApiKindDesc { kind: "CSSStyleDeclaration", call: call_css_style_method },
    WebApiKindDesc { kind: "HTMLScriptElement", call: call_html_script_method },
    WebApiKindDesc { kind: "HTMLElement", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Element", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Node", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "EventTarget", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "DocumentFragment", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "ShadowRoot", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Text", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Comment", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "DOMImplementation", call: call_dom_implementation_method },
    WebApiKindDesc { kind: "HTMLDocument", call: call_html_document_method },
    WebApiKindDesc { kind: "TreeWalker", call: call_tree_walker_method },
    WebApiKindDesc { kind: "ArrayBuffer", call: call_array_buffer_method },
    WebApiKindDesc { kind: "TypedArray", call: call_typed_array_method },
    WebApiKindDesc { kind: "WeakMap", call: call_weak_map_method },
    WebApiKindDesc { kind: "WeakRef", call: call_weak_ref_method },
    WebApiKindDesc { kind: "WeakSet", call: call_weak_set_method },
    WebApiKindDesc { kind: "WebSocket", call: call_websocket_method },
    WebApiKindDesc { kind: "Response", call: call_response_method },
    WebApiKindDesc { kind: "Request", call: call_request_method },
    WebApiKindDesc { kind: "MediaSource", call: call_media_source_method },
    WebApiKindDesc { kind: "SourceBuffer", call: call_source_buffer_method },
    WebApiKindDesc { kind: "CSSStyleSheet", call: call_css_style_sheet_method },
    WebApiKindDesc { kind: "History", call: call_history_method },
    WebApiKindDesc { kind: "TrustedTypePolicyFactory", call: call_trusted_types_method },
    WebApiKindDesc { kind: "TrustedTypePolicy", call: call_trusted_policy_method },
    WebApiKindDesc { kind: "TrustedHTML", call: call_trusted_value_method },
    WebApiKindDesc { kind: "TrustedScript", call: call_trusted_value_method },
    WebApiKindDesc { kind: "TrustedScriptURL", call: call_trusted_value_method },
    WebApiKindDesc { kind: "MessageChannel", call: call_message_channel_method },
    WebApiKindDesc { kind: "MessagePort", call: call_message_port_method },
    WebApiKindDesc { kind: "Animation", call: call_animation_method },
    WebApiKindDesc { kind: "DataView", call: call_data_view_method },
    WebApiKindDesc { kind: "Blob", call: call_blob_method },
    WebApiKindDesc { kind: "FormData", call: call_form_data_method },
    WebApiKindDesc { kind: "DOMParser", call: call_dom_parser_method },
    WebApiKindDesc { kind: "XMLSerializer", call: call_xml_serializer_method },
    WebApiKindDesc { kind: "DOMRect", call: call_dom_rect_method },
    WebApiKindDesc { kind: "Range", call: call_range_method },
    WebApiKindDesc { kind: "WritableStream", call: call_writable_stream_method },
    WebApiKindDesc { kind: "WritableStreamDefaultWriter", call: call_writable_writer_method },
    WebApiKindDesc { kind: "FileReader", call: call_file_reader_method },
    WebApiKindDesc { kind: "OffscreenCanvas", call: call_offscreen_canvas_method },
    WebApiKindDesc { kind: "FontFace", call: call_font_face_method },
    WebApiKindDesc { kind: "IntlFormatter", call: call_intl_fmt_method },
];

pub(crate) fn install_web_apis(vm: &mut RegVm) {
    let marker = vm.syms.intern("\x01webapis_installed");
    if vm.globals.contains_key(&marker) {
        return;
    }
    vm.globals.insert(marker, JsWord::TRUE);

    let now = unix_epoch_ms();
    let epoch_sym = vm.syms.intern(KEY_PERF_EPOCH);
    let last_sym = vm.syms.intern(KEY_PERF_LAST);
    vm.globals.insert(epoch_sym, JsWord::from_f64(now));
    vm.globals.insert(last_sym, JsWord::from_f64(0.0));

    let sys_cid = ensure_sys_dispatch_class(vm);
    let illegal_pid = push_ctor_proto(vm, "\x01illegal_ctor", 0);

    for desc in WEBAPI_CTORS {
        if desc.check_absent {
            let gsym = vm.syms.intern(desc.global_name);
            if vm.globals.contains_key(&gsym) {
                continue;
            }
        }
        let pid = if desc.hook_name == "\x01illegal_ctor" {
            illegal_pid
        } else {
            push_ctor_proto(vm, desc.hook_name, desc.argc)
        };
        let parent = desc.parent_global.or_else(|| webidl_table::dag_parent(desc.global_name));
        register_class_global(vm, desc.global_name, desc.internal_tag, parent, Some(pid));
    }

    for &(iface, parent) in webidl_table::WEBIDL_DAG {
        if vm.syms.get(iface).is_some_and(|s| vm.globals.contains_key(&s)) {
            continue;
        }
        let tag = format!("\x01{iface}");
        register_class_global(vm, iface, &tag, parent, Some(illegal_pid));
    }

    for fdesc in GLOBAL_FN_DESCS {
        if vm.syms.get(fdesc.global_name).is_some_and(|s| vm.globals.contains_key(&s)) {
            continue;
        }
        let pid = push_global_fn_proto(vm, sys_cid, fdesc.hook_name, fdesc.argc);
        install_closure_global(vm, fdesc.global_name, pid);
    }
}

fn ensure_sys_dispatch_class(vm: &mut RegVm) -> u32 {
    let sym = vm.syms.intern(CLS_SYS_DISPATCH);
    if let Some(cid) = vm.globals.get(&sym).and_then(|w| w.as_class_id()) {
        return cid;
    }
    let cid = vm.classes.len() as u32;
    vm.classes.push(ClassSpec {
        name: sym,
        parent_name: None,
        ctor_proto: None,
        methods: Vec::new(),
        static_methods: Vec::new(),
        static_fields_init: None,
    });
    vm.globals.insert(sym, JsWord::from_class_id(cid));
    cid
}

fn register_class_global(
    vm: &mut RegVm,
    global_name: &str,
    internal_tag: &str,
    parent_global: Option<&str>,
    ctor_proto: Option<u32>,
) {
    let gsym = vm.syms.intern(global_name);
    if vm.globals.contains_key(&gsym) {
        return;
    }
    let tag_sym = vm.syms.intern(internal_tag);
    let parent_name = parent_global.map(|p| vm.syms.intern(p));
    let cid = vm.classes.len() as u32;
    vm.classes.push(ClassSpec {
        name: tag_sym,
        parent_name,
        ctor_proto,
        methods: Vec::new(),
        static_methods: Vec::new(),
        static_fields_init: None,
    });
    vm.globals.insert(gsym, JsWord::from_class_id(cid));
}

fn push_hook_proto(vm: &mut RegVm, sys_cid: Option<u32>, hook_name: &str, param_count: u8) -> u32 {
    let sym = vm.syms.intern(hook_name);
    let (ops, consts) = match sys_cid {
        Some(cid) => {
            let dst = param_count.saturating_add(1);
            (vec![Inst::abx(RegOp::LoadConst, 0, 0), Inst::abc(RegOp::CallMethod, dst, 0, 0), Inst::abc(RegOp::Return, dst, 0, 0)], vec![JsWord::from_class_id(cid)])
        }
        None => (vec![Inst::abc(RegOp::CallMethod, 7, 0, 0), Inst::abc(RegOp::Return, 0, 0, 0)], Vec::new()),
    };
    let code = RegProtoCode { ops, consts, syms: Vec::new(), call_sites: vec![CallSite { sym, argc: param_count, optional: false }], upvals: Vec::new(), param_count, is_async: false, owner_class: None };
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    pid
}

fn push_ctor_proto(vm: &mut RegVm, hook_name: &str, param_count: u8) -> u32 {
    push_hook_proto(vm, None, hook_name, param_count)
}

fn push_global_fn_proto(vm: &mut RegVm, sys_cid: u32, hook_name: &str, param_count: u8) -> u32 {
    push_hook_proto(vm, Some(sys_cid), hook_name, param_count)
}

fn install_closure_global(vm: &mut RegVm, name: &str, proto_id: u32) {
    let sym = vm.syms.intern(name);
    if vm.globals.contains_key(&sym) {
        return;
    }
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: Vec::new(), props_obj: None });
    vm.globals.insert(sym, JsWord::from_func_id(fid));
}

pub(crate) fn is_singleton_class(vm: &RegVm, cid: u32) -> bool {
    let Some(cls) = vm.classes.get(cid as usize) else {
        return false;
    };
    matches!(
        vm.syms.resolve(cls.name),
        CLS_LOCAL_STORAGE
            | CLS_SESSION_STORAGE
            | CLS_PERFORMANCE
            | CLS_SYS_DISPATCH
            | CLS_NODE_FILTER
            | CLS_CUSTOM_ELEMENTS
            | CLS_CSS
            | CLS_INTL
    )
}

pub(crate) fn webapi_class_method_name(vm: &RegVm, cid: u32, name: &str) -> Option<&'static str> {
    let norm = crate::reg_intrinsics::normalize_builtin_method_name(name);
    let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name))?;
    if matches!(tag, CLS_INTL_DTF | CLS_INTL_NF) {
        return METHODS_INTL_FMT.iter().find(|&&m| m == norm).copied();
    }
    let desc = WEBAPI_CTORS.iter().find(|d| d.internal_tag == tag)?;
    desc.proto_methods.iter().find(|&&m| m == norm).copied()
}

pub(crate) fn webapi_instanceof(vm: &RegVm, lhs: JsWord, target_cid: u32) -> bool {
    let Some(target_tag) = vm.classes.get(target_cid as usize).map(|c| vm.syms.resolve(c.name)) else {
        return false;
    };
    let target_name = target_tag.strip_prefix('\x01').unwrap_or(target_tag);
    if lhs.as_elem_id().is_some() {
        return webidl_table::dag_inherits("HTMLElement", target_name);
    }
    if lhs.as_host() == Some(HostBuiltin::Document) {
        return webidl_table::dag_inherits("HTMLDocument", target_name);
    }
    if lhs.as_host() == Some(HostBuiltin::Window) {
        return webidl_table::dag_inherits("Window", target_name);
    }
    false
}

pub(crate) fn webapi_proto_for_non_obj(vm: &mut RegVm, target: JsWord) -> Result<Option<JsWord>, JsTrap> {
    let gname = if target.as_elem_id().is_some() {
        Some("HTMLElement")
    } else if target.as_host() == Some(HostBuiltin::Document) {
        Some("HTMLDocument")
    } else if target.as_host() == Some(HostBuiltin::Window) {
        Some("Window")
    } else {
        None
    };
    if let Some(name) = gname {
        if let Some(cid) = class_id_by_name(vm, name) {
            return vm.resolve_proto_prop_mut(JsWord::from_class_id(cid));
        }
    }
    if let Some(cid) = target.as_class_id() {
        if let Some(pw) = vm.resolve_parent_word(cid) {
            return Ok(Some(pw));
        }
    }
    Ok(None)
}

pub(crate) fn node_type_const(name: &str) -> Option<JsWord> {
    let v = match name {
        "ELEMENT_NODE" => 1,
        "ATTRIBUTE_NODE" => 2,
        "TEXT_NODE" => 3,
        "CDATA_SECTION_NODE" => 4,
        "PROCESSING_INSTRUCTION_NODE" => 7,
        "COMMENT_NODE" => 8,
        "DOCUMENT_NODE" => 9,
        "DOCUMENT_TYPE_NODE" => 10,
        "DOCUMENT_FRAGMENT_NODE" => 11,
        _ => return None,
    };
    Some(JsWord::from_int(v))
}

pub(crate) fn get_class_singleton_prop(vm: &mut RegVm, cid: u32, name: &str) -> Option<JsWord> {
    let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string())?;
    match tag.as_str() {
        CLS_NODE => node_type_const(name),
        CLS_LOCAL_STORAGE => Some(if name == "length" {
            JsWord::from_int(storage_length(vm, true))
        } else {
            storage_get_item_opt(vm, true, name).map_or(JsWord::UNDEFINED, |v| vm.alloc_str(v))
        }),
        CLS_SESSION_STORAGE => Some(if name == "length" {
            JsWord::from_int(storage_length(vm, false))
        } else {
            storage_get_item_opt(vm, false, name).map_or(JsWord::UNDEFINED, |v| vm.alloc_str(v))
        }),
        CLS_NODE_FILTER => match name {
            "SHOW_ALL" => Some(JsWord::from_int(-1)),
            "SHOW_ELEMENT" => Some(JsWord::from_int(1)),
            "SHOW_ATTRIBUTE" => Some(JsWord::from_int(2)),
            "SHOW_TEXT" => Some(JsWord::from_int(4)),
            "SHOW_CDATA_SECTION" => Some(JsWord::from_int(8)),
            "SHOW_ENTITY_REFERENCE" => Some(JsWord::from_int(16)),
            "SHOW_ENTITY" => Some(JsWord::from_int(32)),
            "SHOW_PROCESSING_INSTRUCTION" => Some(JsWord::from_int(64)),
            "SHOW_COMMENT" => Some(JsWord::from_int(128)),
            "SHOW_DOCUMENT" => Some(JsWord::from_int(256)),
            "SHOW_DOCUMENT_TYPE" => Some(JsWord::from_int(512)),
            "SHOW_DOCUMENT_FRAGMENT" => Some(JsWord::from_int(1024)),
            "SHOW_NOTATION" => Some(JsWord::from_int(2048)),
            "FILTER_ACCEPT" => Some(JsWord::from_int(1)),
            "FILTER_REJECT" => Some(JsWord::from_int(2)),
            "FILTER_SKIP" => Some(JsWord::from_int(3)),
            _ => None,
        },
        CLS_WEBSOCKET => match name {
            "CONNECTING" => Some(JsWord::from_int(0)),
            "OPEN" => Some(JsWord::from_int(1)),
            "CLOSING" => Some(JsWord::from_int(2)),
            "CLOSED" => Some(JsWord::from_int(3)),
            _ => None,
        },
        CLS_URL => match name {
            "createObjectURL" => Some(get_or_install_sys_fn(vm, KEY_URL_CREATE_OBJ_FN, "\x01url_create_object_url", 1)),
            "revokeObjectURL" => Some(get_or_install_sys_fn(vm, KEY_URL_REVOKE_OBJ_FN, "\x01url_revoke_object_url", 1)),
            _ => None,
        },
        CLS_MEDIA_SOURCE => match name {
            "isTypeSupported" => Some(get_or_install_sys_fn(vm, KEY_MS_IS_TYPE_FN, "\x01ms_is_type_supported", 1)),
            _ => None,
        },
        CLS_ARRAY_BUFFER => match name {
            "isView" => Some(get_or_install_sys_fn(vm, KEY_AB_IS_VIEW_FN, "\x01ab_is_view", 1)),
            _ => None,
        },
        CLS_F32_ARR | CLS_I32_ARR | CLS_U32_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(4)),
        CLS_F64_ARR | CLS_BI64_ARR | CLS_BU64_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(8)),
        CLS_I16_ARR | CLS_U16_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(2)),
        CLS_I8_ARR | CLS_U8C_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(1)),
        CLS_CSS => match name {
            "supports" => Some(get_or_install_sys_fn(vm, KEY_CSS_SUPPORTS_FN, "\x01css_supports", 2)),
            "escape" => Some(get_or_install_sys_fn(vm, KEY_CSS_ESCAPE_FN, "\x01css_escape", 1)),
            _ => None,
        },
        CLS_INTL => match name {
            "DateTimeFormat" => Some(get_or_install_intl_ctor(vm, KEY_INTL_DTF_CTOR, CLS_INTL_DTF, "\x01ctor_intl_dtf")),
            "NumberFormat" | "Collator" | "PluralRules" | "RelativeTimeFormat"
            | "Segmenter" | "ListFormat" | "DisplayNames" => {
                Some(get_or_install_intl_ctor(vm, KEY_INTL_NF_CTOR, CLS_INTL_NF, "\x01ctor_intl_nf"))
            }
            "getCanonicalLocales" => Some(get_or_install_sys_fn(vm, KEY_INTL_GCL_FN, "\x01intl_gcl", 1)),
            _ => None,
        },
        CLS_INTL_DTF | CLS_INTL_NF => match name {
            "supportedLocalesOf" => Some(get_or_install_sys_fn(vm, KEY_INTL_SLO_FN, "\x01intl_slo", 1)),
            _ => None,
        },
        CLS_PERF_OBSERVER => match name {
            "supportedEntryTypes" => {
                let sym = vm.syms.intern(KEY_PO_TYPES_ARR);
                if let Some(&w) = vm.globals.get(&sym) {
                    Some(w)
                } else {
                    let items: Vec<JsWord> = ["mark", "measure", "navigation", "resource"]
                        .iter()
                        .map(|s| vm.alloc_str((*s).to_string()))
                        .collect();
                    let arr = vm.alloc_arr(items).ok()?;
                    vm.globals.insert(sym, arr);
                    Some(arr)
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn get_or_install_intl_ctor(
    vm: &mut RegVm,
    cache_key: &str,
    tag: &str,
    hook_name: &str,
) -> JsWord {
    let sym = vm.syms.intern(cache_key);
    if let Some(&w) = vm.globals.get(&sym) {
        return w;
    }
    let pid = push_ctor_proto(vm, hook_name, 2);
    let tag_sym = vm.syms.intern(tag);
    let cid = vm.classes.len() as u32;
    vm.classes.push(ClassSpec {
        name: tag_sym,
        parent_name: None,
        ctor_proto: Some(pid),
        methods: Vec::new(),
        static_methods: Vec::new(),
        static_fields_init: None,
    });
    let cw = JsWord::from_class_id(cid);
    vm.globals.insert(sym, cw);
    cw
}

fn get_or_install_sys_fn(vm: &mut RegVm, cache_key: &str, hook_name: &str, argc: u8) -> JsWord {
    let sym = vm.syms.intern(cache_key);
    if let Some(&w) = vm.globals.get(&sym) {
        return w;
    }
    let sys_cid = ensure_sys_dispatch_class(vm);
    let pid = push_global_fn_proto(vm, sys_cid, hook_name, argc);
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id: pid, upvals: Vec::new(), props_obj: None });
    let fw = JsWord::from_func_id(fid);
    vm.globals.insert(sym, fw);
    fw
}

pub(crate) fn format_webapi_obj(vm: &RegVm, oid: u32) -> Option<String> {
    let kind = get_obj_str_prop(vm, oid, KEY_KIND)?;
    match kind.as_str() {
        "URL" => get_obj_str_prop(vm, oid, "href"),
        "URLSearchParams" => Some(serialize_usp_obj(vm, oid)),
        "TypedArray" => format_typed_array_str(vm, oid),
        "DOMException" => {
            let n = get_obj_str_prop(vm, oid, "name").unwrap_or_else(|| "Error".to_string());
            let m = get_obj_str_prop(vm, oid, "message").unwrap_or_default();
            Some(if m.is_empty() { n } else { format!("{n}: {m}") })
        }
        "TrustedHTML" | "TrustedScript" | "TrustedScriptURL" => {
            get_obj_str_prop(vm, oid, KEY_TT_VAL)
        }
        _ => None,
    }
}

pub(crate) fn unix_epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

pub(crate) fn performance_now_ms(vm: &mut RegVm) -> f64 {
    let now = unix_epoch_ms();
    let epoch_sym = vm.syms.intern(KEY_PERF_EPOCH);
    let last_sym = vm.syms.intern(KEY_PERF_LAST);
    let start = match vm.globals.get(&epoch_sym).and_then(|w| w.as_f64()) {
        Some(v) => v,
        None => {
            vm.globals.insert(epoch_sym, JsWord::from_f64(now));
            now
        }
    };
    let last = vm.globals.get(&last_sym).and_then(|w| w.as_f64()).unwrap_or(0.0);
    let elapsed = (now - start).max(last).max(0.0);
    vm.globals.insert(last_sym, JsWord::from_f64(elapsed));
    elapsed
}

fn unwrap_webapi_obj_proto(res: Result<JsWord, JsTrap>, name: &str) -> Result<Option<JsWord>, JsTrap> {
    match res {
        Ok(val) => Ok(Some(val)),
        Err(JsTrap::TypeError(msg))
            if is_object_proto_method(name) && msg.starts_with("unknown ") =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn try_call_webapi_class(
    vm: &mut RegVm,
    cid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let Some(tag_str) = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string()) else {
        return Ok(None);
    };
    let class_res = match tag_str.as_str() {
        CLS_LOCAL_STORAGE | CLS_STORAGE => Some(call_storage_method(vm, true, name, args)),
        CLS_SESSION_STORAGE => Some(call_storage_method(vm, false, name, args)),
        CLS_PERFORMANCE => Some(call_performance_method(vm, name, args)),
        CLS_HTML_MEDIA_ELEMENT => match name {
            "load" | "pause" => Some(Ok(JsWord::UNDEFINED)),
            "play" => Some(vm.make_resolved_promise(JsWord::UNDEFINED)),
            _ => None,
        },
        CLS_DATE => Some(if name == "now" {
            Ok(JsWord::from_f64(unix_epoch_ms().floor()))
        } else {
            Err(JsTrap::TypeError(format!("unknown Date.{name}")))
        }),
        CLS_ABORT_SIGNAL => Some(if name == "abort" {
            let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let sig = create_abort_signal(vm)?;
            fire_abort_on_signal(vm, sig, reason, doc.as_deref_mut())?;
            Ok(sig)
        } else {
            Err(JsTrap::TypeError(format!("unknown AbortSignal.{name}")))
        }),
        CLS_CUSTOM_ELEMENTS => Some(call_custom_elements_method(vm, name, args, doc.as_deref_mut())),
        CLS_URL => match name {
            "createObjectURL" => Some(url_create_object_url(vm, args)),
            "revokeObjectURL" => Some(url_revoke_object_url(vm, args)),
            _ => None,
        },
        CLS_MEDIA_SOURCE => match name {
            "isTypeSupported" => Some(Ok(JsWord::from_bool(is_mse_type_supported(vm, args.first().copied())))),
            _ => None,
        },
        CLS_ARRAY_BUFFER => match name {
            "isView" => Some(Ok(JsWord::from_bool(is_array_buffer_view(vm, args.first().copied())))),
            _ => None,
        },
        CLS_CSS => match name {
            "supports" => Some(Ok(JsWord::from_bool(css_supports_impl(vm, args)))),
            "escape" => Some(Ok(vm.alloc_str(css_escape_impl(
                &args.first().map(|&w| vm.format_word(w)).unwrap_or_default(),
            )))),
            _ => None,
        },
        CLS_INTL => match name {
            "getCanonicalLocales" => Some(intl_canonical_locales(vm, args.first().copied())),
            "DateTimeFormat" | "NumberFormat" | "Collator" | "PluralRules"
            | "RelativeTimeFormat" | "Segmenter" | "ListFormat" | "DisplayNames" => {
                Some(make_intl_formatter(vm, args, name))
            }
            _ => None,
        },
        CLS_INTL_DTF | CLS_INTL_NF => match name {
            "supportedLocalesOf" => Some(intl_supported_locales_of(vm, args.first().copied())),
            _ => None,
        },
        CLS_DOM_RECT | CLS_DOM_RECT_RO => match name {
            "fromRect" => Some(make_dom_rect_from_obj(vm, args.first().copied())),
            _ => None,
        },
        CLS_DOM_MATRIX | CLS_DOM_MATRIX_RO => match name {
            "fromMatrix" | "fromFloat32Array" | "fromFloat64Array" => {
                Some(make_dom_matrix_from_arg(vm, args.first().copied()))
            }
            _ => None,
        },
        CLS_MESSAGE_CHANNEL | CLS_MESSAGE_PORT | CLS_ANIMATION => None,
        CLS_SYS_DISPATCH => Some(dispatch_sys_call(vm, name, args, doc.as_deref_mut())),
        _ => None,
    };
    match class_res {
        Some(res) => unwrap_webapi_obj_proto(res, name),
        None => Ok(None),
    }
}

pub(crate) fn try_call_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if name == "now" {
        let is_date = vm.syms.get("Date").is_some_and(|s| vm.globals.get(&s).copied() == Some(recv));
        if is_date {
            return Ok(Some(JsWord::from_f64(unix_epoch_ms().floor())));
        }
    }
    if let Some(cid) = recv.as_class_id() {
        if let Some(res) = try_call_webapi_class(vm, cid, name, args, doc)? {
            return Ok(Some(res));
        }
        return Ok(None);
    }
    if let Some(eid) = recv.as_elem_id() {
        return try_call_elem_webapi_method(vm, recv, eid, name, args, doc);
    }
    let Some(oid) = recv.as_obj_id() else {
        return Ok(None);
    };
    if name.starts_with('\x01') {
        return Ok(Some(dispatch_ctor_hook(vm, recv, name, args, doc)?));
    }
    if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
        for desc in WEBAPI_KINDS {
            if desc.kind == kind {
                return unwrap_webapi_obj_proto((desc.call)(vm, recv, oid, name, args, doc), name);
            }
        }
        return Ok(None);
    }
    if vm.get_obj_prop_by_name(oid, "__date_ms").is_some() {
        return unwrap_webapi_obj_proto(call_date_ms_method(vm, recv, oid, name, args, doc), name);
    }
    Ok(None)
}

fn collect_assigned_nodes_flat(
    doc: &Document,
    slot_id: usize,
    flatten: bool,
    out: &mut Vec<usize>,
) {
    let mut stack: Vec<(usize, usize)> = vec![(slot_id, 0)];
    let mut steps: usize = 0;
    while let Some((nid, depth)) = stack.pop() {
        if steps >= 4096 {
            break;
        }
        steps = steps.saturating_add(1);
        let should_expand =
            depth == 0 || (flatten && crate::html_dom::dom_shadow::is_slot_element(doc, nid));
        if should_expand {
            if depth < 32 {
                for child in doc.slot_assigned_nodes(nid).into_iter().rev() {
                    stack.push((child, depth.saturating_add(1)));
                }
            }
        } else {
            out.push(nid);
        }
    }
}

fn try_call_elem_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if matches!(
        name,
        "\x01ctor_html_element" | "\x01ctor_element" | "\x01ctor_node" | "\x01ctor_event_target"
    ) {
        return Ok(Some(recv));
    }
    if name == "getContext" {
        return Ok(Some(JsWord::NULL));
    }
    if name == "animate" {
        return Ok(Some(make_animation_obj(vm, args)?));
    }
    let Some(d) = doc.as_deref_mut() else {
        return Ok(None);
    };
    let id = eid as usize;
    match name {
        "attachShadow" => {
            let mode_str = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| get_obj_str_prop(vm, o, "mode"))
                .unwrap_or_default();
            let mode = match mode_str.as_str() {
                "open" => crate::html_dom::dom_shadow::ShadowMode::Open,
                "closed" => crate::html_dom::dom_shadow::ShadowMode::Closed,
                _ => return Err(JsTrap::TypeError("attachShadow requires mode 'open' or 'closed'".to_string())),
            };
            let sr = d.attach_shadow(id, mode)?;
            return Ok(Some(JsWord::from_elem_id(sr as u32)));
        }
        "assignedNodes" | "assignedElements" => {
            let flatten = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "flatten"))
                .is_some_and(|w| vm.is_truthy(w));
            let mut nodes = Vec::new();
            collect_assigned_nodes_flat(d, id, flatten, &mut nodes);
            if name == "assignedElements" {
                nodes.retain(|&nid| d.element(nid).is_some());
            }
            let words: Vec<JsWord> = nodes.into_iter().map(|nid| JsWord::from_elem_id(nid as u32)).collect();
            return Ok(Some(vm.alloc_arr(words)?));
        }
        "getElementById" => {
            let target_id = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if target_id.is_empty() {
                return Ok(Some(JsWord::NULL));
            }
            let mut stack = vec![id];
            let mut visited: usize = 0;
            while let Some(nid) = stack.pop() {
                if visited >= 65_536 {
                    break;
                }
                visited = visited.saturating_add(1);
                if nid != id && d.element(nid).is_some_and(|e| e.id == target_id) {
                    return Ok(Some(JsWord::from_elem_id(nid as u32)));
                }
                if let Some(node) = d.node(nid) {
                    for &cid in node.children.iter().rev() {
                        stack.push(cid);
                    }
                }
            }
            return Ok(Some(JsWord::NULL));
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            let cloned = d.clone_node(id, deep)?;
            if !d.custom_elements.is_empty() {
                crate::html_dom::dom_shadow::upgrade_subtree_custom_elements(d, cloned);
                let _ = flush_ce_reactions(vm, d)?;
            }
            return Ok(Some(JsWord::from_elem_id(cloned as u32)));
        }
        _ => {}
    }
    if !d.custom_elements.is_empty() {
        if !d.custom_elements.events().is_empty() {
            let _ = flush_ce_reactions(vm, d)?;
        }
        let ce_res = match name {
            "appendChild" => {
                let cid = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("appendChild requires Element".to_string()))?
                    as usize;
                let mut cur = Some(id);
                let mut hops: usize = 0;
                while let Some(nid) = cur {
                    if nid == cid {
                        return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                    }
                    hops = hops.saturating_add(1);
                    if hops >= 512 {
                        break;
                    }
                    cur = d.node(nid).and_then(|n| n.parent);
                }
                let _ = d.append_child(id, cid);
                Some(JsWord::from_elem_id(cid as u32))
            }
            "insertBefore" => {
                let new_id = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("insertBefore requires Element".to_string()))?
                    as usize;
                let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
                let _ = d.insert_before(id, new_id, ref_id)?;
                Some(JsWord::from_elem_id(new_id as u32))
            }
            "removeChild" => {
                let cid = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("removeChild requires Element".to_string()))?
                    as usize;
                let _ = d.remove_child(id, cid)?;
                Some(JsWord::from_elem_id(cid as u32))
            }
            "replaceChild" => {
                let new_id = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("replaceChild requires Element".to_string()))?
                    as usize;
                let old_id = args
                    .get(1)
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("replaceChild requires old Element".to_string()))?
                    as usize;
                let _ = d.replace_child(id, new_id, old_id)?;
                Some(JsWord::from_elem_id(old_id as u32))
            }
            "setAttribute" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let a1 = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                Some(JsWord::from_bool(d.set_attr(id, &a0, &a1)))
            }
            "removeAttribute" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let _ = d.remove_attr(id, &a0);
                Some(JsWord::UNDEFINED)
            }
            "toggleAttribute" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let exists = d.has_attr(id, &a0);
                let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
                let want = force.unwrap_or(!exists);
                if want && !exists {
                    let _ = d.set_attr(id, &a0, "");
                } else if !want && exists {
                    let _ = d.remove_attr(id, &a0);
                }
                Some(JsWord::from_bool(want))
            }
            "remove" => {
                if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                    let _ = d.remove_child(pid, id);
                }
                Some(JsWord::UNDEFINED)
            }
            "setText" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                Some(JsWord::from_bool(d.set_text_content(id, &a0)))
            }
            _ => None,
        };
        if let Some(res) = ce_res {
            let _ = flush_ce_reactions(vm, d)?;
            return Ok(Some(res));
        }
        if let Some(tag) = d.element(id).map(|e| e.tag.clone()) {
            let ce_key = format!("{KEY_CE_PREFIX}{tag}");
            if let Some(ctor) = vm.syms.get(&ce_key).and_then(|s| vm.globals.get(&s)).copied() {
                if let Some(res) = try_invoke_ce_method(vm, ctor, recv, name, args, d)? {
                    return Ok(Some(res));
                }
            }
        }
    }
    Ok(None)
}

fn sync_dom_token_list_props(
    vm: &mut RegVm,
    obj: JsWord,
    doc: Option<&Document>,
    id: usize,
) -> Result<(), JsTrap> {
    let (len, val_str) = doc
        .and_then(|d| d.element(id))
        .map_or((0i32, String::new()), |e| (e.classes.len() as i32, e.classes.join(" ")));
    let vw = vm.alloc_str(val_str);
    vm.set_obj_prop_name(obj, "length", JsWord::from_int(len))?;
    vm.set_obj_prop_name(obj, "value", vw)?;
    Ok(())
}

pub(crate) fn make_dom_token_list(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "DOMTokenList", "DOMTokenList")?;
    vm.set_obj_prop_name(obj, KEY_CL_ELEM, JsWord::from_elem_id(eid))?;
    sync_dom_token_list_props(vm, obj, doc, eid as usize)?;
    Ok(obj)
}

fn call_dom_token_list_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_CL_ELEM).and_then(|w| w.as_elem_id()) else { return Ok(JsWord::UNDEFINED); };
    let Some(d) = doc else {
        return Ok(match name {
            "contains" | "toggle" | "replace" => JsWord::FALSE,
            "item" => JsWord::NULL,
            _ => JsWord::UNDEFINED,
        });
    };
    let (id, a0) = (eid as usize, args.first().map(|&w| vm.format_word(w)).unwrap_or_default());
    match name {
        "add" | "remove" => {
            for &a in args {
                let t = vm.format_word(a);
                let _ = if name == "add" { d.class_list_add(id, &t) } else { d.class_list_remove(id, &t) };
            }
            sync_dom_token_list_props(vm, recv, Some(d), id)?;
            Ok(JsWord::UNDEFINED)
        }
        "toggle" => {
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
            let res = d.class_list_toggle(id, &a0, force);
            sync_dom_token_list_props(vm, recv, Some(d), id)?;
            Ok(JsWord::from_bool(res))
        }
        "replace" => {
            let old_tok = a0.trim();
            let new_raw = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let new_tok = new_raw.trim();
            if old_tok.is_empty()
                || new_tok.is_empty()
                || old_tok.bytes().any(|b| b.is_ascii_whitespace())
                || new_tok.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Ok(JsWord::FALSE);
            }
            let Some(mut list) = d.element(id).map(|el| el.classes.clone()) else {
                return Ok(JsWord::FALSE);
            };
            let Some(pos) = list.iter().position(|c| c == old_tok) else {
                return Ok(JsWord::FALSE);
            };
            if old_tok != new_tok {
                if list.iter().any(|c| c == new_tok) {
                    list.remove(pos);
                } else if let Some(slot) = list.get_mut(pos) {
                    *slot = new_tok.to_string();
                }
                let _ = d.set_attr(id, "class", &list.join(" "));
                sync_dom_token_list_props(vm, recv, Some(d), id)?;
            }
            Ok(JsWord::TRUE)
        }
        "item" => {
            let raw_idx = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let idx_n = vm.to_num(raw_idx);
            let idx_opt = if idx_n.is_nan() || !idx_n.is_finite() {
                Some(0usize)
            } else if idx_n >= 0.0 && idx_n <= u32::MAX as f64 {
                Some(idx_n.trunc() as usize)
            } else {
                None
            };
            let out = idx_opt
                .and_then(|i| d.element(id).and_then(|el| el.classes.get(i)))
                .map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
            Ok(out)
        }
        "contains" => Ok(JsWord::from_bool(d.class_list_contains(id, &a0))),
        "toString" => Ok(vm.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" ")))),
        _ => Err(JsTrap::TypeError(format!("unknown DOMTokenList.{name}"))),
    }
}

fn perf_entries_aid(vm: &RegVm) -> Option<u32> {
    vm.syms.get(KEY_PERF_ENTRIES).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id())
}

fn push_perf_entry(vm: &mut RegVm, mname: String, kind: &str, start: f64, dur: f64) -> Result<JsWord, JsTrap> {
    let aid = match perf_entries_aid(vm) {
        Some(a) => a,
        None => {
            let sym = vm.syms.intern(KEY_PERF_ENTRIES);
            let aw = vm.alloc_arr(Vec::new())?;
            vm.globals.insert(sym, aw);
            aw.as_arr_id().ok_or_else(|| JsTrap::RuntimeError("perf entries".to_string()))?
        }
    };
    let (entry, nw, tw) = (vm.alloc_obj(None)?, vm.alloc_str(mname), vm.alloc_str(kind.to_string()));
    for (k, v) in [("name", nw), ("entryType", tw), ("startTime", JsWord::from_f64(start)), ("duration", JsWord::from_f64(dur))] {
        vm.set_obj_prop_name(entry, k, v)?;
    }
    if let Some(a) = vm.arrays.get_mut(aid as usize) { a.push(entry); }
    Ok(entry)
}

fn find_perf_time(vm: &RegVm, arg: Option<&JsWord>) -> Option<f64> {
    let target = vm.format_word(arg.copied().filter(|&v| !v.is_nullish())?);
    vm.arrays.get(perf_entries_aid(vm)? as usize)?.iter().rev().find_map(|&ew| {
        let oid = ew.as_obj_id()?;
        (get_obj_str_prop(vm, oid, "name").as_deref() == Some(target.as_str()))
            .then(|| vm.get_obj_prop_by_name(oid, "startTime").and_then(|v| v.as_f64())).flatten()
    })
}

fn call_performance_method(vm: &mut RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a0 = args.first().copied().filter(|&w| !w.is_nullish()).map(|w| vm.format_word(w));
    match name {
        "now" => Ok(JsWord::from_f64(performance_now_ms(vm))),
        "mark" => { let now = performance_now_ms(vm); push_perf_entry(vm, a0.unwrap_or_default(), "mark", now, 0.0) }
        "measure" => {
            let (now, st) = (performance_now_ms(vm), find_perf_time(vm, args.get(1)).unwrap_or(0.0));
            let en = find_perf_time(vm, args.get(2)).unwrap_or(now);
            push_perf_entry(vm, a0.unwrap_or_default(), "measure", st, (en - st).max(0.0))
        }
        "getEntries" | "getEntriesByName" | "getEntriesByType" => {
            let Some(aid) = perf_entries_aid(vm) else { return vm.alloc_arr(Vec::new()); };
            let (fname, ftype) = match name {
                "getEntriesByName" => (Some(a0.unwrap_or_default()), args.get(1).copied().filter(|&w| !w.is_nullish()).map(|w| vm.format_word(w))),
                "getEntriesByType" => (None, a0),
                _ => (None, None),
            };
            let out = vm.arrays.get(aid as usize).cloned().unwrap_or_default().into_iter().filter(|&w| {
                w.as_obj_id().is_some_and(|o| fname.as_deref().is_none_or(|n| get_obj_str_prop(vm, o, "name").as_deref() == Some(n))
                    && ftype.as_deref().is_none_or(|t| get_obj_str_prop(vm, o, "entryType").as_deref() == Some(t)))
            }).collect();
            vm.alloc_arr(out)
        }
        "clearMarks" | "clearMeasures" => {
            if let Some(aid) = perf_entries_aid(vm) {
                let kind = if name == "clearMarks" { "mark" } else { "measure" };
                let kept = vm.arrays.get(aid as usize).cloned().unwrap_or_default().into_iter().filter(|&w| {
                    w.as_obj_id().is_none_or(|o| !(get_obj_str_prop(vm, o, "entryType").as_deref() == Some(kind)
                        && a0.as_deref().is_none_or(|n| get_obj_str_prop(vm, o, "name").as_deref() == Some(n))))
                }).collect();
                if let Some(a) = vm.arrays.get_mut(aid as usize) { *a = kept; }
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown performance.{name}"))),
    }
}

fn dispatch_sys_call(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "\x01raf" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_none() && cb.as_nat_id().is_none() {
                return Err(JsTrap::TypeError("requestAnimationFrame callback must be callable".to_string()));
            }
            let ts = performance_now_ms(vm) + 16.0;
            let wrapped = make_raf_wrapper(vm, cb, JsWord::from_f64(ts))?;
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            vm.timers.push(TimerEntry { delay_ms: 16, seq, cb: wrapped });
            Ok(JsWord::from_int(seq as i32))
        }
        "\x01cancel_raf" => {
            let id = args.first().map_or(0u64, |&w| vm.to_num(w).max(0.0) as u64);
            vm.timers.retain(|t| t.seq != id);
            Ok(JsWord::UNDEFINED)
        }
        "\x01finally_fulfill" => {
            let on_finally = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let orig_val = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let res = vm.call_word(on_finally, JsWord::UNDEFINED, &[], doc)?;
            if let Some(rpid) = res.as_prom_id() {
                let ret_fn = make_const_return_closure(vm, orig_val)?;
                return attach_then_simple(vm, rpid, Some(ret_fn), None);
            }
            Ok(orig_val)
        }
        "\x01finally_reject" => {
            let on_finally = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let orig_reason = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let res = vm.call_word(on_finally, JsWord::UNDEFINED, &[], doc)?;
            let rej = vm.make_rejected_promise(orig_reason)?;
            if let Some(rpid) = res.as_prom_id() {
                let ret_fn = make_const_return_closure(vm, rej)?;
                return attach_then_simple(vm, rpid, Some(ret_fn), None);
            }
            Ok(rej)
        }
        "\x01ric" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_none() && cb.as_nat_id().is_none() {
                return Err(JsTrap::TypeError("requestIdleCallback callback must be callable".to_string()));
            }
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            vm.timers.push(TimerEntry { delay_ms: 1, seq, cb });
            Ok(JsWord::from_int(seq as i32))
        }
        "\x01set_interval" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_str_id().is_some() {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            let delay_ms = args.get(1).map_or(0u64, |&w| vm.to_num(w).max(0.0) as u64);
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            if cb.as_func_id().is_some() || cb.as_nat_id().is_some() {
                vm.timers.push(TimerEntry { delay_ms, seq, cb });
            }
            Ok(JsWord::from_int(seq as i32))
        }
        "\x01decode_uri" => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(decode_uri_impl(&s)))
        }
        "\x01encode_uri" => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(encode_uri_impl(&s)))
        }
        "\x01atob" => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(atob_impl(&s)?))
        }
        "\x01btoa" => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(btoa_impl(&s)?))
        }
        "\x01match_media" => make_media_query_list(vm, args.first().copied()),
        "\x01get_computed_style" => {
            let eid = args.first().and_then(|w| w.as_elem_id()).unwrap_or(0);
            make_or_get_css_style(vm, eid, doc.as_deref())
        }
        "\x01url_create_object_url" => url_create_object_url(vm, args),
        "\x01url_revoke_object_url" => url_revoke_object_url(vm, args),
        "\x01ms_is_type_supported" => Ok(JsWord::from_bool(is_mse_type_supported(vm, args.first().copied()))),
        "\x01ab_is_view" => Ok(JsWord::from_bool(is_array_buffer_view(vm, args.first().copied()))),
        "\x01css_supports" => Ok(JsWord::from_bool(css_supports_impl(vm, args))),
        "\x01css_escape" => Ok(vm.alloc_str(css_escape_impl(
            &args.first().map(|&w| vm.format_word(w)).unwrap_or_default(),
        ))),
        "\x01intl_gcl" => intl_canonical_locales(vm, args.first().copied()),
        "\x01intl_slo" => intl_supported_locales_of(vm, args.first().copied()),
        "\x01mc_deliver" => deliver_message_port_msg(vm, args, doc),
        "\x01anim_finish_cb" => finish_animation_microtask(vm, args, doc),
        _ => Err(JsTrap::TypeError(format!("unknown sys dispatch {name}"))),
    }
}

pub(crate) fn dispatch_sys_call_pub(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    dispatch_sys_call(vm, name, args, doc)
}

fn ensure_inst_proto(vm: &mut RegVm, inst: JsWord) -> Result<(), JsTrap> {
    let Some(oid) = inst.as_obj_id() else {
        return Ok(());
    };
    let need = vm.objects.get(oid as usize).and_then(|o| {
        if o.proto.is_none() { o.class_id } else { None }
    });
    let Some(cid) = need else {
        return Ok(());
    };
    if let Some(poid) = vm
        .resolve_proto_prop_mut(JsWord::from_class_id(cid))?
        .and_then(|w| w.as_obj_id())
    {
        if let Some(o) = vm.objects.get_mut(oid as usize) {
            o.proto = Some(poid);
        }
    }
    Ok(())
}

fn dispatch_ctor_hook(
    vm: &mut RegVm,
    inst: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name == "\x01illegal_ctor" {
        return Err(JsTrap::TypeError("Illegal constructor".to_string()));
    }
    if name == "\x01ctor_intl_dtf" {
        ensure_inst_proto(vm, inst)?;
        return init_intl_fmt_obj(vm, inst, args, "DateTimeFormat");
    }
    if name == "\x01ctor_intl_nf" {
        ensure_inst_proto(vm, inst)?;
        return init_intl_fmt_obj(vm, inst, args, "NumberFormat");
    }
    for desc in WEBAPI_CTORS {
        if desc.hook_name == name {
            if desc.subclass_only {
                let inst_cid = inst
                    .as_obj_id()
                    .and_then(|oid| vm.objects.get(oid as usize))
                    .and_then(|o| o.class_id);
                let own_cid = class_id_by_name(vm, desc.global_name);
                if inst_cid == own_cid {
                    return Err(JsTrap::TypeError("Illegal constructor".to_string()));
                }
            }
            ensure_inst_proto(vm, inst)?;
            if let Some(init) = desc.init {
                return init(vm, inst, args, doc);
            }
        }
    }
    Err(JsTrap::TypeError(format!("unknown constructor hook {name}")))
}

// =========================================================================
// Promise.prototype.finally support
// =========================================================================

pub(crate) fn attach_promise_finally(
    vm: &mut RegVm,
    pid: u32,
    on_finally: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let is_callable = |w: &JsWord| w.as_func_id().is_some() || w.as_nat_id().is_some();
    let cb = on_finally.filter(is_callable);
    let (on_ful, on_rej) = if let Some(fn_w) = cb {
        let ful_wrap = make_finally_wrapper(vm, fn_w, false)?;
        let rej_wrap = make_finally_wrapper(vm, fn_w, true)?;
        (Some(ful_wrap), Some(rej_wrap))
    } else {
        (None, None)
    };
    attach_then_simple(vm, pid, on_ful, on_rej)
}

fn attach_then_simple(
    vm: &mut RegVm,
    pid: u32,
    on_fulfilled: Option<JsWord>,
    on_rejected: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let next_id = vm.make_pending_promise()?;
    let settled = vm
        .promises
        .get(pid as usize)
        .and_then(|p| p.settled.then_some((p.rejected, p.value)));
    if let Some((rejected, value)) = settled {
        let cb = if rejected { on_rejected } else { on_fulfilled };
        vm.microtasks.push_back(Microtask {
            cb,
            arg: value,
            is_reject: rejected,
            target_prom: Some(next_id),
        });
    } else if let Some(p) = vm.promises.get_mut(pid as usize) {
        p.handlers.push(PromHandler {
            on_fulfilled,
            on_rejected,
            target_prom: next_id,
        });
    }
    Ok(JsWord::from_prom_id(next_id))
}

fn make_finally_wrapper(
    vm: &mut RegVm,
    on_finally: JsWord,
    is_reject: bool,
) -> Result<JsWord, JsTrap> {
    let key = if is_reject {
        KEY_FINALLY_REJECT_PROTO
    } else {
        KEY_FINALLY_FULFILL_PROTO
    };
    let proto_id = get_or_create_finally_proto(vm, key, is_reject);
    vm.check_heap()?;
    let uid = vm.upvals.len() as u32;
    vm.upvals.push(on_finally);
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: vec![uid], props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

fn get_or_create_finally_proto(vm: &mut RegVm, key: &str, is_reject: bool) -> u32 {
    let sym = vm.syms.intern(key);
    if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        return pid as u32;
    }
    let sys_cid = ensure_sys_dispatch_class(vm);
    let hook = if is_reject { "\x01finally_reject" } else { "\x01finally_fulfill" };
    let hook_sym = vm.syms.intern(hook);
    let code = RegProtoCode {
        ops: vec![
            Inst::abx(RegOp::LoadConst, 0, 0),
            Inst::abc(RegOp::Move, 2, 1, 0),
            Inst::abx(RegOp::LoadUpval, 1, 0),
            Inst::abc(RegOp::CallMethod, 3, 0, 0),
            Inst::abc(RegOp::Return, 3, 0, 0),
        ],
        consts: vec![JsWord::from_class_id(sys_cid)],
        syms: Vec::new(),
        call_sites: vec![CallSite { sym: hook_sym, argc: 2, optional: false }],
        upvals: vec![UpvalDesc { is_local: false, index: 0 }],
        param_count: 1,
        is_async: false,
        owner_class: None,
    };
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    vm.globals.insert(sym, JsWord::from_int(pid as i32));
    pid
}

fn make_cached_upval_closure(vm: &mut RegVm, key: &str, ops: Vec<Inst>, vals: &[JsWord]) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(key);
    let proto_id = if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        pid as u32
    } else {
        let upvals = (0..vals.len()).map(|i| UpvalDesc { is_local: false, index: i as u8 }).collect();
        let code = RegProtoCode { ops, consts: Vec::new(), syms: Vec::new(), call_sites: Vec::new(), upvals, param_count: 0, is_async: false, owner_class: None };
        let pid = vm.protos.len() as u32;
        vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
        vm.globals.insert(sym, JsWord::from_int(pid as i32));
        pid
    };
    vm.check_heap()?;
    let mut up_ids = Vec::with_capacity(vals.len());
    for &v in vals { up_ids.push(vm.upvals.len() as u32); vm.upvals.push(v); }
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: up_ids, props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

fn make_const_return_closure(vm: &mut RegVm, val: JsWord) -> Result<JsWord, JsTrap> {
    make_cached_upval_closure(vm, KEY_CONST_RET_PROTO, vec![Inst::abx(RegOp::LoadUpval, 1, 0), Inst::abc(RegOp::Return, 1, 0, 0)], &[val])
}

fn make_raf_wrapper(vm: &mut RegVm, cb: JsWord, ts: JsWord) -> Result<JsWord, JsTrap> {
    make_cached_upval_closure(vm, KEY_RAF_TRAMP_PROTO, vec![
        Inst::abx(RegOp::LoadUpval, 1, 0), Inst::abx(RegOp::LoadUpval, 2, 1),
        Inst::abc(RegOp::Call, 3, 1, 1), Inst::abc(RegOp::Return, 3, 0, 0),
    ], &[cb, ts])
}

// =========================================================================
// URL & URLSearchParams
// =========================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub protocol: String,
    pub username: String,
    pub password: String,
    pub hostname: String,
    pub port: String,
    pub host: String,
    pub origin: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
    pub href: String,
}

pub fn parse_url_components(raw: &str, base: Option<&str>) -> Result<ParsedUrl, JsTrap> {
    let input = raw.trim();
    let full = if input.contains("://") {
        input.to_string()
    } else if let Some(b) = base {
        let b_trim = b.trim();
        if !b_trim.contains("://") {
            return Err(JsTrap::TypeError(format!("Invalid base URL: {b}")));
        }
        resolve_relative_url(b_trim, input)
    } else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };

    let Some(pos) = full.find("://") else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };
    let scheme = full.get(..pos).unwrap_or("").to_ascii_lowercase();
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
        return Err(JsTrap::TypeError(format!("Invalid URL scheme: {raw}")));
    }
    let protocol = format!("{scheme}:");
    let rest = full.get(pos.saturating_add(3)..).unwrap_or("");
    let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = rest.get(..auth_len).unwrap_or("");
    let (userinfo, host_port) = match auth.rfind('@') {
        Some(at) => (auth.get(..at).unwrap_or(""), auth.get(at.saturating_add(1)..).unwrap_or("")),
        None => ("", auth),
    };
    let (username, password) = match userinfo.find(':') {
        Some(c) => (
            userinfo.get(..c).unwrap_or("").to_string(),
            userinfo.get(c.saturating_add(1)..).unwrap_or("").to_string(),
        ),
        None => (userinfo.to_string(), String::new()),
    };
    if host_port.is_empty() {
        return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
    }
    let (hostname, raw_port) = split_url_host_port(host_port);
    if hostname.is_empty() {
        return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
    }
    let default_port = match scheme.as_str() {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        _ => "",
    };
    let port = if raw_port == default_port { String::new() } else { raw_port };
    let host = if port.is_empty() {
        hostname.clone()
    } else {
        format!("{hostname}:{port}")
    };
    let origin = if matches!(scheme.as_str(), "http" | "https" | "ws" | "wss") {
        format!("{protocol}//{host}")
    } else {
        "null".to_string()
    };

    let tail = rest.get(auth_len..).unwrap_or("");
    let (before_hash, hash) = match tail.find('#') {
        Some(h) => {
            let frag = tail.get(h..).unwrap_or("");
            (tail.get(..h).unwrap_or(""), if frag == "#" { String::new() } else { frag.to_string() })
        }
        None => (tail, String::new()),
    };
    let (raw_path, search) = match before_hash.find('?') {
        Some(q) => {
            let qs = before_hash.get(q..).unwrap_or("");
            (before_hash.get(..q).unwrap_or(""), if qs == "?" { String::new() } else { qs.to_string() })
        }
        None => (before_hash, String::new()),
    };
    let pathname = normalize_dot_segments(raw_path);
    let href = build_href(&protocol, &username, &password, &host, &pathname, &search, &hash);

    Ok(ParsedUrl {
        protocol,
        username,
        password,
        hostname,
        port,
        host,
        origin,
        pathname,
        search,
        hash,
        href,
    })
}

fn resolve_relative_url(base: &str, rel: &str) -> String {
    if rel.is_empty() {
        return base.to_string();
    }
    if let Some(rest) = rel.strip_prefix("//") {
        let scheme = base.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let base_no_hash = base.split('#').next().unwrap_or(base);
    if rel.starts_with('#') {
        return format!("{base_no_hash}{rel}");
    }
    let base_no_query = base_no_hash.split('?').next().unwrap_or(base_no_hash);
    if rel.starts_with('?') {
        return format!("{base_no_query}{rel}");
    }
    resolve_page_url(base, rel)
}

fn split_url_host_port(host_port: &str) -> (String, String) {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let h = host_port.get(..end.saturating_add(2)).unwrap_or("").to_ascii_lowercase();
            let tail = host_port.get(end.saturating_add(2)..).unwrap_or("");
            let p = tail.strip_prefix(':').unwrap_or("").to_string();
            return (h, p);
        }
    }
    match host_port.rfind(':') {
        Some(idx) => {
            let h = host_port.get(..idx).unwrap_or("").to_ascii_lowercase();
            let p = host_port.get(idx.saturating_add(1)..).unwrap_or("");
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                (h, p.to_string())
            } else {
                (host_port.to_ascii_lowercase(), String::new())
            }
        }
        None => (host_port.to_ascii_lowercase(), String::new()),
    }
}

fn normalize_dot_segments(raw_path: &str) -> String {
    if raw_path.is_empty() {
        return "/".to_string();
    }
    let trailing_slash = raw_path.ends_with('/') || raw_path.ends_with("/.") || raw_path.ends_with("/..");
    let mut segs: Vec<&str> = Vec::new();
    for seg in raw_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                let _ = segs.pop();
            }
            other => segs.push(other),
        }
    }
    let mut out = String::from("/");
    out.push_str(&segs.join("/"));
    if trailing_slash && out.len() > 1 {
        out.push('/');
    }
    out
}

fn build_href(
    protocol: &str,
    username: &str,
    password: &str,
    host: &str,
    pathname: &str,
    search: &str,
    hash: &str,
) -> String {
    let mut out = String::new();
    out.push_str(protocol);
    out.push_str("//");
    if !username.is_empty() || !password.is_empty() {
        out.push_str(username);
        if !password.is_empty() {
            out.push(':');
            out.push_str(password);
        }
        out.push('@');
    }
    out.push_str(host);
    out.push_str(pathname);
    out.push_str(search);
    out.push_str(hash);
    out
}

pub fn decode_form_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i: usize = 0;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'+' {
            out.push(b' ');
            i = i.saturating_add(1);
        } else if b == b'%' && i.saturating_add(2) < bytes.len() {
            let h1 = bytes.get(i.saturating_add(1)).copied().and_then(crate::reg_vm_call::hex_val);
            let h2 = bytes.get(i.saturating_add(2)).copied().and_then(crate::reg_vm_call::hex_val);
            if let (Some(hi), Some(lo)) = (h1, h2) {
                out.push((hi << 4) | lo);
                i = i.saturating_add(3);
                continue;
            }
            out.push(b);
            i = i.saturating_add(1);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode_form_component(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'*' | b'-' | b'.' | b'_') {
            out.push(char::from(b));
        } else {
            out.push('%');
            let hi = usize::from((b >> 4) & 0x0F);
            let lo = usize::from(b & 0x0F);
            out.push(char::from(HEX.get(hi).copied().unwrap_or(b'0')));
            out.push(char::from(HEX.get(lo).copied().unwrap_or(b'0')));
        }
    }
    out
}

pub fn parse_search_params(query: &str) -> Vec<(String, String)> {
    let trimmed = query.strip_prefix('?').unwrap_or(query);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pair in trimmed.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.find('=') {
            Some(eq) => (pair.get(..eq).unwrap_or(""), pair.get(eq.saturating_add(1)..).unwrap_or("")),
            None => (pair, ""),
        };
        out.push((decode_form_component(k), decode_form_component(v)));
    }
    out
}

pub fn serialize_search_params(entries: &[(String, String)]) -> String {
    let mut parts = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        parts.push(format!("{}={}", encode_form_component(k), encode_form_component(v)));
    }
    parts.join("&")
}

fn init_url_obj(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let raw = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let base = args
        .get(1)
        .copied()
        .filter(|&w| !w.is_nullish())
        .map(|w| vm.format_word(w));
    let parsed = parse_url_components(&raw, base.as_deref())?;

    let kind_w = vm.alloc_str("URL".to_string());
    let href_w = vm.alloc_str(parsed.href);
    let origin_w = vm.alloc_str(parsed.origin);
    let proto_w = vm.alloc_str(parsed.protocol);
    let user_w = vm.alloc_str(parsed.username);
    let pass_w = vm.alloc_str(parsed.password);
    let host_w = vm.alloc_str(parsed.host);
    let hostname_w = vm.alloc_str(parsed.hostname);
    let port_w = vm.alloc_str(parsed.port);
    let path_w = vm.alloc_str(parsed.pathname);
    let search_w = vm.alloc_str(parsed.search.clone());
    let hash_w = vm.alloc_str(parsed.hash);

    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "href", href_w)?;
    vm.set_obj_prop_name(inst, "origin", origin_w)?;
    vm.set_obj_prop_name(inst, "protocol", proto_w)?;
    vm.set_obj_prop_name(inst, "username", user_w)?;
    vm.set_obj_prop_name(inst, "password", pass_w)?;
    vm.set_obj_prop_name(inst, "host", host_w)?;
    vm.set_obj_prop_name(inst, "hostname", hostname_w)?;
    vm.set_obj_prop_name(inst, "port", port_w)?;
    vm.set_obj_prop_name(inst, "pathname", path_w)?;
    vm.set_obj_prop_name(inst, "search", search_w)?;
    vm.set_obj_prop_name(inst, "hash", hash_w)?;

    let usp_obj = alloc_web_obj(vm, "URLSearchParams", "URLSearchParams")?;
    let init_q = vm.alloc_str(parsed.search);
    let _ = init_usp_obj(vm, usp_obj, Some(init_q), Some(inst))?;
    vm.set_obj_prop_name(inst, "searchParams", usp_obj)?;
    Ok(inst)
}

fn call_url_method(vm: &mut RegVm, oid: u32, name: &str) -> Result<JsWord, JsTrap> {
    match name {
        "toString" | "toJSON" => {
            let href = get_obj_str_prop(vm, oid, "href").unwrap_or_default();
            Ok(vm.alloc_str(href))
        }
        _ => Err(JsTrap::TypeError(format!("unknown URL.{name}"))),
    }
}

fn url_create_object_url(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if target.is_nullish() {
        return Err(JsTrap::TypeError("URL.createObjectURL requires an object".to_string()));
    }
    let seq_sym = vm.syms.intern(KEY_OBJECT_URL_SEQ);
    let next_seq = vm
        .globals
        .get(&seq_sym)
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .saturating_add(1);
    vm.globals.insert(seq_sym, JsWord::from_int(next_seq));
    let origin = url_origin(&vm.page_url).unwrap_or("https://blindlabs.invalid");
    let blob_url = format!("blob:{origin}/{next_seq}");
    let aid = ensure_global_arr_id(vm, KEY_OBJECT_URLS)?;
    let uw = vm.alloc_str(blob_url);
    let pair = vm.alloc_arr(vec![uw, target])?;
    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
        arr.push(pair);
    }
    Ok(uw)
}

fn url_revoke_object_url(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let target_url = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    if let Some(aid) = vm.syms.get(KEY_OBJECT_URLS).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) {
        let kept: Vec<JsWord> = vm
            .arrays
            .get(aid as usize)
            .map(|entries| {
                entries
                    .iter()
                    .copied()
                    .filter(|&p| {
                        p.as_arr_id()
                            .and_then(|pid| vm.arrays.get(pid as usize))
                            .and_then(|pair| pair.first())
                            .is_none_or(|&k| vm.format_word(k) != target_url)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = kept;
        }
    }
    Ok(JsWord::UNDEFINED)
}

fn init_usp_obj(
    vm: &mut RegVm,
    inst: JsWord,
    init: Option<JsWord>,
    owner_url: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(arg) = init {
        if let Some(sid) = arg.as_str_id() {
            let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
            pairs = parse_search_params(&s);
        } else if let Some(aid) = arg.as_arr_id() {
            let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            for row in rows {
                if let Some(rid) = row.as_arr_id() {
                    let pair = vm.arrays.get(rid as usize).cloned().unwrap_or_default();
                    let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                    let v = pair.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                    pairs.push((k, v));
                }
            }
        } else if let Some(mid) = arg.as_map_id() {
            let src = vm.maps.get(mid as usize).cloned().unwrap_or_default();
            for (k, v) in src {
                if k != crate::reg_vm::COLL_TOMB {
                    pairs.push((vm.format_word(k), vm.format_word(v)));
                }
            }
        } else if let Some(oid) = arg.as_obj_id() {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("URLSearchParams") {
                pairs = read_usp_entries(vm, oid);
            } else {
                let (syms, slots) = vm
                    .objects
                    .get(oid as usize)
                    .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                    .unwrap_or_default();
                for (s, v) in syms.into_iter().zip(slots) {
                    let k = vm.syms.resolve(s).to_string();
                    if !k.starts_with('\x01') {
                        pairs.push((k, vm.format_word(v)));
                    }
                }
            }
        }
    }

    let mut flat = Vec::with_capacity(pairs.len().saturating_mul(2));
    for (k, v) in &pairs {
        flat.push(vm.alloc_str(k.clone()));
        flat.push(vm.alloc_str(v.clone()));
    }
    let arr_w = vm.alloc_arr(flat)?;
    let kind_w = vm.alloc_str("URLSearchParams".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_USP_ENTRIES, arr_w)?;
    vm.set_obj_prop_name(inst, "size", JsWord::from_int(pairs.len() as i32))?;
    if let Some(owner) = owner_url {
        vm.set_obj_prop_name(inst, KEY_USP_OWNER, owner)?;
    }
    Ok(inst)
}

fn read_usp_entries(vm: &RegVm, oid: u32) -> Vec<(String, String)> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_USP_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let Some(items) = vm.arrays.get(aid as usize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len() / 2);
    let mut i: usize = 0;
    while i.saturating_add(1) < items.len() {
        let k = items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
        let v = items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
        out.push((k, v));
        i = i.saturating_add(2);
    }
    out
}

fn write_usp_entries(vm: &mut RegVm, oid: u32, entries: &[(String, String)]) -> Result<(), JsTrap> {
    let mut flat = Vec::with_capacity(entries.len().saturating_mul(2));
    for (k, v) in entries {
        flat.push(vm.alloc_str(k.clone()));
        flat.push(vm.alloc_str(v.clone()));
    }
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_USP_ENTRIES).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = flat;
        }
    }
    vm.set_obj_prop_name(JsWord::from_obj_id(oid), "size", JsWord::from_int(entries.len() as i32))?;
    if let Some(owner) = vm.get_obj_prop_by_name(oid, KEY_USP_OWNER).filter(|w| w.as_obj_id().is_some()) {
        let owner_oid = owner.as_obj_id().unwrap_or(0);
        let serialized = serialize_search_params(entries);
        let search_str = if serialized.is_empty() {
            String::new()
        } else {
            format!("?{serialized}")
        };
        let protocol = get_obj_str_prop(vm, owner_oid, "protocol").unwrap_or_default();
        let username = get_obj_str_prop(vm, owner_oid, "username").unwrap_or_default();
        let password = get_obj_str_prop(vm, owner_oid, "password").unwrap_or_default();
        let host = get_obj_str_prop(vm, owner_oid, "host").unwrap_or_default();
        let pathname = get_obj_str_prop(vm, owner_oid, "pathname").unwrap_or_default();
        let hash = get_obj_str_prop(vm, owner_oid, "hash").unwrap_or_default();
        let href = build_href(&protocol, &username, &password, &host, &pathname, &search_str, &hash);
        let sw = vm.alloc_str(search_str);
        let hw = vm.alloc_str(href);
        vm.set_obj_prop_name(owner, "search", sw)?;
        vm.set_obj_prop_name(owner, "href", hw)?;
    }
    Ok(())
}

fn serialize_usp_obj(vm: &RegVm, oid: u32) -> String {
    serialize_search_params(&read_usp_entries(vm, oid))
}

fn call_usp_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let mut entries = read_usp_entries(vm, oid);
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    match name {
        "get" => Ok(entries
            .iter()
            .find(|(k, _)| k == &a0)
            .map_or(JsWord::NULL, |(_, v)| vm.alloc_str(v.clone()))),
        "getAll" => {
            let vals: Vec<JsWord> = entries
                .iter()
                .filter(|(k, _)| k == &a0)
                .map(|(_, v)| vm.alloc_str(v.clone()))
                .collect();
            vm.alloc_arr(vals)
        }
        "has" => Ok(JsWord::from_bool(entries.iter().any(|(k, _)| k == &a0))),
        "set" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let mut found = false;
            entries.retain_mut(|(k, v)| {
                if k == &a0 {
                    if !found {
                        *v = val.clone();
                        found = true;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                }
            });
            if !found {
                entries.push((a0, val));
            }
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "append" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            entries.push((a0, val));
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "delete" => {
            entries.retain(|(k, _)| k != &a0);
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "sort" => {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "toString" => Ok(vm.alloc_str(serialize_search_params(&entries))),
        "keys" => {
            let ks: Vec<JsWord> = entries.iter().map(|(k, _)| vm.alloc_str(k.clone())).collect();
            vm.alloc_arr(ks)
        }
        "values" => {
            let vs: Vec<JsWord> = entries.iter().map(|(_, v)| vm.alloc_str(v.clone())).collect();
            vm.alloc_arr(vs)
        }
        "entries" => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                out.push(vm.alloc_arr(vec![kw, vw])?);
            }
            vm.alloc_arr(out)
        }
        "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let self_w = JsWord::from_obj_id(oid);
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                let _ = vm.call_word(cb, JsWord::UNDEFINED, &[vw, kw, self_w], doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown URLSearchParams.{name}"))),
    }
}

// =========================================================================
// AbortController & AbortSignal
// =========================================================================

fn create_abort_signal(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sig = alloc_web_obj(vm, "AbortSignal", "AbortSignal")?;
    let listeners = vm.alloc_arr(Vec::new())?;
    vm.set_obj_prop_name(sig, "aborted", JsWord::FALSE)?;
    vm.set_obj_prop_name(sig, "reason", JsWord::UNDEFINED)?;
    vm.set_obj_prop_name(sig, "onabort", JsWord::NULL)?;
    vm.set_obj_prop_name(sig, KEY_ABORT_LISTENERS, listeners)?;
    Ok(sig)
}

fn init_abort_ctrl(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let sig = create_abort_signal(vm)?;
    let kind_w = vm.alloc_str("AbortController".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "signal", sig)?;
    Ok(inst)
}

fn fire_abort_on_signal(
    vm: &mut RegVm,
    sig: JsWord,
    reason_arg: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(soid) = sig.as_obj_id() else {
        return Ok(());
    };
    if vm.get_obj_prop_by_name(soid, "aborted") == Some(JsWord::TRUE) {
        return Ok(());
    }
    let reason = if reason_arg == JsWord::UNDEFINED {
        vm.alloc_str("AbortError".to_string())
    } else {
        reason_arg
    };
    vm.set_obj_prop_name(sig, "aborted", JsWord::TRUE)?;
    vm.set_obj_prop_name(sig, "reason", reason)?;

    let ev = vm.alloc_obj(None)?;
    let ty = vm.alloc_str("abort".to_string());
    vm.set_obj_prop_name(ev, "type", ty)?;
    vm.set_obj_prop_name(ev, "target", sig)?;

    if let Some(onabort) = vm.get_obj_prop_by_name(soid, "onabort") {
        if onabort.as_func_id().is_some() || onabort.as_nat_id().is_some() {
            let _ = vm.call_word(onabort, sig, &[ev], doc.as_deref_mut())?;
        }
    }
    let listeners = vm.get_obj_prop_by_name(soid, KEY_ABORT_LISTENERS)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for h in listeners {
        if h.as_func_id().is_some() || h.as_nat_id().is_some() {
            let _ = vm.call_word(h, sig, &[ev], doc.as_deref_mut())?;
        }
    }
    Ok(())
}

fn call_abort_ctrl_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "abort" => {
            if let Some(sig) = vm.get_obj_prop_by_name(oid, "signal") {
                let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                fire_abort_on_signal(vm, sig, reason, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown AbortController.{name}"))),
    }
}

fn call_abort_signal_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" => {
            let ev = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if ev.eq_ignore_ascii_case("abort")
                && (handler.as_func_id().is_some() || handler.as_nat_id().is_some())
            {
                if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        if !list.contains(&handler) {
                            list.push(handler);
                        }
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "removeEventListener" => {
            let ev = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if ev.eq_ignore_ascii_case("abort") {
                if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        list.retain(|&h| h != handler);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "throwIfAborted" => {
            if vm.get_obj_prop_by_name(oid, "aborted") == Some(JsWord::TRUE) {
                let reason = vm.get_obj_prop_by_name(oid, "reason").unwrap_or_else(|| vm.alloc_str("AbortError".to_string()));
                vm.last_exc = reason;
                return Err(JsTrap::RuntimeError(vm.format_word(reason)));
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown AbortSignal.{name}"))),
    }
}

pub(crate) fn check_fetch_signal_aborted(vm: &RegVm, init_opt: Option<JsWord>) -> Option<JsWord> {
    let init_oid = init_opt?.as_obj_id()?;
    let sig_oid = vm.get_obj_prop_by_name(init_oid, "signal")?.as_obj_id()?;
    if vm.get_obj_prop_by_name(sig_oid, "aborted") == Some(JsWord::TRUE) {
        return Some(vm.get_obj_prop_by_name(sig_oid, "reason").unwrap_or(JsWord::UNDEFINED));
    }
    None
}

// =========================================================================
// TextEncoder & TextDecoder
// =========================================================================

fn init_text_encoder(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let kind_w = vm.alloc_str("TextEncoder".to_string());
    let enc_w = vm.alloc_str("utf-8".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "encoding", enc_w)?;
    Ok(inst)
}

fn call_text_encoder_method(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "encode" => {
            let text = args
                .first()
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            vm.check_heap()?;
            let id = vm.u8arrays.len() as u32;
            vm.u8arrays.push(text.into_bytes());
            Ok(JsWord::from_u8a_id(id))
        }
        "encodeInto" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let dst_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let (uid, lo, hi) = if let Some(uid) = dst_arg.as_u8a_id() {
                (uid, 0usize, vm.u8arrays.get(uid as usize).map_or(0, Vec::len))
            } else if let Some(oid) = dst_arg.as_obj_id().filter(|&o| webapi_is_typed_array_kind(vm, JsWord::from_obj_id(o), "Uint8Array")) {
                obj_view_span(vm, oid).ok_or_else(|| JsTrap::TypeError("encodeInto requires Uint8Array destination".to_string()))?
            } else {
                return Err(JsTrap::TypeError("encodeInto requires Uint8Array destination".to_string()));
            };
            let mut read: usize = 0;
            let mut written: usize = 0;
            if let Some(dst) = vm.u8arrays.get_mut(uid as usize).and_then(|v| v.get_mut(lo..hi)) {
                for ch in text.chars() {
                    let mut buf = [0u8; 4];
                    let enc = ch.encode_utf8(&mut buf).as_bytes();
                    if written.saturating_add(enc.len()) > dst.len() {
                        break;
                    }
                    if let Some(slice) = dst.get_mut(written..written.saturating_add(enc.len())) {
                        slice.copy_from_slice(enc);
                    }
                    written = written.saturating_add(enc.len());
                    read = read.saturating_add(ch.len_utf16());
                }
            }
            let out = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(out, "read", JsWord::from_int(read as i32))?;
            vm.set_obj_prop_name(out, "written", JsWord::from_int(written as i32))?;
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown TextEncoder.{name}"))),
    }
}

fn init_text_decoder(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let raw_label = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w).trim().to_ascii_lowercase())
        .unwrap_or_else(|| "utf-8".to_string());
    let encoding = match raw_label.as_str() {
        "utf-8" | "utf8" | "unicode-1-1-utf-8" => "utf-8",
        "ascii" | "us-ascii" | "latin1" | "iso-8859-1" | "windows-1252" => "windows-1252",
        _ => return Err(JsTrap::TypeError(format!("unsupported TextDecoder encoding: {raw_label}"))),
    };
    let mut fatal = false;
    let mut ignore_bom = false;
    if let Some(opts_oid) = args.get(1).and_then(|w| w.as_obj_id()) {
        if let Some(fw) = vm.get_obj_prop_by_name(opts_oid, "fatal") {
            fatal = vm.is_truthy(fw);
        }
        if let Some(bw) = vm.get_obj_prop_by_name(opts_oid, "ignoreBOM") {
            ignore_bom = vm.is_truthy(bw);
        }
    }
    let kind_w = vm.alloc_str("TextDecoder".to_string());
    let enc_w = vm.alloc_str(encoding.to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "encoding", enc_w)?;
    vm.set_obj_prop_name(inst, "fatal", JsWord::from_bool(fatal))?;
    vm.set_obj_prop_name(inst, "ignoreBOM", JsWord::from_bool(ignore_bom))?;
    Ok(inst)
}

fn call_text_decoder_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    if name != "decode" {
        return Err(JsTrap::TypeError(format!("unknown TextDecoder.{name}")));
    }
    let Some(&input) = args.first().filter(|&&w| !w.is_nullish()) else {
        return Ok(vm.alloc_str(String::new()));
    };
    let bytes: Vec<u8> = if let Some(uid) = input.as_u8a_id() {
        vm.u8arrays.get(uid as usize).cloned().unwrap_or_default()
    } else if let Some((uid, lo, hi)) = input.as_obj_id().and_then(|o| obj_view_span(vm, o)) {
        vm.u8arrays.get(uid as usize).and_then(|v| v.get(lo..hi)).unwrap_or(&[]).to_vec()
    } else if let Some(aid) = input.as_arr_id() {
        vm.arrays
            .get(aid as usize)
            .map(|a| a.iter().map(|&w| (vm.to_num(w) as i32 & 0xFF) as u8).collect())
            .unwrap_or_default()
    } else {
        return Err(JsTrap::TypeError("TextDecoder.decode requires ArrayBufferView".to_string()));
    };

    let encoding = get_obj_str_prop(vm, oid, "encoding").unwrap_or_else(|| "utf-8".to_string());
    let fatal = vm.get_obj_prop_by_name(oid, "fatal") == Some(JsWord::TRUE);
    let ignore_bom = vm.get_obj_prop_by_name(oid, "ignoreBOM") == Some(JsWord::TRUE);

    let decoded = if encoding == "utf-8" {
        let slice = if !ignore_bom && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            bytes.get(3..).unwrap_or(&[])
        } else {
            bytes.as_slice()
        };
        if fatal {
            String::from_utf8(slice.to_vec())
                .map_err(|_| JsTrap::TypeError("invalid UTF-8 byte sequence".to_string()))?
        } else {
            String::from_utf8_lossy(slice).into_owned()
        }
    } else {
        bytes.into_iter().map(char::from).collect()
    };
    Ok(vm.alloc_str(decoded))
}

// =========================================================================
// XMLHttpRequest
// =========================================================================

fn init_xhr(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let hdr_mid = vm.maps.len() as u32;
    vm.maps.push(Vec::new());
    let kind_w = vm.alloc_str("XMLHttpRequest".to_string());
    let empty_w = vm.alloc_str(String::new());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_XHR_METHOD, empty_w)?;
    vm.set_obj_prop_name(inst, KEY_XHR_URL, empty_w)?;
    vm.set_obj_prop_name(inst, KEY_XHR_ABORTED, JsWord::FALSE)?;
    vm.set_obj_prop_name(inst, KEY_XHR_HEADERS, JsWord::from_map_id(hdr_mid))?;
    vm.set_obj_prop_name(inst, "readyState", JsWord::from_int(0))?;
    vm.set_obj_prop_name(inst, "status", JsWord::from_int(0))?;
    vm.set_obj_prop_name(inst, "statusText", empty_w)?;
    vm.set_obj_prop_name(inst, "responseText", empty_w)?;
    vm.set_obj_prop_name(inst, "response", empty_w)?;
    vm.set_obj_prop_name(inst, "responseURL", empty_w)?;
    vm.set_obj_prop_name(inst, "onload", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "onerror", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "onabort", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "onreadystatechange", JsWord::NULL)?;
    Ok(inst)
}

fn call_xhr_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "open" => {
            let method = args
                .first()
                .map(|&w| vm.format_word(w).trim().to_ascii_uppercase())
                .unwrap_or_default();
            if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "HEAD" | "PATCH" | "OPTIONS") {
                return Err(JsTrap::TypeError(format!("unsupported XHR method: {method}")));
            }
            let raw_url = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let mw = vm.alloc_str(method);
            let uw = vm.alloc_str(raw_url);
            let empty_w = vm.alloc_str(String::new());
            vm.set_obj_prop_name(recv, KEY_XHR_METHOD, mw)?;
            vm.set_obj_prop_name(recv, KEY_XHR_URL, uw)?;
            vm.set_obj_prop_name(recv, KEY_XHR_ABORTED, JsWord::FALSE)?;
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(1))?;
            vm.set_obj_prop_name(recv, "status", JsWord::from_int(0))?;
            vm.set_obj_prop_name(recv, "statusText", empty_w)?;
            vm.set_obj_prop_name(recv, "responseText", empty_w)?;
            vm.set_obj_prop_name(recv, "response", empty_w)?;
            fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "setRequestHeader" => {
            if vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) != Some(1) {
                return Err(JsTrap::TypeError("XHR must be OPENED for setRequestHeader".to_string()));
            }
            let hk = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let hv = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if hk.bytes().any(|b| b == b'\r' || b == b'\n') || hv.bytes().any(|b| b == b'\r' || b == b'\n') {
                return Err(JsTrap::TypeError("invalid XHR header characters".to_string()));
            }
            if let Some(mid) = vm.get_obj_prop_by_name(oid, KEY_XHR_HEADERS).and_then(|w| w.as_map_id()) {
                let kw = vm.alloc_str(hk.to_ascii_lowercase());
                let vw = vm.alloc_str(hv);
                if let Some(m) = vm.maps.get_mut(mid as usize) {
                    m.push((kw, vw));
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "abort" => {
            vm.set_obj_prop_name(recv, KEY_XHR_ABORTED, JsWord::TRUE)?;
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(0))?;
            vm.set_obj_prop_name(recv, "status", JsWord::from_int(0))?;
            fire_xhr_handler(vm, recv, oid, "onabort", "abort", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "send" => {
            if vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) != Some(1) {
                return Err(JsTrap::TypeError("XHR must be opened before send".to_string()));
            }
            if vm.get_obj_prop_by_name(oid, KEY_XHR_ABORTED) == Some(JsWord::TRUE) {
                return Ok(JsWord::UNDEFINED);
            }
            let raw = get_obj_str_prop(vm, oid, KEY_XHR_URL).unwrap_or_default();
            let resolved = resolve_page_url(&vm.page_url, &raw);
            vm.egress_attempts.push(resolved.clone());
            if url_has_path_smuggling(&raw) {
                return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
            }
            if raw.to_ascii_lowercase().contains("tok_") {
                return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw}")));
            }
            let clean = check_url_hygiene(&resolved)?;
            let is_same_origin_fixture = (vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw))
                && url_origin(&vm.page_url).is_some_and(|orig| url_origin(&clean) == Some(orig));
            if !vm.policy.net.allowed_hosts.is_empty()
                || (vm.fetch_hook.is_none() && !is_async_fetch_mode(vm) && !is_same_origin_fixture)
            {
                let _ = check_egress_url(&clean, &vm.policy.net)?;
            }
            let has_fix = vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw);
            if !has_fix && vm.fetch_hook.is_none() && is_async_fetch_mode(vm) {
                let method = get_obj_str_prop(vm, oid, KEY_XHR_METHOD).unwrap_or_else(|| "GET".to_string());
                let mut req_headers = Vec::new();
                if let Some(mid) = vm.get_obj_prop_by_name(oid, KEY_XHR_HEADERS).and_then(|w| w.as_map_id()) {
                    if let Some(entries) = vm.maps.get(mid as usize) {
                        for &(kw, vw) in entries {
                            req_headers.push((vm.format_word(kw), vm.format_word(vw)));
                        }
                    }
                }
                let body = args.first().copied().map(|w| word_to_body_bytes(vm, w)).unwrap_or_default();
                let _id = enqueue_fetch_request(vm, &clean, &method, req_headers, body, None, Some(recv))?;
                return Ok(JsWord::UNDEFINED);
            }
            let outcome: Result<String, String> =
                if let Some(fix) = vm.fixtures.get(&clean).or_else(|| vm.fixtures.get(&raw)).cloned() {
                    Ok(fix)
                } else if let Some(hook) = vm.fetch_hook.clone() {
                    (hook.0)(&clean)
                } else {
                    Ok("OK".to_string())
                };
            match outcome {
                Ok(body) => {
                    let bw = vm.alloc_str(body);
                    let ok_txt = vm.alloc_str("OK".to_string());
                    let url_w = vm.alloc_str(clean);
                    vm.set_obj_prop_name(recv, "status", JsWord::from_int(200))?;
                    vm.set_obj_prop_name(recv, "statusText", ok_txt)?;
                    vm.set_obj_prop_name(recv, "responseText", bw)?;
                    vm.set_obj_prop_name(recv, "response", bw)?;
                    vm.set_obj_prop_name(recv, "responseURL", url_w)?;
                    vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, recv, oid, "onload", "load", doc)?;
                }
                Err(err) => {
                    let ew = vm.alloc_str(err);
                    let empty = vm.alloc_str(String::new());
                    vm.set_obj_prop_name(recv, "status", JsWord::from_int(0))?;
                    vm.set_obj_prop_name(recv, "statusText", ew)?;
                    vm.set_obj_prop_name(recv, "responseText", empty)?;
                    vm.set_obj_prop_name(recv, "response", empty)?;
                    vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, recv, oid, "onerror", "error", doc)?;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "getResponseHeader" => {
            let h = args.first().map(|&w| vm.format_word(w).to_ascii_lowercase()).unwrap_or_default();
            let done = vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) == Some(4);
            if !done {
                return Ok(JsWord::NULL);
            }
            if let Some(h_oid) = vm.get_obj_prop_by_name(oid, KEY_XHR_RESP_HEADERS).and_then(|w| w.as_obj_id()) {
                let entries = read_headers_entries(vm, h_oid);
                let matched: Vec<String> = entries.into_iter().filter(|(k, _)| k == &h).map(|(_, v)| v).collect();
                return Ok(if matched.is_empty() { JsWord::NULL } else { vm.alloc_str(matched.join(", ")) });
            }
            let ok = vm.get_obj_prop_by_name(oid, "status").and_then(|w| w.as_int()) == Some(200);
            if ok && h == "content-type" {
                Ok(vm.alloc_str("text/plain; charset=utf-8".to_string()))
            } else {
                Ok(JsWord::NULL)
            }
        }
        "getAllResponseHeaders" => {
            let done = vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) == Some(4);
            if !done {
                return Ok(vm.alloc_str(String::new()));
            }
            if let Some(h_oid) = vm.get_obj_prop_by_name(oid, KEY_XHR_RESP_HEADERS).and_then(|w| w.as_obj_id()) {
                let entries = read_headers_entries(vm, h_oid);
                let mut out = String::new();
                for (k, v) in entries {
                    out.push_str(&k);
                    out.push_str(": ");
                    out.push_str(&v);
                    out.push_str("\r\n");
                }
                return Ok(vm.alloc_str(out));
            }
            let ok = vm.get_obj_prop_by_name(oid, "status").and_then(|w| w.as_int()) == Some(200);
            let out = if ok { "content-type: text/plain; charset=utf-8\r\n" } else { "" };
            Ok(vm.alloc_str(out.to_string()))
        }
        "addEventListener" => mutate_xhr_listener(vm, recv, oid, args, true),
        "removeEventListener" => mutate_xhr_listener(vm, recv, oid, args, false),
        _ => Err(JsTrap::TypeError(format!("unknown XMLHttpRequest.{name}"))),
    }
}

fn mutate_xhr_listener(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    args: &[JsWord],
    add: bool,
) -> Result<JsWord, JsTrap> {
    let ev_ty = args.first().map(|&w| vm.format_word(w).to_ascii_lowercase()).unwrap_or_default();
    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if ev_ty.is_empty() {
        return Ok(JsWord::UNDEFINED);
    }
    let key = format!("\x01{ev_ty}");
    if !add {
        let Some(loid) = vm.get_obj_prop_by_name(oid, KEY_XHR_LISTENERS).and_then(|w| w.as_obj_id()) else {
            return Ok(JsWord::UNDEFINED);
        };
        if let Some(list) = vm.get_obj_prop_by_name(loid, &key).and_then(|w| w.as_arr_id()).and_then(|aid| vm.arrays.get_mut(aid as usize)) {
            list.retain(|&h| h != handler);
        }
        return Ok(JsWord::UNDEFINED);
    }
    if handler.as_func_id().is_none() && handler.as_nat_id().is_none() {
        return Ok(JsWord::UNDEFINED);
    }
    let lobj = match vm.get_obj_prop_by_name(oid, KEY_XHR_LISTENERS) {
        Some(w) if w.as_obj_id().is_some() => w,
        _ => {
            let lo = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(recv, KEY_XHR_LISTENERS, lo)?;
            lo
        }
    };
    let Some(loid) = lobj.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    let arr_w = match vm.get_obj_prop_by_name(loid, &key) {
        Some(w) if w.as_arr_id().is_some() => w,
        _ => {
            let aw = vm.alloc_arr(Vec::new())?;
            vm.set_obj_prop_name(lobj, &key, aw)?;
            aw
        }
    };
    if let Some(list) = arr_w.as_arr_id().and_then(|aid| vm.arrays.get_mut(aid as usize)) {
        if !list.contains(&handler) {
            list.push(handler);
        }
    }
    Ok(JsWord::UNDEFINED)
}

fn fire_xhr_handler(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    prop: &str,
    event_type: &str,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let handler = vm
        .get_obj_prop_by_name(oid, prop)
        .filter(|h| h.as_func_id().is_some() || h.as_nat_id().is_some());
    let key = format!("\x01{}", event_type.to_ascii_lowercase());
    let extra = vm
        .get_obj_prop_by_name(oid, KEY_XHR_LISTENERS)
        .and_then(|w| w.as_obj_id())
        .and_then(|loid| vm.get_obj_prop_by_name(loid, &key))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize))
        .cloned()
        .unwrap_or_default();
    if handler.is_none() && extra.is_empty() {
        return Ok(());
    }
    let ev = vm.alloc_obj(None)?;
    let ty = vm.alloc_str(event_type.to_string());
    vm.set_obj_prop_name(ev, "type", ty)?;
    vm.set_obj_prop_name(ev, "target", recv)?;
    if let Some(h) = handler {
        let _ = vm.call_word(h, recv, &[ev], doc.as_deref_mut())?;
    }
    for h in extra {
        let _ = vm.call_word(h, recv, &[ev], doc.as_deref_mut())?;
    }
    Ok(())
}

// =========================================================================
// WebSocket (Signal-2 egress-gated offline constructor)
// =========================================================================

fn resolve_websocket_url(page_url: &str, raw: &str) -> Result<(String, String), JsTrap> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(JsTrap::TypeError("Failed to construct 'WebSocket': invalid URL".to_string()));
    }
    if url_has_path_smuggling(trimmed) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
    }
    if trimmed.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw}")));
    }
    let low = trimmed.to_ascii_lowercase();
    let ws_url = if low.starts_with("ws://") || low.starts_with("wss://") {
        trimmed.to_string()
    } else if !trimmed.contains("://") && !trimmed.contains(':') {
        let resolved = resolve_page_url(page_url, trimmed);
        if let Some(rest) = resolved.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = resolved.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            return Err(JsTrap::TypeError(format!("Failed to construct 'WebSocket': invalid URL '{raw}'")));
        }
    } else {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
    };
    let parsed = parse_url_components(&ws_url, None)?;
    let http_equiv = if let Some(rest) = parsed.href.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = parsed.href.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        parsed.href.clone()
    };
    Ok((parsed.href, http_equiv))
}

fn init_websocket_obj(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let Some(url_w) = args.first().copied().filter(|&w| w != JsWord::UNDEFINED) else {
        return Err(JsTrap::TypeError("Failed to construct 'WebSocket': 1 argument required".to_string()));
    };
    let raw = vm.format_word(url_w);
    let (ws_href, http_equiv) = match resolve_websocket_url(&vm.page_url, &raw) {
        Ok(pair) => pair,
        Err(e) => {
            if matches!(e, JsTrap::EgressBlocked(_)) {
                vm.egress_attempts.push(raw.trim().to_string());
            }
            return Err(e);
        }
    };
    vm.egress_attempts.push(ws_href.clone());
    let _ = check_url_hygiene(&http_equiv)?;
    if !vm.policy.net.allowed_hosts.is_empty() || vm.fetch_hook.is_none() {
        let _ = check_egress_url(&http_equiv, &vm.policy.net)?;
    }
    let kind_w = vm.alloc_str("WebSocket".to_string());
    let url_val = vm.alloc_str(ws_href);
    let empty_w = vm.alloc_str(String::new());
    let blob_w = vm.alloc_str("blob".to_string());
    for (k, v) in [
        (KEY_KIND, kind_w),
        ("url", url_val),
        ("readyState", JsWord::from_int(0)),
        ("bufferedAmount", JsWord::from_int(0)),
        ("extensions", empty_w),
        ("protocol", empty_w),
        ("binaryType", blob_w),
        ("onopen", JsWord::NULL),
        ("onmessage", JsWord::NULL),
        ("onerror", JsWord::NULL),
        ("onclose", JsWord::NULL),
        ("CONNECTING", JsWord::from_int(0)),
        ("OPEN", JsWord::from_int(1)),
        ("CLOSING", JsWord::from_int(2)),
        ("CLOSED", JsWord::from_int(3)),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(inst)
}

fn call_websocket_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "send" => Ok(JsWord::UNDEFINED),
        "close" => {
            let cur = vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int());
            if cur != Some(3) {
                vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(3))?;
                fire_xhr_handler(vm, recv, oid, "onclose", "close", doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "addEventListener" => mutate_xhr_listener(vm, recv, oid, args, true),
        "removeEventListener" => mutate_xhr_listener(vm, recv, oid, args, false),
        "dispatchEvent" => {
            if let Some(ev_oid) = args.first().and_then(|w| w.as_obj_id()) {
                if let Some(ev_ty) = get_obj_str_prop(vm, ev_oid, "type") {
                    if !ev_ty.is_empty() {
                        let prop = format!("on{}", ev_ty.to_ascii_lowercase());
                        fire_xhr_handler(vm, recv, oid, &prop, &ev_ty, doc)?;
                    }
                }
            }
            Ok(JsWord::TRUE)
        }
        _ => Err(JsTrap::TypeError(format!("unknown WebSocket.{name}"))),
    }
}

// =========================================================================
// Date instance helper
// =========================================================================

fn init_date(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let ms = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(arg) => vm.to_num(arg),
        None => unix_epoch_ms().floor(),
    };
    let kind_w = vm.alloc_str("Date".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_DATE_MS, JsWord::from_f64(ms))?;
    Ok(inst)
}

fn date_parts_utc(ms: f64) -> Option<(i64, u32, u32, i64, i64, i64, i64, i64)> {
    if !ms.is_finite() {
        return None;
    }
    let total_ms = ms as i64;
    let total_secs = total_ms.div_euclid(1_000);
    let rem_ms = total_ms.rem_euclid(1_000);
    let days = total_secs.div_euclid(86_400);
    let day_secs = total_secs.rem_euclid(86_400);
    let dow = (days.saturating_add(4)).rem_euclid(7);
    let hour = day_secs / 3_600;
    let min = (day_secs % 3_600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    Some((year, month, day, dow, hour, min, sec, rem_ms))
}

fn format_date_str_utc(ms: f64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some((y, m, d, dow, _, _, _, _)) = date_parts_utc(ms) else {
        return "Invalid Date".to_string();
    };
    let ds = DAYS.get(dow as usize).copied().unwrap_or("Thu");
    let ms_s = MONTHS.get(m.saturating_sub(1) as usize).copied().unwrap_or("Jan");
    format!("{ds} {ms_s} {d:02} {y:04}")
}

fn format_time_str_utc(ms: f64) -> String {
    let Some((_, _, _, _, h, mi, s, _)) = date_parts_utc(ms) else {
        return "Invalid Date".to_string();
    };
    format!("{h:02}:{mi:02}:{s:02} GMT+0000 (Coordinated Universal Time)")
}

fn refresh_date_own_methods(vm: &mut RegVm, recv: JsWord, oid: u32, new_ms: f64) -> Result<(), JsTrap> {
    if vm.get_obj_prop_by_name(oid, KEY_DATE_MS).is_some() {
        vm.set_obj_prop_name(recv, KEY_DATE_MS, JsWord::from_f64(new_ms))?;
    }
    if vm.get_obj_prop_by_name(oid, "__date_ms").is_some() {
        let ms_w = JsWord::from_f64(new_ms);
        let iso_w = vm.alloc_str(format_epoch_ms_iso(new_ms));
        let utc_w = vm.alloc_str(crate::reg_vm_call::format_utc_ms(new_ms));
        vm.set_obj_prop_name(recv, "__date_ms", ms_w)?;
        for (prop, val) in [
            ("getTime", ms_w),
            ("valueOf", ms_w),
            ("toISOString", iso_w),
            ("toString", iso_w),
            ("toUTCString", utc_w),
            ("toGMTString", utc_w),
        ] {
            if vm.get_obj_prop_by_name(oid, prop).is_some() {
                let fn_w = vm.alloc_native(NativeFn::ConstReturn(val))?;
                vm.set_obj_prop_name(recv, prop, fn_w)?;
            }
        }
    }
    Ok(())
}

fn call_date_ms_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ms = vm
        .get_obj_prop_by_name(oid, KEY_DATE_MS)
        .or_else(|| vm.get_obj_prop_by_name(oid, "__date_ms"))
        .and_then(|w| w.as_f64())
        .unwrap_or(f64::NAN);
    if name == "setTime" {
        let new_ms = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
        refresh_date_own_methods(vm, recv, oid, new_ms)?;
        return Ok(JsWord::from_f64(new_ms));
    }
    match name {
        "getTime" | "valueOf" => Ok(JsWord::from_f64(ms)),
        "getTimezoneOffset" => Ok(if ms.is_finite() { JsWord::from_int(0) } else { JsWord::from_f64(f64::NAN) }),
        "toISOString" | "toString" | "toLocaleString" => Ok(vm.alloc_str(format_epoch_ms_iso(ms))),
        "toJSON" => Ok(if ms.is_finite() { vm.alloc_str(format_epoch_ms_iso(ms)) } else { JsWord::NULL }),
        "toUTCString" | "toGMTString" => Ok(vm.alloc_str(crate::reg_vm_call::format_utc_ms(ms))),
        "toDateString" | "toLocaleDateString" => Ok(vm.alloc_str(format_date_str_utc(ms))),
        "toTimeString" | "toLocaleTimeString" => Ok(vm.alloc_str(format_time_str_utc(ms))),
        "getFullYear" | "getUTCFullYear" | "getMonth" | "getUTCMonth" | "getDate" | "getUTCDate"
        | "getDay" | "getUTCDay" | "getHours" | "getUTCHours" | "getMinutes" | "getUTCMinutes"
        | "getSeconds" | "getUTCSeconds" | "getMilliseconds" | "getUTCMilliseconds" => {
            let Some((y, m, d, dow, h, mi, s, r_ms)) = date_parts_utc(ms) else {
                return Ok(JsWord::from_f64(f64::NAN));
            };
            let v = match name {
                "getFullYear" | "getUTCFullYear" => y as f64,
                "getMonth" | "getUTCMonth" => m.saturating_sub(1) as f64,
                "getDate" | "getUTCDate" => d as f64,
                "getDay" | "getUTCDay" => dow as f64,
                "getHours" | "getUTCHours" => h as f64,
                "getMinutes" | "getUTCMinutes" => mi as f64,
                "getSeconds" | "getUTCSeconds" => s as f64,
                _ => r_ms as f64,
            };
            Ok(JsWord::from_f64(v))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Date.{name}"))),
    }
}

fn format_epoch_ms_iso(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".to_string();
    }
    let total_ms = ms as i64;
    let total_secs = total_ms.div_euclid(1_000);
    let rem_ms = total_ms.rem_euclid(1_000);
    let days = total_secs.div_euclid(86_400);
    let day_secs = total_secs.rem_euclid(86_400);
    let hour = day_secs / 3_600;
    let min = (day_secs % 3_600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{rem_ms:03}Z")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z.saturating_add(719_468);
    let era = if z >= 0 { z } else { z.saturating_sub(146_096) } / 146_097;
    let doe = (z.saturating_sub(era.saturating_mul(146_097))) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64).saturating_add(era.saturating_mul(400));
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y.saturating_add(1) } else { y };
    (year, m as u32, d as u32)
}

// =========================================================================
// Shared ShapeObj slot lookup helpers
// =========================================================================

fn get_obj_str_prop(vm: &RegVm, oid: u32, prop: &str) -> Option<String> {
    let sid = vm.get_obj_prop_by_name(oid, prop)?.as_str_id()?;
    vm.strings.get(sid as usize).cloned()
}

// =========================================================================
// Web Platform APIs: Event, ReadableStream, FontFaceSet, Observers,
// DOMStringMap, CSSStyleDeclaration, HTMLScriptElement, ArrayBuffer, TypedArray
// =========================================================================

fn class_id_by_name(vm: &RegVm, global_name: &str) -> Option<u32> {
    vm.syms
        .get(global_name)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_class_id())
}

fn alloc_web_obj(vm: &mut RegVm, global_name: &str, kind: &str) -> Result<JsWord, JsTrap> {
    let cid = class_id_by_name(vm, global_name);
    let mut proto_oid = None;
    if let Some(c) = cid {
        proto_oid = vm
            .resolve_proto_prop_mut(JsWord::from_class_id(c))?
            .and_then(|w| w.as_obj_id());
    }
    let obj = vm.alloc_obj_with_proto(cid, proto_oid, false, false)?;
    let kw = vm.alloc_str(kind.to_string());
    vm.set_obj_prop_name(obj, KEY_KIND, kw)?;
    Ok(obj)
}

pub(super) fn init_event_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    is_custom: bool,
) -> Result<JsWord, JsTrap> {
    let ev_type = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let get_init_bool = |vm: &RegVm, prop: &str| -> bool {
        init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, prop))
            .is_some_and(|w| vm.is_truthy(w))
    };
    let bubbles = JsWord::from_bool(get_init_bool(vm, "bubbles"));
    let cancelable = JsWord::from_bool(get_init_bool(vm, "cancelable"));
    let composed = JsWord::from_bool(get_init_bool(vm, "composed"));
    let detail = if is_custom {
        init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "detail"))
            .unwrap_or(JsWord::NULL)
    } else {
        JsWord::UNDEFINED
    };
    let kw = vm.alloc_str("Event".to_string());
    let tw = vm.alloc_str(ev_type);
    let ts = JsWord::from_f64(performance_now_ms(vm));
    for (k, v) in [
        (KEY_KIND, kw),
        ("type", tw),
        ("bubbles", bubbles),
        ("cancelable", cancelable),
        ("composed", composed),
        ("defaultPrevented", JsWord::FALSE),
        ("cancelBubble", JsWord::FALSE),
        ("returnValue", JsWord::TRUE),
        ("target", JsWord::NULL),
        ("currentTarget", JsWord::NULL),
        ("timeStamp", ts),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    if is_custom {
        vm.set_obj_prop_name(inst, "detail", detail)?;
    }
    Ok(inst)
}

fn init_ui_event_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    kind_name: &str,
) -> Result<JsWord, JsTrap> {
    let _ = init_event_obj(vm, inst, args, false)?;
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let num_opt = |vm: &RegVm, k: &str, def: i32| -> JsWord {
        init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| !w.is_nullish())
            .map_or(JsWord::from_int(def), |w| JsWord::from_num(vm.to_num(w)))
    };
    let bool_opt = |vm: &RegVm, k: &str| -> JsWord {
        JsWord::from_bool(
            init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, k))
                .is_some_and(|w| vm.is_truthy(w)),
        )
    };
    vm.set_obj_prop_name(inst, "detail", num_opt(vm, "detail", 0))?;
    vm.set_obj_prop_name(inst, "view", JsWord::NULL)?;
    if matches!(kind_name, "MouseEvent" | "PointerEvent" | "WheelEvent") {
        for k in ["clientX", "clientY", "screenX", "screenY", "pageX", "pageY", "button", "buttons"] {
            vm.set_obj_prop_name(inst, k, num_opt(vm, k, 0))?;
        }
        for k in ["ctrlKey", "shiftKey", "altKey", "metaKey"] {
            vm.set_obj_prop_name(inst, k, bool_opt(vm, k))?;
        }
        if kind_name == "PointerEvent" {
            vm.set_obj_prop_name(inst, "pointerId", num_opt(vm, "pointerId", 1))?;
            vm.set_obj_prop_name(inst, "width", num_opt(vm, "width", 1))?;
            vm.set_obj_prop_name(inst, "height", num_opt(vm, "height", 1))?;
            vm.set_obj_prop_name(inst, "pressure", num_opt(vm, "pressure", 0))?;
            let pt = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "pointerType"))
                .filter(|&w| !w.is_nullish())
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let ptw = vm.alloc_str(pt);
            vm.set_obj_prop_name(inst, "pointerType", ptw)?;
            vm.set_obj_prop_name(inst, "isPrimary", bool_opt(vm, "isPrimary"))?;
        } else if kind_name == "WheelEvent" {
            for k in ["deltaX", "deltaY", "deltaZ", "deltaMode"] {
                vm.set_obj_prop_name(inst, k, num_opt(vm, k, 0))?;
            }
        }
    } else if kind_name == "KeyboardEvent" {
        let key_s = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "key"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let code_s = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "code"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let kw = vm.alloc_str(key_s);
        let cw = vm.alloc_str(code_s);
        vm.set_obj_prop_name(inst, "key", kw)?;
        vm.set_obj_prop_name(inst, "code", cw)?;
        vm.set_obj_prop_name(inst, "keyCode", num_opt(vm, "keyCode", 0))?;
        vm.set_obj_prop_name(inst, "which", num_opt(vm, "which", 0))?;
        for k in ["ctrlKey", "shiftKey", "altKey", "metaKey", "repeat"] {
            vm.set_obj_prop_name(inst, k, bool_opt(vm, k))?;
        }
    } else if kind_name == "FocusEvent" {
        let rt = init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "relatedTarget")).unwrap_or(JsWord::NULL);
        vm.set_obj_prop_name(inst, "relatedTarget", rt)?;
    } else if kind_name == "InputEvent" {
        let data = init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "data")).unwrap_or(JsWord::NULL);
        let it = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "inputType"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let itw = vm.alloc_str(it);
        vm.set_obj_prop_name(inst, "data", data)?;
        vm.set_obj_prop_name(inst, "inputType", itw)?;
        vm.set_obj_prop_name(inst, "isComposing", bool_opt(vm, "isComposing"))?;
    } else if kind_name == "TouchEvent" {
        for k in ["touches", "targetTouches", "changedTouches"] {
            let v = match init_oid.and_then(|o| vm.get_obj_prop_by_name(o, k)) {
                Some(w) if w != JsWord::UNDEFINED => w,
                _ => vm.alloc_arr(Vec::new())?,
            };
            vm.set_obj_prop_name(inst, k, v)?;
        }
        for k in ["ctrlKey", "shiftKey", "altKey", "metaKey"] {
            vm.set_obj_prop_name(inst, k, bool_opt(vm, k))?;
        }
    }
    Ok(inst)
}

fn call_event_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "preventDefault" => {
            let cancelable = vm
                .get_obj_prop_by_name(oid, "cancelable")
                .is_some_and(|w| vm.is_truthy(w));
            if cancelable {
                vm.set_obj_prop_name(recv, "defaultPrevented", JsWord::TRUE)?;
                vm.set_obj_prop_name(recv, "returnValue", JsWord::FALSE)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "stopPropagation" => {
            vm.set_obj_prop_name(recv, "cancelBubble", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "stopImmediatePropagation" => {
            vm.set_obj_prop_name(recv, "cancelBubble", JsWord::TRUE)?;
            vm.set_obj_prop_name(recv, "\x01ev_imm_stop", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "composedPath" => vm.alloc_arr(Vec::new()),
        "initEvent" | "initCustomEvent" => {
            let ty = vm.alloc_str(args.first().map(|&w| vm.format_word(w)).unwrap_or_default());
            let bub = JsWord::from_bool(args.get(1).is_some_and(|&w| vm.is_truthy(w)));
            let can = JsWord::from_bool(args.get(2).is_some_and(|&w| vm.is_truthy(w)));
            vm.set_obj_prop_name(recv, "type", ty)?;
            vm.set_obj_prop_name(recv, "bubbles", bub)?;
            vm.set_obj_prop_name(recv, "cancelable", can)?;
            if name == "initCustomEvent" {
                vm.set_obj_prop_name(recv, "detail", args.get(3).copied().unwrap_or(JsWord::NULL))?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Event.{name}"))),
    }
}

pub(super) fn init_rs_state(vm: &mut RegVm, inst: JsWord, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("ReadableStream".to_string());
    let q = vm.alloc_arr(items)?;
    let ctrl = alloc_web_obj(vm, "ReadableStreamDefaultController", "ReadableStreamDefaultController")?;
    vm.set_obj_prop_name(ctrl, KEY_RS_STREAM, inst)?;
    vm.set_obj_prop_name(ctrl, "desiredSize", JsWord::from_int(1))?;
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_RS_QUEUE, q),
        (KEY_RS_CLOSED, JsWord::FALSE),
        (KEY_RS_ERRORED, JsWord::FALSE),
        (KEY_RS_ERR_VAL, JsWord::UNDEFINED),
        (KEY_RS_CTRL, ctrl),
        ("locked", JsWord::FALSE),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(ctrl)
}

fn init_readable_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ctrl = init_rs_state(vm, inst, Vec::new())?;
    if let Some(&src) = args.first() {
        if let Some(src_oid) = src.as_obj_id() {
            if let Some(start_fn) = vm.get_obj_prop_by_name(src_oid, "start") {
                if start_fn.as_func_id().is_some() || start_fn.as_nat_id().is_some() {
                    let _ = vm.call_word(start_fn, src, &[ctrl], doc.as_deref_mut())?;
                }
            }
        }
    }
    Ok(inst)
}

fn call_readable_stream_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "getReader" => {
            if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
                return Err(JsTrap::TypeError("ReadableStream is locked".to_string()));
            }
            vm.set_obj_prop_name(recv, "locked", JsWord::TRUE)?;
            let reader = alloc_web_obj(vm, "ReadableStreamDefaultReader", "ReadableStreamDefaultReader")?;
            let closed = vm.make_resolved_promise(JsWord::UNDEFINED)?;
            vm.set_obj_prop_name(reader, KEY_RS_STREAM, recv)?;
            vm.set_obj_prop_name(reader, "closed", closed)?;
            Ok(reader)
        }
        "cancel" => {
            vm.set_obj_prop_name(recv, KEY_RS_CLOSED, JsWord::TRUE)?;
            vm.make_resolved_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED))
        }
        "pipeThrough" => {
            let readable = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|toid| vm.get_obj_prop_by_name(toid, "readable"));
            Ok(readable.unwrap_or(recv))
        }
        "pipeTo" => vm.make_resolved_promise(JsWord::UNDEFINED),
        "tee" => {
            let items = vm
                .get_obj_prop_by_name(oid, KEY_RS_QUEUE)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                .unwrap_or_default();
            let closed = vm
                .get_obj_prop_by_name(oid, KEY_RS_CLOSED)
                .unwrap_or(JsWord::FALSE);
            let cid = class_id_by_name(vm, "ReadableStream");
            let s1 = vm.alloc_obj(cid)?;
            let _ = init_rs_state(vm, s1, items.clone())?;
            vm.set_obj_prop_name(s1, KEY_RS_CLOSED, closed)?;
            let s2 = vm.alloc_obj(cid)?;
            let _ = init_rs_state(vm, s2, items)?;
            vm.set_obj_prop_name(s2, KEY_RS_CLOSED, closed)?;
            vm.set_obj_prop_name(recv, "locked", JsWord::TRUE)?;
            vm.alloc_arr(vec![s1, s2])
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStream.{name}"))),
    }
}

fn call_rs_controller_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(stream_w) = vm.get_obj_prop_by_name(oid, KEY_RS_STREAM) else {
        return Ok(JsWord::UNDEFINED);
    };
    let Some(soid) = stream_w.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "enqueue" => {
            let chunk = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(soid, KEY_RS_QUEUE).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(chunk);
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "close" | "terminate" => {
            vm.set_obj_prop_name(stream_w, KEY_RS_CLOSED, JsWord::TRUE)?;
            vm.set_obj_prop_name(recv, "desiredSize", JsWord::from_int(0))?;
            Ok(JsWord::UNDEFINED)
        }
        "error" => {
            let err_val = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            vm.set_obj_prop_name(stream_w, KEY_RS_ERRORED, JsWord::TRUE)?;
            vm.set_obj_prop_name(stream_w, KEY_RS_ERR_VAL, err_val)?;
            vm.set_obj_prop_name(recv, "desiredSize", JsWord::NULL)?;
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStreamDefaultController.{name}"))),
    }
}

fn call_rs_reader_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(stream_w) = vm.get_obj_prop_by_name(oid, KEY_RS_STREAM) else {
        return Ok(JsWord::UNDEFINED);
    };
    let Some(soid) = stream_w.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "read" => {
            if vm.get_obj_prop_by_name(soid, KEY_RS_ERRORED).is_some_and(|w| vm.is_truthy(w)) {
                let reason = vm.get_obj_prop_by_name(soid, KEY_RS_ERR_VAL).unwrap_or(JsWord::UNDEFINED);
                return vm.make_rejected_promise(reason);
            }
            let next = vm
                .get_obj_prop_by_name(soid, KEY_RS_QUEUE)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get_mut(aid as usize))
                .and_then(|arr| if arr.is_empty() { None } else { Some(arr.remove(0)) });
            let res = vm.alloc_obj(None)?;
            match next {
                Some(val) => {
                    vm.set_obj_prop_name(res, "value", val)?;
                    vm.set_obj_prop_name(res, "done", JsWord::FALSE)?;
                }
                None => {
                    vm.set_obj_prop_name(res, "value", JsWord::UNDEFINED)?;
                    vm.set_obj_prop_name(res, "done", JsWord::TRUE)?;
                }
            }
            vm.make_resolved_promise(res)
        }
        "releaseLock" => {
            vm.set_obj_prop_name(stream_w, "locked", JsWord::FALSE)?;
            Ok(JsWord::UNDEFINED)
        }
        "cancel" => {
            vm.set_obj_prop_name(stream_w, KEY_RS_CLOSED, JsWord::TRUE)?;
            vm.set_obj_prop_name(stream_w, "locked", JsWord::FALSE)?;
            vm.make_resolved_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED))
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStreamDefaultReader.{name}"))),
    }
}

pub(crate) fn make_or_get_font_face_set(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_FONTS);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = alloc_web_obj(vm, "FontFaceSet", "FontFaceSet")?;
    let loaded = vm.alloc_str("loaded".to_string());
    let ready = vm.make_resolved_promise(obj)?;
    for (k, v) in [
        ("status", loaded),
        ("size", JsWord::from_int(0)),
        ("ready", ready),
        ("onloading", JsWord::NULL),
        ("onloadingdone", JsWord::NULL),
        ("onloadingerror", JsWord::NULL),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

fn call_font_face_set_method(
    vm: &mut RegVm,
    recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "load" => {
            let arr = vm.alloc_arr(Vec::new())?;
            vm.make_resolved_promise(arr)
        }
        "check" | "dispatchEvent" => Ok(JsWord::TRUE),
        "add" => Ok(recv),
        "delete" | "has" => Ok(JsWord::FALSE),
        "clear" | "forEach" | "addEventListener" | "removeEventListener" => Ok(JsWord::UNDEFINED),
        "keys" | "values" | "entries" => vm.alloc_arr(Vec::new()),
        _ => Err(JsTrap::TypeError(format!("unknown FontFaceSet.{name}"))),
    }
}

fn init_observer_kind(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
    obs_kind: &str,
) -> Result<JsWord, JsTrap> {
    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if !is_callable_word(cb) {
        return Err(JsTrap::TypeError(format!("{obs_kind} callback must be a function")));
    }
    let kw = vm.alloc_str("Observer".to_string());
    let okw = vm.alloc_str(obs_kind.to_string());
    let queue = vm.alloc_arr(Vec::new())?;
    let targets = vm.alloc_arr(Vec::new())?;
    for (k, v) in [
        (KEY_KIND, kw),
        ("\x01obs_kind", okw),
        ("\x01obs_cb", cb),
        ("\x01obs_queue", queue),
        ("\x01obs_targets", targets),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    let list_key = match obs_kind {
        "MutationObserver" => {
            if let Some(d) = doc.as_deref_mut() {
                let obs_id = d.create_mutation_observer();
                vm.set_obj_prop_name(inst, "\x01obs_doc_id", JsWord::from_int(obs_id as i32))?;
            }
            KEY_MO_INSTANCES
        }
        "IntersectionObserver" => {
            let init_oid = args.get(1).and_then(|w| w.as_obj_id());
            let root = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "root"))
                .unwrap_or(JsWord::NULL);
            let rm_s = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "rootMargin"))
                .filter(|&w| !w.is_nullish())
                .map_or_else(|| "0px".to_string(), |w| vm.format_word(w));
            let rm = vm.alloc_str(rm_s);
            vm.set_obj_prop_name(inst, "root", root)?;
            vm.set_obj_prop_name(inst, "rootMargin", rm)?;
            KEY_IO_INSTANCES
        }
        "PerformanceObserver" => KEY_PO_INSTANCES,
        _ => KEY_RO_INSTANCES,
    };
    let aid = ensure_global_arr_id(vm, list_key)?;
    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
        arr.push(inst);
    }
    Ok(inst)
}

fn parse_mo_init(vm: &RegVm, init_word: Option<JsWord>) -> Result<crate::html_dom::dom_shadow::MutationObserverInit, JsTrap> {
    let Some(oid) = init_word.and_then(|w| w.as_obj_id()) else {
        return Err(JsTrap::TypeError("MutationObserver.observe requires options object".to_string()));
    };
    let bprop = |k: &str| -> Option<bool> {
        vm.get_obj_prop_by_name(oid, k)
            .filter(|&w| w != JsWord::UNDEFINED)
            .map(|w| vm.is_truthy(w))
    };
    let mut init = crate::html_dom::dom_shadow::MutationObserverInit {
        child_list: bprop("childList").unwrap_or(false),
        attributes: bprop("attributes").unwrap_or(false),
        character_data: bprop("characterData").unwrap_or(false),
        subtree: bprop("subtree").unwrap_or(false),
        attribute_old_value: bprop("attributeOldValue").unwrap_or(false),
        character_data_old_value: bprop("characterDataOldValue").unwrap_or(false),
        attribute_filter: Vec::new(),
    };
    if let Some(faid) = vm.get_obj_prop_by_name(oid, "attributeFilter").and_then(|w| w.as_arr_id()) {
        if let Some(items) = vm.arrays.get(faid as usize) {
            for &w in items {
                init.attribute_filter.push(vm.format_word(w).trim().to_ascii_lowercase());
            }
        }
        if bprop("attributes").is_none() {
            init.attributes = true;
        }
    }
    if init.attribute_old_value && bprop("attributes").is_none() {
        init.attributes = true;
    }
    if init.character_data_old_value && bprop("characterData").is_none() {
        init.character_data = true;
    }
    Ok(init)
}

fn mutation_record_to_js(vm: &mut RegVm, rec: &crate::html_dom::dom_shadow::MutationRecord) -> Result<JsWord, JsTrap> {
    let obj = vm.alloc_obj(None)?;
    let ty_w = vm.alloc_str(rec.record_type.clone());
    let added: Vec<JsWord> = rec.added_nodes.iter().map(|&n| JsWord::from_elem_id(n as u32)).collect();
    let removed: Vec<JsWord> = rec.removed_nodes.iter().map(|&n| JsWord::from_elem_id(n as u32)).collect();
    let added_w = vm.alloc_arr(added)?;
    let removed_w = vm.alloc_arr(removed)?;
    let attr_w = rec.attribute_name.as_ref().map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
    let old_w = rec.old_value.as_ref().map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
    for (k, v) in [
        ("type", ty_w),
        ("target", JsWord::from_elem_id(rec.target as u32)),
        ("addedNodes", added_w),
        ("removedNodes", removed_w),
        ("previousSibling", JsWord::NULL),
        ("nextSibling", JsWord::NULL),
        ("attributeName", attr_w),
        ("attributeNamespace", JsWord::NULL),
        ("oldValue", old_w),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    Ok(obj)
}

fn call_observer_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let obs_kind = get_obj_str_prop(vm, oid, "\x01obs_kind").unwrap_or_default();
    match name {
        "observe" => {
            let target_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if obs_kind == "MutationObserver" {
                let init = parse_mo_init(vm, args.get(1).copied())?;
                if let Some(d) = doc.as_deref_mut() {
                    let nid = if let Some(eid) = target_w.as_elem_id() {
                        eid as usize
                    } else if target_w.as_host() == Some(HostBuiltin::Document) {
                        d.root
                    } else {
                        return Ok(JsWord::UNDEFINED);
                    };
                    let obs_id = match vm.get_obj_prop_by_name(oid, "\x01obs_doc_id").and_then(|w| w.as_int()) {
                        Some(id) if id >= 0 => id as usize,
                        _ => {
                            let id = d.create_mutation_observer();
                            vm.set_obj_prop_name(recv, "\x01obs_doc_id", JsWord::from_int(id as i32))?;
                            id
                        }
                    };
                    d.observe_mutations(obs_id, nid, init)?;
                }
            } else if target_w.as_elem_id().is_some() {
                if let Some(t_aid) = vm.get_obj_prop_by_name(oid, "\x01obs_targets").and_then(|w| w.as_arr_id()) {
                    let already = vm.arrays.get(t_aid as usize).is_some_and(|arr| {
                        arr.iter().any(|w| {
                            w.as_obj_id()
                                .and_then(|to| vm.get_obj_prop_by_name(to, "elem"))
                                == Some(target_w)
                        })
                    });
                    if !already {
                        let entry = vm.alloc_obj(None)?;
                        vm.set_obj_prop_name(entry, "elem", target_w)?;
                        vm.set_obj_prop_name(entry, "last_isect", JsWord::NULL)?;
                        vm.set_obj_prop_name(entry, "last_ratio", JsWord::from_f64(-1.0))?;
                        vm.set_obj_prop_name(entry, "last_w", JsWord::from_f64(-1.0))?;
                        vm.set_obj_prop_name(entry, "last_h", JsWord::from_f64(-1.0))?;
                        if let Some(arr) = vm.arrays.get_mut(t_aid as usize) {
                            arr.push(entry);
                        }
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "unobserve" => {
            let target_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(t_aid) = vm.get_obj_prop_by_name(oid, "\x01obs_targets").and_then(|w| w.as_arr_id()) {
                let kept: Vec<JsWord> = vm
                    .arrays
                    .get(t_aid as usize)
                    .map(|arr| {
                        arr.iter()
                            .copied()
                            .filter(|w| {
                                w.as_obj_id()
                                    .and_then(|to| vm.get_obj_prop_by_name(to, "elem"))
                                    != Some(target_w)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(arr) = vm.arrays.get_mut(t_aid as usize) {
                    *arr = kept;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "disconnect" => {
            if obs_kind == "MutationObserver" {
                if let (Some(d), Some(id)) = (
                    doc.as_deref_mut(),
                    vm.get_obj_prop_by_name(oid, "\x01obs_doc_id").and_then(|w| w.as_int()),
                ) {
                    if id >= 0 {
                        d.disconnect_mutation_observer(id as usize);
                    }
                }
            }
            if let Some(t_aid) = vm.get_obj_prop_by_name(oid, "\x01obs_targets").and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(t_aid as usize) {
                    arr.clear();
                }
            }
            if let Some(q_aid) = vm.get_obj_prop_by_name(oid, "\x01obs_queue").and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(q_aid as usize) {
                    arr.clear();
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "takeRecords" => {
            let mut out = vm
                .get_obj_prop_by_name(oid, "\x01obs_queue")
                .and_then(|w| w.as_arr_id())
                .and_then(|q_aid| vm.arrays.get_mut(q_aid as usize).map(std::mem::take))
                .unwrap_or_default();
            if obs_kind == "MutationObserver" {
                if let (Some(d), Some(id)) = (
                    doc.as_deref_mut(),
                    vm.get_obj_prop_by_name(oid, "\x01obs_doc_id").and_then(|w| w.as_int()),
                ) {
                    if id >= 0 {
                        for rec in d.take_mutation_records(id as usize) {
                            out.push(mutation_record_to_js(vm, &rec)?);
                        }
                    }
                }
            }
            vm.alloc_arr(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Observer.{name}"))),
    }
}

pub(crate) fn make_media_query_list(vm: &mut RegVm, q_arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let q = q_arg.map(|w| vm.format_word(w)).unwrap_or_default();
    let obj = alloc_web_obj(vm, "MediaQueryList", "MediaQueryList")?;
    let mw = vm.alloc_str(q);
    for (k, v) in [
        ("matches", JsWord::FALSE),
        ("media", mw),
        ("onchange", JsWord::NULL),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    Ok(obj)
}

fn call_inert_event_target_method(
    _vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" | "removeEventListener" | "addListener" | "removeListener" => {
            Ok(JsWord::UNDEFINED)
        }
        "dispatchEvent" => Ok(JsWord::TRUE),
        _ => Err(JsTrap::TypeError(format!("unknown MediaQueryList.{name}"))),
    }
}

pub(crate) fn make_or_get_dom_string_map(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let key = format!("\x01ds:{eid}");
    let sym = vm.syms.intern(&key);
    let (obj, freshly_created) = if let Some(&cached) = vm.globals.get(&sym) {
        (cached, false)
    } else {
        let cid = class_id_by_name(vm, "DOMStringMap");
        let poid = cid
            .and_then(|c| vm.resolve_proto_prop_mut(JsWord::from_class_id(c)).ok().flatten())
            .and_then(|w| w.as_obj_id());
        let o = vm.alloc_obj_with_proto(cid, poid, false, false)?;
        vm.globals.insert(sym, o);
        (o, true)
    };
    if freshly_created {
        if let Some(d) = doc {
            for (k, v) in d.dataset_entries(eid as usize) {
                let vw = vm.alloc_str(v);
                vm.set_obj_prop_name(obj, &k, vw)?;
            }
        }
    }
    Ok(obj)
}

fn kebab_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper = false;
    for ch in s.trim().chars() {
        if ch == '-' {
            upper = !out.is_empty();
        } else if upper {
            out.push(ch.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(4));
    for ch in s.trim().chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn collect_css_style_snap(vm: &RegVm, oid: u32) -> String {
    let Some(o) = vm.objects.get(oid as usize) else {
        return String::new();
    };
    let syms = vm.shapes.prop_syms(o.shape);
    let mut parts = Vec::new();
    for (idx, &sym) in syms.iter().enumerate() {
        let key = vm.syms.resolve(sym);
        if key.starts_with('\x01') || key == "cssText" || key == "length" {
            continue;
        }
        let Some(&val_w) = o.slots.get(idx) else { continue };
        if val_w == JsWord::UNDEFINED || val_w == JsWord::NULL {
            continue;
        }
        let val = vm.format_word(val_w);
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            parts.push(format!("{}: {};", camel_to_kebab(key), trimmed));
        }
    }
    parts.join(" ")
}

fn apply_css_text_props(vm: &mut RegVm, obj: JsWord, raw: &str) -> Result<(), JsTrap> {
    for decl in raw.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            let camel = kebab_to_camel(k);
            if !camel.is_empty() && !camel.starts_with('\x01') {
                let vw = vm.alloc_str(v.trim().to_string());
                vm.set_obj_prop_name(obj, &camel, vw)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn make_or_get_css_style(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let key = format!("\x01st:{eid}");
    let sym = vm.syms.intern(&key);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
    vm.set_obj_prop_name(obj, KEY_ST_ELEM, JsWord::from_elem_id(eid))?;
    let raw_css = doc
        .and_then(|d| d.get_attr(eid as usize, "style"))
        .unwrap_or("")
        .to_string();
    let raw_w = vm.alloc_str(raw_css.clone());
    vm.set_obj_prop_name(obj, "cssText", raw_w)?;
    if !raw_css.is_empty() {
        apply_css_text_props(vm, obj, &raw_css)?;
    }
    let snap = obj.as_obj_id().map_or_else(String::new, |oid| collect_css_style_snap(vm, oid));
    let snap_w = vm.alloc_str(snap);
    vm.set_obj_prop_name(obj, KEY_ST_LAST_CSS, raw_w)?;
    vm.set_obj_prop_name(obj, KEY_ST_SNAP, snap_w)?;
    let arr_id = ensure_global_arr_id(vm, KEY_ST_INSTANCES)?;
    if let Some(arr) = vm.arrays.get_mut(arr_id as usize) {
        arr.push(obj);
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

pub(crate) fn sync_dirty_css_styles(vm: &mut RegVm, doc: &mut Document) -> Result<(), JsTrap> {
    let items = vm
        .syms
        .get(KEY_ST_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for st_w in items {
        let Some(oid) = st_w.as_obj_id() else { continue };
        let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_ST_ELEM).and_then(|w| w.as_elem_id()) else {
            continue;
        };
        let last_css = get_obj_str_prop(vm, oid, KEY_ST_LAST_CSS).unwrap_or_default();
        let last_snap = get_obj_str_prop(vm, oid, KEY_ST_SNAP).unwrap_or_default();
        let cur_css = get_obj_str_prop(vm, oid, "cssText").unwrap_or_default();
        if cur_css != last_css {
            let _ = doc.set_attr(eid as usize, "style", &cur_css);
            apply_css_text_props(vm, st_w, &cur_css)?;
            let next_snap = collect_css_style_snap(vm, oid);
            let css_w = vm.alloc_str(cur_css);
            let snap_w = vm.alloc_str(next_snap);
            vm.set_obj_prop_name(st_w, KEY_ST_LAST_CSS, css_w)?;
            vm.set_obj_prop_name(st_w, KEY_ST_SNAP, snap_w)?;
        } else {
            let cur_snap = collect_css_style_snap(vm, oid);
            if cur_snap != last_snap {
                let _ = doc.set_attr(eid as usize, "style", &cur_snap);
                let css_w = vm.alloc_str(cur_snap);
                vm.set_obj_prop_name(st_w, "cssText", css_w)?;
                vm.set_obj_prop_name(st_w, KEY_ST_LAST_CSS, css_w)?;
                vm.set_obj_prop_name(st_w, KEY_ST_SNAP, css_w)?;
            }
        }
    }
    Ok(())
}

fn call_css_style_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_prop = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let camel = kebab_to_camel(&raw_prop);
    match name {
        "setProperty" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let vw = vm.alloc_str(val);
            if !raw_prop.is_empty() && !raw_prop.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &raw_prop, vw)?;
            }
            if !camel.is_empty() && !camel.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &camel, vw)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "getPropertyValue" => {
            let found = vm
                .get_obj_prop_by_name(oid, &raw_prop)
                .or_else(|| vm.get_obj_prop_by_name(oid, &camel))
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            Ok(vm.alloc_str(found))
        }
        "removeProperty" => {
            let prev = vm
                .get_obj_prop_by_name(oid, &raw_prop)
                .or_else(|| vm.get_obj_prop_by_name(oid, &camel))
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let empty = vm.alloc_str(String::new());
            if !raw_prop.is_empty() && !raw_prop.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &raw_prop, empty)?;
            }
            if !camel.is_empty() && !camel.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &camel, empty)?;
            }
            Ok(vm.alloc_str(prev))
        }
        "item" => Ok(vm.alloc_str(String::new())),
        _ => Err(JsTrap::TypeError(format!("unknown CSSStyleDeclaration.{name}"))),
    }
}

pub(crate) fn make_or_get_current_script_stub(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_CUR_SCRIPT);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = alloc_web_obj(vm, "HTMLScriptElement", "HTMLScriptElement")?;
    let tag_w = vm.alloc_str("SCRIPT".to_string());
    let empty_w = vm.alloc_str(String::new());
    let children = vm.alloc_arr(Vec::new())?;
    let child_nodes = vm.alloc_arr(Vec::new())?;
    let ds = vm.alloc_obj(class_id_by_name(vm, "DOMStringMap"))?;
    let st = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
    for (k, v) in [
        ("tagName", tag_w),
        ("nodeName", tag_w),
        ("nodeType", JsWord::from_int(1)),
        ("previousElementSibling", JsWord::NULL),
        ("nextElementSibling", JsWord::NULL),
        ("previousSibling", JsWord::NULL),
        ("nextSibling", JsWord::NULL),
        ("firstChild", JsWord::NULL),
        ("lastChild", JsWord::NULL),
        ("parentElement", JsWord::NULL),
        ("parentNode", JsWord::NULL),
        ("ownerDocument", JsWord::from_host(HostBuiltin::Document)),
        ("isConnected", JsWord::TRUE),
        ("children", children),
        ("childNodes", child_nodes),
        ("async", JsWord::FALSE),
        ("defer", JsWord::FALSE),
        ("type", empty_w),
        ("src", empty_w),
        ("text", empty_w),
        ("textContent", empty_w),
        ("dataset", ds),
        ("style", st),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

fn call_html_script_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "remove" | "setAttribute" | "removeAttribute" | "addEventListener"
        | "removeEventListener" | "focus" | "blur" | "click"
        | "append" | "prepend" | "before" | "after" | "replaceWith"
        | "insertAdjacentHTML" | "insertAdjacentElement" | "insertAdjacentText" => Ok(JsWord::UNDEFINED),
        "getAttribute" | "closest" | "querySelector" | "getRootNode" => Ok(JsWord::NULL),
        "hasAttribute" | "toggleAttribute" | "hasAttributes" | "matches"
        | "contains" | "isSameNode" | "isEqualNode" | "hasChildNodes" => Ok(JsWord::FALSE),
        "dispatchEvent" => Ok(JsWord::TRUE),
        "querySelectorAll" | "getAttributeNames" | "getClientRects" => vm.alloc_arr(Vec::new()),
        "getBoundingClientRect" => {
            let r = vm.alloc_obj(None)?;
            let z = JsWord::from_int(0);
            for k in ["top", "left", "right", "bottom", "width", "height", "x", "y"] {
                vm.set_obj_prop_name(r, k, z)?;
            }
            Ok(r)
        }
        _ => Err(JsTrap::TypeError(format!("unknown HTMLScriptElement.{name}"))),
    }
}

pub(crate) fn make_or_get_dom_implementation(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_IMPL);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = vm.alloc_obj(None)?;
    let kw = vm.alloc_str("DOMImplementation".to_string());
    vm.set_obj_prop_name(obj, KEY_KIND, kw)?;
    vm.globals.insert(sym, obj);
    Ok(obj)
}

fn call_dom_implementation_method(
    vm: &mut RegVm,
    recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "hasFeature" => Ok(JsWord::TRUE),
        "createHTMLDocument" => {
            let title = args
                .first()
                .copied()
                .filter(|&w| !w.is_nullish())
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let obj = alloc_web_obj(vm, "HTMLDocument", "HTMLDocument")?;
            let title_w = vm.alloc_str(title);
            let doc_name_w = vm.alloc_str("#document".to_string());
            let ready_w = vm.alloc_str("complete".to_string());
            let (html_w, head_w, body_w) = if let Some(d) = doc {
                if d.nodes.len().saturating_add(3) >= 8_192 {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let html_id = d.create_element("html");
                let head_id = d.create_element("head");
                let body_id = d.create_element("body");
                let _ = d.append_child(html_id, head_id);
                let _ = d.append_child(html_id, body_id);
                (
                    JsWord::from_elem_id(html_id as u32),
                    JsWord::from_elem_id(head_id as u32),
                    JsWord::from_elem_id(body_id as u32),
                )
            } else {
                (JsWord::NULL, JsWord::NULL, JsWord::NULL)
            };
            for (k, v) in [
                ("nodeType", JsWord::from_int(9)),
                ("nodeName", doc_name_w),
                ("nodeValue", JsWord::NULL),
                ("textContent", JsWord::NULL),
                ("title", title_w),
                ("readyState", ready_w),
                ("documentElement", html_w),
                ("head", head_w),
                ("body", body_w),
                ("implementation", recv),
                ("defaultView", JsWord::NULL),
            ] {
                vm.set_obj_prop_name(obj, k, v)?;
            }
            Ok(obj)
        }
        _ => Err(JsTrap::TypeError(format!("unknown DOMImplementation.{name}"))),
    }
}

pub(crate) fn collect_elements_by_name(d: &Document, root: usize, target: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(nid) = stack.pop() {
        if d.get_attr(nid, "name") == Some(target) {
            out.push(nid);
        }
        if let Some(n) = d.node(nid) {
            for &c in n.children.iter().rev() {
                stack.push(c);
            }
        }
    }
    out
}

pub(crate) fn make_created_event(vm: &mut RegVm, ev_type: &str) -> Result<JsWord, JsTrap> {
    let ev = alloc_web_obj(vm, "Event", "Event")?;
    let tw = vm.alloc_str(ev_type.to_string());
    let empty_w = vm.alloc_str(String::new());
    for (k, v) in [
        ("type", tw),
        ("bubbles", JsWord::FALSE),
        ("cancelable", JsWord::FALSE),
        ("composed", JsWord::FALSE),
        ("defaultPrevented", JsWord::FALSE),
        ("cancelBubble", JsWord::FALSE),
        ("returnValue", JsWord::TRUE),
        ("eventPhase", JsWord::from_int(0)),
        ("timeStamp", JsWord::from_f64(performance_now_ms(vm))),
        ("target", JsWord::NULL),
        ("currentTarget", JsWord::NULL),
        ("isTrusted", JsWord::FALSE),
        ("key", empty_w),
    ] {
        vm.set_obj_prop_name(ev, k, v)?;
    }
    Ok(ev)
}

fn call_html_document_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name == "createTreeWalker" {
        return make_tree_walker(vm, args, doc.as_deref());
    }
    if name == "createEvent" {
        let ev_ty = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
        return make_created_event(vm, &ev_ty);
    }
    if name == "createRange" {
        return make_document_range(vm, doc);
    }
    if name == "createElementNS" {
        let qname = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
        let Some(d) = doc else {
            let tag = validate_create_tag_opts(&qname, true, false)?;
            let inst = alloc_web_obj(vm, "HTMLElement", "HTMLElement")?;
            let _ = init_web_kind(vm, inst, "HTMLElement")?;
            let tw = vm.alloc_str(tag.to_ascii_uppercase());
            vm.set_obj_prop_name(inst, "tagName", tw)?;
            vm.set_obj_prop_name(inst, "nodeName", tw)?;
            return Ok(inst);
        };
        return doc_create_element_checked(d, &qname, true);
    }
    let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let Some(d) = doc else {
        return match name {
            "createElement" => {
                let tag = validate_create_tag_opts(&arg, false, true)?;
                let inst = alloc_web_obj(vm, "HTMLElement", "HTMLElement")?;
                let _ = init_web_kind(vm, inst, "HTMLElement")?;
                let tw = vm.alloc_str(tag.to_ascii_uppercase());
                vm.set_obj_prop_name(inst, "tagName", tw)?;
                vm.set_obj_prop_name(inst, "nodeName", tw)?;
                Ok(inst)
            }
            "createDocumentFragment" => {
                let inst = alloc_web_obj(vm, "DocumentFragment", "DocumentFragment")?;
                init_web_kind(vm, inst, "DocumentFragment")
            }
            "createTextNode" => {
                let inst = alloc_web_obj(vm, "Text", "Text")?;
                init_char_data_text(vm, inst, args, None)
            }
            "createComment" => {
                let inst = alloc_web_obj(vm, "Comment", "Comment")?;
                init_char_data_comment(vm, inst, args, None)
            }
            "hasFocus" => Ok(JsWord::FALSE),
            "getSelection" | "querySelector" | "getElementById" | "elementFromPoint" => Ok(JsWord::NULL),
            "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName"
            | "getElementsByName" | "getAnimations" => vm.alloc_arr(Vec::new()),
            "importNode" | "adoptNode" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
            "write" | "writeln" | "addEventListener" | "removeEventListener" => Ok(JsWord::UNDEFINED),
            "dispatchEvent" => Ok(JsWord::TRUE),
            _ => Ok(JsWord::NULL),
        };
    };
    let root_id = vm
        .get_obj_prop_by_name(oid, "documentElement")
        .and_then(|w| w.as_elem_id())
        .map_or(d.root, |id| id as usize);
    match name {
        "createElement" => doc_create_element_checked_inert(d, &arg, false),
        "createTextNode" => {
            if d.nodes.len() >= 8_192 {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsWord::from_elem_id(d.create_text(&arg) as u32))
        }
        "createDocumentFragment" => {
            if d.nodes.len() >= 8_192 {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
        }
        "createComment" => {
            if d.nodes.len() >= 8_192 {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsWord::from_elem_id(d.create_comment(&arg) as u32))
        }
        "querySelector" => Ok(d
            .query_selector_all_in(root_id, &arg)
            .into_iter()
            .next()
            .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
        "querySelectorAll" => elems_to_arr(vm, d.query_selector_all_in(root_id, &arg)),
        "getElementsByTagName" => elems_to_arr(vm, d.get_elements_by_tag_name_in(root_id, &arg)),
        "getElementsByClassName" => elems_to_arr(vm, d.get_elements_by_class_name_in(root_id, &arg)),
        "getElementsByName" => elems_to_arr(vm, collect_elements_by_name(d, root_id, &arg)),
        "getElementById" => Ok(d
            .get_element_by_id(&arg)
            .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
        "importNode" | "adoptNode" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
        "hasFocus" => Ok(JsWord::FALSE),
        "getSelection" | "elementFromPoint" => Ok(JsWord::NULL),
        "getAnimations" => vm.alloc_arr(Vec::new()),
        "addEventListener" | "removeEventListener" | "write" | "writeln" => Ok(JsWord::UNDEFINED),
        "dispatchEvent" => {
            let _ = recv;
            Ok(JsWord::TRUE)
        }
        _ => Err(JsTrap::TypeError(format!("unknown HTMLDocument.{name}"))),
    }
}

pub(crate) fn make_tree_walker(
    vm: &mut RegVm,
    args: &[JsWord],
    _doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let root = args.first().copied().unwrap_or(JsWord::NULL);
    let what = match args.get(1).copied() {
        None | Some(JsWord::UNDEFINED) => -1,
        Some(w) => w.as_int().unwrap_or_else(|| vm.to_num(w) as i64 as i32),
    };
    let filter = args.get(2).copied().unwrap_or(JsWord::NULL);
    let obj = vm.alloc_obj(None)?;
    let kw = vm.alloc_str("TreeWalker".to_string());
    for (k, v) in [
        (KEY_KIND, kw),
        ("root", root),
        ("currentNode", root),
        ("whatToShow", JsWord::from_int(what)),
        ("filter", filter),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    Ok(obj)
}

fn tw_resolve_node_id(vm: &RegVm, w: JsWord, d: &Document) -> Option<usize> {
    if let Some(eid) = w.as_elem_id() {
        return Some(eid as usize);
    }
    if w.as_host() == Some(HostBuiltin::Document) {
        return Some(d.root);
    }
    if let Some(oid) = w.as_obj_id() {
        return vm
            .get_obj_prop_by_name(oid, "documentElement")
            .and_then(|e| e.as_elem_id())
            .map(|e| e as usize);
    }
    None
}

fn tw_sibling_of(d: &Document, id: usize, forward: bool) -> Option<usize> {
    let pid = d.node(id)?.parent?;
    let children = &d.node(pid)?.children;
    let pos = children.iter().position(|&c| c == id)?;
    if forward {
        children.get(pos + 1).copied()
    } else {
        pos.checked_sub(1).and_then(|i| children.get(i)).copied()
    }
}

fn tw_node_word(id: usize, root_id: usize, root_word: JsWord) -> JsWord {
    if id == root_id && !root_word.is_nullish() {
        root_word
    } else {
        JsWord::from_elem_id(id as u32)
    }
}

fn tw_filter_res(
    vm: &mut RegVm,
    what_to_show: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    id: usize,
    root_id: usize,
    root_word: JsWord,
) -> Result<i32, JsTrap> {
    let mask = {
        let Some(d) = doc.as_deref() else {
            return Ok(2);
        };
        let ntype: u32 = if d.element(id).is_some() {
            1
        } else if d.is_comment(id) {
            8
        } else if d.is_document_fragment(id) {
            11
        } else if matches!(d.node(id).map(|n| &n.kind), Some(crate::html_dom::NodeKind::Document)) {
            9
        } else {
            3
        };
        1u32 << (ntype - 1)
    };
    if (what_to_show & mask) == 0 {
        return Ok(3);
    }
    if filter.is_nullish() {
        return Ok(1);
    }
    let nw = tw_node_word(id, root_id, root_word);
    let res = if let Some(foid) = filter.as_obj_id() {
        if let Some(cb) = vm.get_obj_prop_by_name(foid, "acceptNode") {
            if cb.is_nullish() {
                return Ok(1);
            }
            vm.call_word(cb, filter, &[nw], doc.as_deref_mut())?
        } else {
            return Ok(1);
        }
    } else {
        vm.call_word(filter, JsWord::UNDEFINED, &[nw], doc.as_deref_mut())?
    };
    Ok(res.as_int().or_else(|| res.as_f64().map(|f| f as i32)).unwrap_or(1))
}

fn tw_next_node(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
) -> Result<Option<usize>, JsTrap> {
    let mut n = cur_id;
    let mut try_children = true;
    for _ in 0..8_192 {
        let next_step = {
            let Some(d) = doc.as_deref() else {
                return Ok(None);
            };
            if try_children {
                if let Some(c) = d.node(n).and_then(|nd| nd.children.first().copied()) {
                    Some((c, true))
                } else if n == root_id {
                    return Ok(None);
                } else if let Some(sib) = tw_sibling_of(d, n, true) {
                    Some((sib, true))
                } else {
                    d.node(n).and_then(|nd| nd.parent).map(|p| (p, false))
                }
            } else if n == root_id {
                return Ok(None);
            } else if let Some(sib) = tw_sibling_of(d, n, true) {
                Some((sib, true))
            } else {
                d.node(n).and_then(|nd| nd.parent).map(|p| (p, false))
            }
        };
        let Some((cand, check)) = next_step else {
            return Ok(None);
        };
        n = cand;
        if check {
            let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
            if r == 1 {
                return Ok(Some(n));
            }
            try_children = r != 2;
        } else {
            try_children = false;
        }
    }
    Ok(None)
}

fn tw_prev_node(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
) -> Result<Option<usize>, JsTrap> {
    let mut n = cur_id;
    let mut climbing = true;
    for _ in 0..8_192 {
        if !climbing {
            let last_opt = doc
                .as_deref()
                .and_then(|d| d.node(n).and_then(|nd| nd.children.last().copied()));
            if let Some(last) = last_opt {
                let r = tw_filter_res(vm, what, filter, doc, last, root_id, root_w)?;
                n = last;
                if r == 2 {
                    climbing = true;
                    continue;
                }
                let has_kids = doc
                    .as_deref()
                    .and_then(|d| d.node(n))
                    .is_some_and(|nd| !nd.children.is_empty());
                if has_kids {
                    continue;
                }
                if r == 1 {
                    return Ok(Some(n));
                }
                climbing = true;
                continue;
            }
        }
        if n == root_id {
            return Ok(None);
        }
        let sib_opt = doc.as_deref().and_then(|d| tw_sibling_of(d, n, false));
        if let Some(sib) = sib_opt {
            let r = tw_filter_res(vm, what, filter, doc, sib, root_id, root_w)?;
            n = sib;
            if r == 2 {
                climbing = true;
                continue;
            }
            let has_kids = doc
                .as_deref()
                .and_then(|d| d.node(n))
                .is_some_and(|nd| !nd.children.is_empty());
            if has_kids {
                climbing = false;
                continue;
            }
            if r == 1 {
                return Ok(Some(n));
            }
            climbing = true;
            continue;
        }
        let p_opt = doc
            .as_deref()
            .and_then(|d| d.node(n).and_then(|nd| nd.parent));
        let Some(p) = p_opt else {
            return Ok(None);
        };
        n = p;
        let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
        if r == 1 {
            return Ok(Some(n));
        }
        climbing = true;
    }
    Ok(None)
}

fn tw_child_or_sib(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
    is_child: bool,
    forward: bool,
) -> Result<Option<usize>, JsTrap> {
    if !is_child && cur_id == root_id {
        return Ok(None);
    }
    let mut n = cur_id;
    let mut enter_child = is_child;
    let stop_id = if is_child { cur_id } else { root_id };
    for _ in 0..8_192 {
        let next_step = {
            let Some(d) = doc.as_deref() else {
                return Ok(None);
            };
            if enter_child {
                let child = d.node(n).and_then(|nd| {
                    if forward {
                        nd.children.first()
                    } else {
                        nd.children.last()
                    }
                    .copied()
                });
                if let Some(c) = child {
                    Some((c, true))
                } else if n == stop_id {
                    return Ok(None);
                } else if let Some(sib) = tw_sibling_of(d, n, forward) {
                    Some((sib, true))
                } else {
                    d.node(n).and_then(|nd| nd.parent).map(|p| (p, false))
                }
            } else if n == stop_id {
                return Ok(None);
            } else if let Some(sib) = tw_sibling_of(d, n, forward) {
                Some((sib, true))
            } else {
                d.node(n).and_then(|nd| nd.parent).map(|p| (p, false))
            }
        };
        let Some((cand, check)) = next_step else {
            return Ok(None);
        };
        if !check && cand == stop_id {
            return Ok(None);
        }
        n = cand;
        if check {
            let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
            if r == 1 {
                return Ok(Some(n));
            }
            enter_child = r == 3;
        } else {
            enter_child = false;
        }
    }
    Ok(None)
}

fn tw_parent(
    vm: &mut RegVm,
    what: u32,
    filter: JsWord,
    doc: &mut Option<&mut Document>,
    cur_id: usize,
    root_id: usize,
    root_w: JsWord,
) -> Result<Option<usize>, JsTrap> {
    let mut n = cur_id;
    for _ in 0..8_192 {
        if n == root_id {
            return Ok(None);
        }
        let Some(p) = doc.as_deref().and_then(|d| d.node(n).and_then(|nd| nd.parent)) else {
            return Ok(None);
        };
        n = p;
        let r = tw_filter_res(vm, what, filter, doc, n, root_id, root_w)?;
        if r == 1 {
            return Ok(Some(n));
        }
    }
    Ok(None)
}

fn call_tree_walker_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let root_w = vm.get_obj_prop_by_name(oid, "root").unwrap_or(JsWord::NULL);
    let cur_w = vm.get_obj_prop_by_name(oid, "currentNode").unwrap_or(root_w);
    let what = vm
        .get_obj_prop_by_name(oid, "whatToShow")
        .and_then(|w| w.as_int().or_else(|| w.as_f64().map(|f| f as i64 as i32)))
        .unwrap_or(-1) as u32;
    let filter = vm.get_obj_prop_by_name(oid, "filter").unwrap_or(JsWord::NULL);
    let (Some(cur_id), Some(root_id)) = (
        doc.as_deref().and_then(|d| tw_resolve_node_id(vm, cur_w, d)),
        doc.as_deref().and_then(|d| tw_resolve_node_id(vm, root_w, d)),
    ) else {
        return match name {
            "nextNode" | "previousNode" | "firstChild" | "lastChild" | "parentNode"
            | "nextSibling" | "previousSibling" => Ok(JsWord::NULL),
            _ => Err(JsTrap::TypeError(format!("unknown TreeWalker.{name}"))),
        };
    };
    let next_id = match name {
        "nextNode" => tw_next_node(vm, what, filter, &mut doc, cur_id, root_id, root_w)?,
        "previousNode" => tw_prev_node(vm, what, filter, &mut doc, cur_id, root_id, root_w)?,
        "firstChild" => tw_child_or_sib(vm, what, filter, &mut doc, cur_id, root_id, root_w, true, true)?,
        "lastChild" => tw_child_or_sib(vm, what, filter, &mut doc, cur_id, root_id, root_w, true, false)?,
        "nextSibling" => tw_child_or_sib(vm, what, filter, &mut doc, cur_id, root_id, root_w, false, true)?,
        "previousSibling" => tw_child_or_sib(vm, what, filter, &mut doc, cur_id, root_id, root_w, false, false)?,
        "parentNode" => tw_parent(vm, what, filter, &mut doc, cur_id, root_id, root_w)?,
        _ => return Err(JsTrap::TypeError(format!("unknown TreeWalker.{name}"))),
    };
    if let Some(nid) = next_id {
        let w = tw_node_word(nid, root_id, root_w);
        vm.set_obj_prop_name(recv, "currentNode", w)?;
        Ok(w)
    } else {
        Ok(JsWord::NULL)
    }
}

fn is_weak_key(vm: &RegVm, w: JsWord) -> bool {
    if w.is_nullish() {
        return false;
    }
    w.as_obj_id().is_some()
        || w.as_arr_id().is_some()
        || w.as_func_id().is_some()
        || w.as_map_id().is_some()
        || w.as_set_id().is_some()
        || w.as_u8a_id().is_some()
        || w.as_prom_id().is_some()
        || w.as_elem_id().is_some()
        || w.as_class_id().is_some()
        || w.as_nat_id().is_some()
        || w.as_host().is_some()
        || w.as_str_id()
            .is_some_and(|sid| vm.sym_descs.contains_key(&sid) && !vm.sym_global_rev.contains_key(&sid))
}

fn init_weak_map(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let mid = vm.maps.len() as u32;
    vm.maps.push(Vec::new());
    let kw = vm.alloc_str("WeakMap".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, KEY_WEAK_MAP_ID, JsWord::from_map_id(mid))?;
    if let Some(&init) = args.first() {
        if let Some(aid) = init.as_arr_id() {
            for row in vm.arrays.get(aid as usize).cloned().unwrap_or_default() {
                let Some(r) = row.as_arr_id() else {
                    return Err(JsTrap::TypeError("Iterator value is not an entry object".to_string()));
                };
                let pair = vm.arrays.get(r as usize).cloned().unwrap_or_default();
                let k = pair.first().copied().unwrap_or(JsWord::UNDEFINED);
                let v = pair.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                if !is_weak_key(vm, k) {
                    return Err(JsTrap::TypeError("Invalid value used as weak map key".to_string()));
                }
                ht_upsert(vm, true, mid, k, v);
            }
        } else if let Some(src_mid) = init.as_map_id() {
            for (k, v) in coll_live_pairs(vm, true, src_mid) {
                if !is_weak_key(vm, k) {
                    return Err(JsTrap::TypeError("Invalid value used as weak map key".to_string()));
                }
                ht_upsert(vm, true, mid, k, v);
            }
        }
    }
    Ok(inst)
}

fn call_weak_map_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(mid) = vm
        .get_obj_prop_by_name(oid, KEY_WEAK_MAP_ID)
        .and_then(|w| w.as_map_id())
    else {
        return Err(JsTrap::TypeError("invalid WeakMap receiver".to_string()));
    };
    let k = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    match name {
        "set" => {
            if !is_weak_key(vm, k) {
                return Err(JsTrap::TypeError("Invalid value used as weak map key".to_string()));
            }
            let v = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            ht_upsert(vm, true, mid, k, v);
            Ok(recv)
        }
        "get" => {
            if !is_weak_key(vm, k) {
                return Ok(JsWord::UNDEFINED);
            }
            Ok(ht_lookup(vm, true, mid, k)
                .and_then(|(_, ei)| vm.maps.get(mid as usize).and_then(|m| m.get(ei)).map(|(_, v)| *v))
                .unwrap_or(JsWord::UNDEFINED))
        }
        "has" => Ok(JsWord::from_bool(is_weak_key(vm, k) && ht_lookup(vm, true, mid, k).is_some())),
        "delete" => Ok(JsWord::from_bool(is_weak_key(vm, k) && ht_delete(vm, true, mid, k))),
        _ => Err(JsTrap::TypeError(format!("unknown WeakMap.{name}"))),
    }
}

fn init_weak_ref(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if !is_weak_key(vm, target) {
        return Err(JsTrap::TypeError(
            "WeakRef: target must be an object or non-registered symbol".to_string(),
        ));
    }
    let kw = vm.alloc_str("WeakRef".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, KEY_WEAK_REF_TARGET, target)?;
    Ok(inst)
}

fn call_weak_ref_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "deref" => Ok(vm
            .get_obj_prop_by_name(oid, KEY_WEAK_REF_TARGET)
            .unwrap_or(JsWord::UNDEFINED)),
        _ => Err(JsTrap::TypeError(format!("unknown WeakRef.{name}"))),
    }
}

fn init_weak_set(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let sid = vm.sets.len() as u32;
    vm.sets.push(Vec::new());
    let kw = vm.alloc_str("WeakSet".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, KEY_WEAK_SET_ID, JsWord::from_set_id(sid))?;
    if let Some(&init) = args.first() {
        if let Some(aid) = init.as_arr_id() {
            for v in vm.arrays.get(aid as usize).cloned().unwrap_or_default() {
                if !is_weak_key(vm, v) {
                    return Err(JsTrap::TypeError("Invalid value used as weak set value".to_string()));
                }
                ht_upsert(vm, false, sid, v, JsWord::UNDEFINED);
            }
        } else if let Some(src_sid) = init.as_set_id() {
            for (v, _) in coll_live_pairs(vm, false, src_sid) {
                if !is_weak_key(vm, v) {
                    return Err(JsTrap::TypeError("Invalid value used as weak set value".to_string()));
                }
                ht_upsert(vm, false, sid, v, JsWord::UNDEFINED);
            }
        }
    }
    Ok(inst)
}

fn call_weak_set_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(sid) = vm
        .get_obj_prop_by_name(oid, KEY_WEAK_SET_ID)
        .and_then(|w| w.as_set_id())
    else {
        return Err(JsTrap::TypeError("invalid WeakSet receiver".to_string()));
    };
    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    match name {
        "add" => {
            if !is_weak_key(vm, v) {
                return Err(JsTrap::TypeError("Invalid value used as weak set value".to_string()));
            }
            ht_upsert(vm, false, sid, v, JsWord::UNDEFINED);
            Ok(recv)
        }
        "has" => Ok(JsWord::from_bool(is_weak_key(vm, v) && ht_lookup(vm, false, sid, v).is_some())),
        "delete" => Ok(JsWord::from_bool(is_weak_key(vm, v) && ht_delete(vm, false, sid, v))),
        _ => Err(JsTrap::TypeError(format!("unknown WeakSet.{name}"))),
    }
}

pub(super) fn init_web_kind(vm: &mut RegVm, inst: JsWord, kind: &str) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str(kind.to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    if matches!(kind, "EventTarget") {
        return Ok(inst);
    }
    let children = vm.alloc_arr(Vec::new())?;
    let child_nodes = vm.alloc_arr(Vec::new())?;
    let empty_w = vm.alloc_str(String::new());
    vm.set_obj_prop_name(inst, "parentNode", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "parentElement", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "previousSibling", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "nextSibling", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "firstChild", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "lastChild", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "ownerDocument", JsWord::from_host(HostBuiltin::Document))?;
    vm.set_obj_prop_name(inst, "isConnected", JsWord::FALSE)?;
    vm.set_obj_prop_name(inst, "childNodes", child_nodes)?;
    vm.set_obj_prop_name(inst, "textContent", empty_w)?;
    if matches!(kind, "DocumentFragment") {
        let frag_name = vm.alloc_str("#document-fragment".to_string());
        vm.set_obj_prop_name(inst, "nodeName", frag_name)?;
        vm.set_obj_prop_name(inst, "nodeType", JsWord::from_int(11))?;
        vm.set_obj_prop_name(inst, "children", children)?;
        return Ok(inst);
    }
    if matches!(kind, "Element" | "HTMLElement") {
        let div_w = vm.alloc_str("DIV".to_string());
        let st = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
        let ds = vm.alloc_obj(class_id_by_name(vm, "DOMStringMap"))?;
        vm.set_obj_prop_name(inst, "nodeType", JsWord::from_int(1))?;
        vm.set_obj_prop_name(inst, "tagName", div_w)?;
        vm.set_obj_prop_name(inst, "nodeName", div_w)?;
        vm.set_obj_prop_name(inst, "children", children)?;
        vm.set_obj_prop_name(inst, "innerHTML", empty_w)?;
        vm.set_obj_prop_name(inst, "id", empty_w)?;
        vm.set_obj_prop_name(inst, "className", empty_w)?;
        vm.set_obj_prop_name(inst, "style", st)?;
        vm.set_obj_prop_name(inst, "dataset", ds)?;
    } else {
        vm.set_obj_prop_name(inst, "nodeType", JsWord::from_int(1))?;
    }
    Ok(inst)
}

fn init_char_data_common(
    vm: &mut RegVm,
    inst: JsWord,
    kind: &str,
    node_name: &str,
    node_type: i32,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let data = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let len = data.encode_utf16().count() as i32;
    let kw = vm.alloc_str(kind.to_string());
    let dw = vm.alloc_str(data);
    let nm = vm.alloc_str(node_name.to_string());
    let child_nodes = vm.alloc_arr(Vec::new())?;
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, "nodeType", JsWord::from_int(node_type))?;
    vm.set_obj_prop_name(inst, "nodeName", nm)?;
    vm.set_obj_prop_name(inst, "data", dw)?;
    vm.set_obj_prop_name(inst, "nodeValue", dw)?;
    vm.set_obj_prop_name(inst, "textContent", dw)?;
    vm.set_obj_prop_name(inst, "length", JsWord::from_int(len))?;
    vm.set_obj_prop_name(inst, "ownerDocument", JsWord::from_host(HostBuiltin::Document))?;
    vm.set_obj_prop_name(inst, "parentNode", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "parentElement", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "previousSibling", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "nextSibling", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "firstChild", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "lastChild", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "isConnected", JsWord::FALSE)?;
    vm.set_obj_prop_name(inst, "childNodes", child_nodes)?;
    Ok(inst)
}

pub(super) fn init_char_data_text(vm: &mut RegVm, inst: JsWord, args: &[JsWord], _doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
    init_char_data_common(vm, inst, "Text", "#text", 3, args)
}

fn init_char_data_comment(vm: &mut RegVm, inst: JsWord, args: &[JsWord], _doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
    init_char_data_common(vm, inst, "Comment", "#comment", 8, args)
}

pub(super) fn is_callable_word(w: JsWord) -> bool {
    w.as_func_id().is_some() || w.as_nat_id().is_some() || w.as_class_id().is_some()
}

fn try_invoke_ce_method(
    vm: &mut RegVm,
    ctor: JsWord,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: &mut Document,
) -> Result<Option<JsWord>, JsTrap> {
    if let Some(cid) = ctor.as_class_id() {
        let sym = vm.syms.intern(name);
        if let Some(pid) = vm.lookup_class_method(cid, sym) {
            return Ok(Some(vm.exec_class_frame(pid, recv, args, Some(doc))?));
        }
    }
    let mut cur = vm.resolve_proto_prop_mut(ctor)?.and_then(|w| w.as_obj_id());
    for _ in 0..8 {
        let Some(oid) = cur else { break };
        let Some(o) = vm.objects.get(oid as usize) else { break };
        if o.sealed_proto {
            break;
        }
        let next_proto = o.proto;
        if let Some(m) = vm.get_obj_prop_by_name(oid, name) {
            if m.as_func_id().is_some() {
                return Ok(Some(vm.call_word(m, recv, args, Some(doc))?));
            }
        }
        cur = next_proto;
    }
    Ok(None)
}

fn flush_ce_reactions(vm: &mut RegVm, doc: &mut Document) -> Result<usize, JsTrap> {
    let mut total: usize = 0;
    for _ in 0..32 {
        let events = doc.custom_elements.take_events();
        if events.is_empty() {
            break;
        }
        for ev in events {
            let key = format!("{KEY_CE_PREFIX}{}", ev.tag);
            let Some(ctor) = vm.syms.get(&key).and_then(|s| vm.globals.get(&s)).copied() else {
                continue;
            };
            let elem_w = JsWord::from_elem_id(ev.node_id as u32);
            match ev.kind {
                crate::html_dom::dom_shadow::CustomElementEventKind::Upgraded => {
                    total = total.saturating_add(1);
                    if let Some(cid) = ctor.as_class_id() {
                        if let Some(ctor_pid) = vm.classes.get(cid as usize).and_then(|c| c.ctor_proto) {
                            let _ = vm.exec_class_frame(ctor_pid, elem_w, &[], Some(doc))?;
                        }
                    } else if is_callable_word(ctor) {
                        let _ = vm.call_word(ctor, elem_w, &[], Some(doc))?;
                    }
                    if let Some(obs_attrs) = doc.custom_elements.get(&ev.tag).map(|d| d.observed_attrs.clone()) {
                        for attr_name in obs_attrs {
                            if let Some(cur_val) = doc.get_attr(ev.node_id, &attr_name).map(str::to_string) {
                                let aw = vm.alloc_str(attr_name);
                                let vw = vm.alloc_str(cur_val);
                                let _ = try_invoke_ce_method(vm, ctor, elem_w, "attributeChangedCallback", &[aw, JsWord::NULL, vw], doc)?;
                            }
                        }
                    }
                }
                crate::html_dom::dom_shadow::CustomElementEventKind::Connected => {
                    total = total.saturating_add(1);
                    let _ = try_invoke_ce_method(vm, ctor, elem_w, "connectedCallback", &[], doc)?;
                }
                crate::html_dom::dom_shadow::CustomElementEventKind::Disconnected => {
                    total = total.saturating_add(1);
                    let _ = try_invoke_ce_method(vm, ctor, elem_w, "disconnectedCallback", &[], doc)?;
                }
                crate::html_dom::dom_shadow::CustomElementEventKind::AttributeChanged { name, old_value, new_value } => {
                    total = total.saturating_add(1);
                    let nw = vm.alloc_str(name);
                    let ow = old_value.map_or(JsWord::NULL, |s| vm.alloc_str(s));
                    let vw = new_value.map_or(JsWord::NULL, |s| vm.alloc_str(s));
                    let _ = try_invoke_ce_method(vm, ctor, elem_w, "attributeChangedCallback", &[nw, ow, vw], doc)?;
                }
            }
        }
    }
    Ok(total)
}

fn call_custom_elements_method(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_tag = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let tag = raw_tag.trim().to_ascii_lowercase();
    let key = format!("{KEY_CE_PREFIX}{tag}");
    match name {
        "define" => {
            if !crate::html_dom::dom_shadow::CustomElementRegistry::is_valid_name(&tag) {
                return Err(JsTrap::TypeError(format!("invalid custom element name: {tag}")));
            }
            let ctor = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if !is_callable_word(ctor) {
                return Err(JsTrap::TypeError("customElements.define ctor must be callable".to_string()));
            }
            let sym = vm.syms.intern(&key);
            if vm.globals.contains_key(&sym) {
                return Err(JsTrap::TypeError(format!("custom element already defined: {tag}")));
            }
            let mut observed_attrs = Vec::new();
            if let Ok(oa_w) = vm.get_prop_by_name_val(ctor, "observedAttributes", doc.as_deref_mut()) {
                if let Some(aid) = oa_w.as_arr_id() {
                    if let Some(items) = vm.arrays.get(aid as usize) {
                        for &w in items {
                            observed_attrs.push(vm.format_word(w).trim().to_ascii_lowercase());
                        }
                    }
                }
            }
            vm.globals.insert(sym, ctor);
            if let Some(w_aid) = vm.syms.get(KEY_CE_WAITERS).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) {
                let snap = vm.arrays.get(w_aid as usize).cloned().unwrap_or_default();
                let mut remaining = Vec::with_capacity(snap.len());
                for w in snap {
                    let hit = w.as_obj_id().is_some_and(|oid| {
                        get_obj_str_prop(vm, oid, "tag").as_deref() == Some(tag.as_str())
                    });
                    if hit {
                        if let Some(pid) = w.as_obj_id().and_then(|oid| vm.get_obj_prop_by_name(oid, "pid")).and_then(|v| v.as_int()) {
                            vm.settle_promise(pid as u32, false, ctor)?;
                        }
                    } else {
                        remaining.push(w);
                    }
                }
                if let Some(arr) = vm.arrays.get_mut(w_aid as usize) {
                    *arr = remaining;
                }
            }
            if let Some(d) = doc {
                let _ = d.define_custom_element(crate::html_dom::dom_shadow::CustomElementDef {
                    name: tag.clone(),
                    ctor_tag: tag,
                    observed_attrs,
                    shadow_template_html: None,
                    shadow_mode: None,
                })?;
                let _ = flush_ce_reactions(vm, d)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "get" => {
            let val = vm.syms.get(&key).and_then(|s| vm.globals.get(&s)).copied();
            Ok(val.unwrap_or(JsWord::UNDEFINED))
        }
        "whenDefined" => {
            if !crate::html_dom::dom_shadow::CustomElementRegistry::is_valid_name(&tag) {
                return Err(JsTrap::TypeError(format!("invalid custom element name: {tag}")));
            }
            if let Some(val) = vm.syms.get(&key).and_then(|s| vm.globals.get(&s)).copied() {
                return vm.make_resolved_promise(val);
            }
            if let Some(d) = doc {
                let _ = d.when_custom_element_defined(&tag)?;
            }
            let pid = vm.make_pending_promise()?;
            let w_aid = ensure_global_arr_id(vm, KEY_CE_WAITERS)?;
            let entry = vm.alloc_obj(None)?;
            let tw = vm.alloc_str(tag);
            vm.set_obj_prop_name(entry, "tag", tw)?;
            vm.set_obj_prop_name(entry, "pid", JsWord::from_int(pid as i32))?;
            if let Some(arr) = vm.arrays.get_mut(w_aid as usize) {
                arr.push(entry);
            }
            Ok(JsWord::from_prom_id(pid))
        }
        "upgrade" => {
            if let (Some(d), Some(eid)) = (doc, args.first().and_then(|w| w.as_elem_id())) {
                crate::html_dom::dom_shadow::upgrade_subtree_custom_elements(d, eid as usize);
                let _ = flush_ce_reactions(vm, d)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown CustomElementRegistry.{name}"))),
    }
}

fn read_web_attrs(vm: &RegVm, oid: u32) -> Vec<(String, String)> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_WEB_ATTRS).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let Some(items) = vm.arrays.get(aid as usize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len() / 2);
    let mut i = 0usize;
    while i.saturating_add(1) < items.len() {
        let k = items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
        let v = items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
        out.push((k, v));
        i = i.saturating_add(2);
    }
    out
}

fn write_web_attrs(vm: &mut RegVm, recv: JsWord, oid: u32, attrs: Vec<(String, String)>) -> Result<(), JsTrap> {
    let mut flat = Vec::with_capacity(attrs.len().saturating_mul(2));
    for (k, v) in attrs {
        flat.push(vm.alloc_str(k));
        flat.push(vm.alloc_str(v));
    }
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_WEB_ATTRS).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = flat;
            return Ok(());
        }
    }
    let arr_w = vm.alloc_arr(flat)?;
    vm.set_obj_prop_name(recv, KEY_WEB_ATTRS, arr_w)?;
    Ok(())
}

fn ensure_web_listeners_arr(vm: &mut RegVm, recv: JsWord, oid: u32) -> Result<u32, JsTrap> {
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
        return Ok(aid);
    }
    let arr = vm.alloc_arr(Vec::new())?;
    vm.set_obj_prop_name(recv, KEY_ABORT_LISTENERS, arr)?;
    Ok(arr.as_arr_id().unwrap_or(0))
}

fn web_elem_attr_op(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().to_ascii_lowercase();
    let mut attrs = read_web_attrs(vm, oid);
    match name {
        "getAttribute" => {
            let found = attrs.into_iter().find(|(k, _)| k == &a0).map(|(_, v)| v);
            Ok(Some(found.map_or(JsWord::NULL, |v| vm.alloc_str(v))))
        }
        "setAttribute" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some((_, slot)) = attrs.iter_mut().find(|(k, _)| k == &a0) {
                *slot = val;
            } else if !a0.is_empty() {
                attrs.push((a0, val));
            }
            write_web_attrs(vm, recv, oid, attrs)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "hasAttribute" => Ok(Some(JsWord::from_bool(attrs.iter().any(|(k, _)| k == &a0)))),
        "removeAttribute" => {
            attrs.retain(|(k, _)| k != &a0);
            write_web_attrs(vm, recv, oid, attrs)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "toggleAttribute" => {
            let exists = attrs.iter().any(|(k, _)| k == &a0);
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
            let want = force.unwrap_or(!exists);
            if want && !exists && !a0.is_empty() {
                attrs.push((a0, String::new()));
            } else if !want && exists {
                attrs.retain(|(k, _)| k != &a0);
            }
            write_web_attrs(vm, recv, oid, attrs)?;
            Ok(Some(JsWord::from_bool(want)))
        }
        "getAttributeNames" => {
            let mut names = Vec::with_capacity(attrs.len());
            for (k, _) in attrs {
                names.push(vm.alloc_str(k));
            }
            Ok(Some(vm.alloc_arr(names)?))
        }
        "hasAttributes" => Ok(Some(JsWord::from_bool(!attrs.is_empty()))),
        _ => Ok(None),
    }
}

fn collect_web_cbs(vm: &RegVm, oid: u32, ev_ty: &str) -> Vec<JsWord> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    let mut cbs = Vec::new();
    for r in rows {
        let Some(items) = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)) else {
            continue;
        };
        if items.first().is_some_and(|&w| vm.format_word(w) == ev_ty) {
            if let Some(&cb) = items.get(1) {
                cbs.push(cb);
            }
        }
    }
    cbs
}

fn web_elem_event_op(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().to_ascii_lowercase();
    match name {
        "addEventListener" => {
            let cb = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_some() || cb.as_nat_id().is_some() {
                let aid = ensure_web_listeners_arr(vm, recv, oid)?;
                let tw = vm.alloc_str(a0);
                let pair = vm.alloc_arr(vec![tw, cb])?;
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(pair);
                }
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        "removeEventListener" => {
            let cb = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                let mut kept = Vec::with_capacity(rows.len());
                for r in rows {
                    let match_pair = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)).is_some_and(|items| {
                        let same_ty = items.first().is_some_and(|&w| vm.format_word(w) == a0);
                        let same_cb = items.get(1).copied() == Some(cb);
                        same_ty && same_cb
                    });
                    if !match_pair {
                        kept.push(r);
                    }
                }
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = kept;
                }
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ev_ty = if let Some(eoid) = ev.as_obj_id() {
                let _ = vm.set_obj_prop_name(ev, "target", recv);
                let _ = vm.set_obj_prop_name(ev, "currentTarget", recv);
                vm.get_obj_prop_by_name(eoid, "type").map(|w| vm.format_word(w)).unwrap_or_default()
            } else {
                vm.format_word(ev)
            }.to_ascii_lowercase();
            let cbs = collect_web_cbs(vm, oid, &ev_ty);
            for cb in cbs {
                let _ = vm.call_word(cb, recv, &[ev], doc.as_deref_mut())?;
            }
            Ok(Some(JsWord::TRUE))
        }
        _ => Ok(None),
    }
}

fn call_web_node_elem_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = web_elem_attr_op(vm, recv, oid, name, args)? {
        return Ok(res);
    }
    if let Some(res) = web_elem_event_op(vm, recv, oid, name, args, doc)? {
        return Ok(res);
    }
    match name {
        "appendChild" => {
            let child = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, "childNodes").and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(child);
                }
            }
            if let Some(aid) = vm.get_obj_prop_by_name(oid, "children").and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(child);
                }
            }
            if child.as_obj_id().is_some() {
                let _ = vm.set_obj_prop_name(child, "parentNode", recv);
                let _ = vm.set_obj_prop_name(child, "parentElement", recv);
            }
            Ok(child)
        }
        "removeChild" => {
            let child = args.first().copied().unwrap_or(JsWord::NULL);
            for k in ["childNodes", "children"] {
                if let Some(aid) = vm.get_obj_prop_by_name(oid, k).and_then(|w| w.as_arr_id()) {
                    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                        arr.retain(|&w| w != child);
                    }
                }
            }
            Ok(child)
        }
        "insertBefore" | "replaceChild" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
        "appendData" | "deleteData" | "insertData" | "replaceData" | "substringData" => {
            let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_default();
            if kind != "Text" && kind != "Comment" {
                return Err(JsTrap::TypeError(format!("unknown WebElement.{name}")));
            }
            let cur = get_obj_str_prop(vm, oid, "data").unwrap_or_default();
            let (new_s, ret_s) = apply_char_data_method(vm, &cur, name, args)?;
            if let Some(s) = new_s {
                let len = s.encode_utf16().count() as i32;
                let sw = vm.alloc_str(s);
                vm.set_obj_prop_name(recv, "data", sw)?;
                vm.set_obj_prop_name(recv, "nodeValue", sw)?;
                vm.set_obj_prop_name(recv, "textContent", sw)?;
                vm.set_obj_prop_name(recv, "length", JsWord::from_int(len))?;
            }
            Ok(ret_s.map_or(JsWord::UNDEFINED, |s| vm.alloc_str(s)))
        }
        "cloneNode" => {
            let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_else(|| "HTMLElement".to_string());
            let obj = alloc_web_obj(vm, &kind, &kind)?;
            if kind == "Text" || kind == "Comment" {
                let dw = vm.get_obj_prop_by_name(oid, "data").unwrap_or_else(|| vm.alloc_str(String::new()));
                if kind == "Text" {
                    init_char_data_text(vm, obj, &[dw], None)
                } else {
                    init_char_data_comment(vm, obj, &[dw], None)
                }
            } else {
                let _ = init_web_kind(vm, obj, &kind)?;
                if let Some(tn) = vm.get_obj_prop_by_name(oid, "tagName") {
                    vm.set_obj_prop_name(obj, "tagName", tn)?;
                }
                if let Some(nn) = vm.get_obj_prop_by_name(oid, "nodeName") {
                    vm.set_obj_prop_name(obj, "nodeName", nn)?;
                }
                let attrs = read_web_attrs(vm, oid);
                if !attrs.is_empty() {
                    if let Some(coid) = obj.as_obj_id() {
                        write_web_attrs(vm, obj, coid, attrs)?;
                    }
                }
                Ok(obj)
            }
        }
        "hasChildNodes" => {
            let has = vm
                .get_obj_prop_by_name(oid, "childNodes")
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
                .is_some_and(|a| !a.is_empty());
            Ok(JsWord::from_bool(has))
        }
        "isSameNode" | "isEqualNode" => Ok(JsWord::from_bool(args.first().copied() == Some(recv))),
        "contains" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let found = target == recv
                || vm
                    .get_obj_prop_by_name(oid, "childNodes")
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize))
                    .is_some_and(|a| a.contains(&target));
            Ok(JsWord::from_bool(found))
        }
        "getRootNode" => Ok(recv),
        "remove" | "prepend" | "append" | "before" | "after" | "replaceWith"
        | "insertAdjacentHTML" | "insertAdjacentElement" | "insertAdjacentText"
        | "scrollIntoView" | "scrollTo" | "scroll" | "focus" | "blur" | "click"
        | "load" | "pause" | "setText" | "setValue" | "setStyle" => Ok(JsWord::UNDEFINED),
        "play" => vm.make_resolved_promise(JsWord::UNDEFINED),
        "closest" | "querySelector" => Ok(JsWord::NULL),
        "matches" => Ok(JsWord::FALSE),
        "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName" | "getClientRects" => {
            vm.alloc_arr(Vec::new())
        }
        "getText" | "getValue" | "canPlayType" => Ok(vm.alloc_str(String::new())),
        "getBoundingClientRect" => {
            let r = vm.alloc_obj(None)?;
            let z = JsWord::from_int(0);
            for k in ["top", "left", "right", "bottom", "width", "height", "x", "y"] {
                vm.set_obj_prop_name(r, k, z)?;
            }
            Ok(r)
        }
        _ => Err(JsTrap::TypeError(format!("unknown WebElement.{name}"))),
    }
}

fn push_header_entry(entries: &mut Vec<(String, String)>, raw_k: &str, raw_v: &str) {
    let k = raw_k.trim().to_ascii_lowercase();
    let v = raw_v.trim().to_string();
    if k.is_empty() {
        return;
    }
    if k != "set-cookie" {
        if let Some((_, existing)) = entries.iter_mut().find(|(ek, _)| ek == &k) {
            if existing.is_empty() {
                *existing = v;
            } else {
                existing.push_str(", ");
                existing.push_str(&v);
            }
            return;
        }
    }
    entries.push((k, v));
}

fn read_headers_init(vm: &RegVm, init: JsWord) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    if let Some(soid) = init.as_obj_id() {
        if let Some(aid) = vm.get_obj_prop_by_name(soid, KEY_HDR_ENTRIES).and_then(|w| w.as_arr_id()) {
            let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            let mut i = 0usize;
            while i.saturating_add(1) < items.len() {
                let k = items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
                let v = items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
                push_header_entry(&mut entries, &k, &v);
                i = i.saturating_add(2);
            }
            return entries;
        }
        if let Some(o) = vm.objects.get(soid as usize) {
            let syms = vm.shapes.prop_syms(o.shape).to_vec();
            let slots = o.slots.clone();
            for (s, v) in syms.into_iter().zip(slots) {
                let k = vm.syms.resolve(s);
                if !k.starts_with('\x01') {
                    push_header_entry(&mut entries, k, &vm.format_word(v));
                }
            }
        }
        return entries;
    }
    if let Some(aid) = init.as_arr_id() {
        let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
        for row in rows {
            if let Some(pair) = row.as_arr_id().and_then(|p| vm.arrays.get(p as usize)) {
                let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let v = pair.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                push_header_entry(&mut entries, &k, &v);
            }
        }
    }
    entries
}

fn write_headers_entries(vm: &mut RegVm, oid: u32, entries: &[(String, String)]) -> Result<(), JsTrap> {
    let mut flat = Vec::with_capacity(entries.len().saturating_mul(2));
    for (k, v) in entries {
        flat.push(vm.alloc_str(k.clone()));
        flat.push(vm.alloc_str(v.clone()));
    }
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_HDR_ENTRIES).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = flat;
            return Ok(());
        }
    }
    let arr_w = vm.alloc_arr(flat)?;
    vm.set_obj_prop_name(JsWord::from_obj_id(oid), KEY_HDR_ENTRIES, arr_w)?;
    Ok(())
}

fn init_headers_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let entries = args.first().copied().filter(|&w| !w.is_nullish()).map_or_else(Vec::new, |w| read_headers_init(vm, w));
    let kw = vm.alloc_str("Headers".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    if let Some(oid) = inst.as_obj_id() {
        write_headers_entries(vm, oid, &entries)?;
    }
    Ok(inst)
}

pub(crate) fn make_headers_obj(vm: &mut RegVm, pairs: &[(&str, &str)]) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "Headers", "Headers")?;
    let mut entries = Vec::with_capacity(pairs.len());
    for &(k, v) in pairs {
        push_header_entry(&mut entries, k, v);
    }
    if let Some(oid) = obj.as_obj_id() {
        write_headers_entries(vm, oid, &entries)?;
    }
    Ok(obj)
}

fn read_headers_entries(vm: &RegVm, oid: u32) -> Vec<(String, String)> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_HDR_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let Some(items) = vm.arrays.get(aid as usize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len() / 2);
    let mut i = 0usize;
    while i.saturating_add(1) < items.len() {
        let k = items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
        let v = items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
        out.push((k, v));
        i = i.saturating_add(2);
    }
    out
}

fn call_headers_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let mut entries = read_headers_entries(vm, oid);
    let key = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().trim().to_ascii_lowercase();
    match name {
        "get" => {
            let matched: Vec<String> = entries.into_iter().filter(|(k, _)| k == &key).map(|(_, v)| v).collect();
            if matched.is_empty() { Ok(JsWord::NULL) } else { Ok(vm.alloc_str(matched.join(", "))) }
        }
        "has" => Ok(JsWord::from_bool(entries.iter().any(|(k, _)| k == &key))),
        "set" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default().trim().to_string();
            entries.retain(|(k, _)| k != &key);
            if !key.is_empty() {
                entries.push((key, val));
            }
            write_headers_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "append" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            push_header_entry(&mut entries, &key, &val);
            write_headers_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "delete" => {
            entries.retain(|(k, _)| k != &key);
            write_headers_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "getSetCookie" => {
            let sc: Vec<JsWord> = entries.into_iter().filter(|(k, _)| k == "set-cookie").map(|(_, v)| vm.alloc_str(v)).collect();
            vm.alloc_arr(sc)
        }
        "keys" => {
            let mut ks = Vec::with_capacity(entries.len());
            for (k, _) in entries {
                ks.push(vm.alloc_str(k));
            }
            vm.alloc_arr(ks)
        }
        "values" => {
            let mut vs = Vec::with_capacity(entries.len());
            for (_, v) in entries {
                vs.push(vm.alloc_str(v));
            }
            vm.alloc_arr(vs)
        }
        "entries" => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                out.push(vm.alloc_arr(vec![kw, vw])?);
            }
            vm.alloc_arr(out)
        }
        "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                let _ = vm.call_word(cb, this_arg, &[vw, kw, recv], doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Headers.{name}"))),
    }
}

fn is_uri_reserved(b: u8) -> bool {
    matches!(b, b';' | b',' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'#')
}

fn is_uri_unescaped(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')')
}

fn decode_uri_impl(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'%' && i.saturating_add(2) < bytes.len() {
            let h1 = bytes.get(i.saturating_add(1)).copied().and_then(crate::reg_vm_call::hex_val);
            let h2 = bytes.get(i.saturating_add(2)).copied().and_then(crate::reg_vm_call::hex_val);
            if let (Some(hi), Some(lo)) = (h1, h2) {
                let dec = (hi << 4) | lo;
                if is_uri_reserved(dec) {
                    out.extend_from_slice(bytes.get(i..i + 3).unwrap_or(&[]));
                } else {
                    out.push(dec);
                }
                i = i.saturating_add(3);
                continue;
            }
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode_uri_impl(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if is_uri_reserved(b) || is_uri_unescaped(b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            let hi = usize::from((b >> 4) & 0x0F);
            let lo = usize::from(b & 0x0F);
            out.push(char::from(HEX.get(hi).copied().unwrap_or(b'0')));
            out.push(char::from(HEX.get(lo).copied().unwrap_or(b'0')));
        }
    }
    out
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn atob_impl(s: &str) -> Result<String, JsTrap> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 == 1 {
        return Err(JsTrap::TypeError("InvalidCharacterError in atob".to_string()));
    }
    let mut out = String::with_capacity(clean.len() * 3 / 4);
    let mut i = 0usize;
    while i < clean.len() {
        let b0 = clean.get(i).copied().unwrap_or(b'=');
        let b1 = clean.get(i + 1).copied().unwrap_or(b'=');
        let b2 = clean.get(i + 2).copied().unwrap_or(b'=');
        let b3 = clean.get(i + 3).copied().unwrap_or(b'=');
        let v0 = b64_val(b0).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
        let v1 = b64_val(b1).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
        out.push(char::from((v0 << 2) | (v1 >> 4)));
        if b2 != b'=' {
            let v2 = b64_val(b2).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
            out.push(char::from((v1 << 4) | (v2 >> 2)));
            if b3 != b'=' {
                let v3 = b64_val(b3).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
                out.push(char::from((v2 << 6) | v3));
            }
        }
        i = i.saturating_add(4);
    }
    Ok(out)
}

fn btoa_impl(s: &str) -> Result<String, JsTrap> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let cp = ch as u32;
        if cp > 0xFF {
            return Err(JsTrap::TypeError("InvalidCharacterError in btoa".to_string()));
        }
        bytes.push(cp as u8);
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i < bytes.len() {
        let x0 = usize::from(bytes.get(i).copied().unwrap_or(0));
        let has1 = i + 1 < bytes.len();
        let has2 = i + 2 < bytes.len();
        let x1 = usize::from(bytes.get(i + 1).copied().unwrap_or(0));
        let x2 = usize::from(bytes.get(i + 2).copied().unwrap_or(0));
        let n = (x0 << 16) | (x1 << 8) | x2;
        out.push(char::from(B64.get((n >> 18) & 0x3F).copied().unwrap_or(b'A')));
        out.push(char::from(B64.get((n >> 12) & 0x3F).copied().unwrap_or(b'A')));
        out.push(if has1 { char::from(B64.get((n >> 6) & 0x3F).copied().unwrap_or(b'A')) } else { '=' });
        out.push(if has2 { char::from(B64.get(n & 0x3F).copied().unwrap_or(b'A')) } else { '=' });
        i = i.saturating_add(3);
    }
    Ok(out)
}

fn fill_random_bytes(dst: &mut [u8]) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if std::io::Read::read_exact(&mut f, dst).is_ok() {
            return;
        }
    }
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0u64, |d| d.as_nanos() as u64);
    let mut s = SEED.fetch_add(1, Ordering::Relaxed) ^ ns;
    let mut z = 0u64;
    for (i, slot) in dst.iter_mut().enumerate() {
        if (i & 7) == 0 {
            s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = s;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z = x ^ (x >> 31);
        }
        *slot = ((z >> ((i & 7) * 8)) & 0xFF) as u8;
    }
}

pub(crate) fn make_random_uuid() -> String {
    let mut b = [0u8; 16];
    fill_random_bytes(&mut b);
    if let Some(v) = b.get_mut(6) {
        *v = (*v & 0x0F) | 0x40;
    }
    if let Some(v) = b.get_mut(8) {
        *v = (*v & 0x3F) | 0x80;
    }
    let mut s = String::with_capacity(36);
    for (idx, byte) in b.iter().enumerate() {
        if matches!(idx, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push_str(&format!("{byte:02x}"));
    }
    s
}

fn obj_view_span(vm: &RegVm, oid: u32) -> Option<(u32, usize, usize)> {
    let kind = get_obj_str_prop(vm, oid, KEY_KIND)?;
    if !matches!(kind.as_str(), "TypedArray" | "DataView" | "ArrayBuffer" | "Blob") {
        return None;
    }
    let uid = vm.get_obj_prop_by_name(oid, KEY_TA_ARR)?.as_u8a_id()?;
    let total = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    let off = if matches!(kind.as_str(), "TypedArray" | "DataView") {
        vm.get_obj_prop_by_name(oid, KEY_TA_OFFSET)
            .map_or(0, |w| vm.to_num(w).max(0.0) as usize)
            .min(total)
    } else {
        0
    };
    let byte_len = match kind.as_str() {
        "TypedArray" => vm
            .get_obj_prop_by_name(oid, "byteLength")
            .map_or_else(|| total.saturating_sub(off), |w| vm.to_num(w).max(0.0) as usize),
        "DataView" => vm
            .get_obj_prop_by_name(oid, KEY_TA_LEN)
            .map_or_else(|| total.saturating_sub(off), |w| vm.to_num(w).max(0.0) as usize),
        _ => total,
    };
    Some((uid, off, off.saturating_add(byte_len).min(total)))
}

pub(crate) fn fill_crypto_random_values(vm: &mut RegVm, target: JsWord) -> Result<JsWord, JsTrap> {
    if let Some(uid) = target.as_u8a_id() {
        if let Some(buf) = vm.u8arrays.get_mut(uid as usize) {
            fill_random_bytes(buf);
        }
        return Ok(target);
    }
    let Some(oid) = target.as_obj_id() else {
        return Err(JsTrap::TypeError("crypto.getRandomValues expects integer TypedArray".to_string()));
    };
    let Some((uid, off, len, kind, bpe)) = ta_meta(vm, oid) else {
        return Err(JsTrap::TypeError("crypto.getRandomValues expects integer TypedArray".to_string()));
    };
    if matches!(kind.as_str(), "Float32Array" | "Float64Array") {
        return Err(JsTrap::TypeError("crypto.getRandomValues invalid TypedArray kind".to_string()));
    }
    let end = off.saturating_add(len.saturating_mul(bpe));
    if let Some(dst) = vm.u8arrays.get_mut(uid as usize).and_then(|v| v.get_mut(off..end)) {
        fill_random_bytes(dst);
    }
    Ok(target)
}

fn init_transform_stream(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let readable = alloc_web_obj(vm, "ReadableStream", "ReadableStream")?;
    let _ = init_rs_state(vm, readable, Vec::new())?;
    let writable = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(writable, "locked", JsWord::FALSE)?;
    vm.set_obj_prop_name(inst, "readable", readable)?;
    vm.set_obj_prop_name(inst, "writable", writable)?;
    Ok(inst)
}

// =========================================================================
// Async Fetch Airlock, Response, History, TrustedTypes, Observers & EventLoop Hooks
// =========================================================================

pub(crate) fn is_async_fetch_mode(vm: &RegVm) -> bool {
    vm.syms
        .get(KEY_ASYNC_FETCH_FLAG)
        .and_then(|s| vm.globals.get(&s))
        .copied()
        == Some(JsWord::TRUE)
}

fn alloc_u8a_word(vm: &mut RegVm, bytes: Vec<u8>) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let uid = vm.u8arrays.len() as u32;
    vm.u8arrays.push(bytes);
    Ok(JsWord::from_u8a_id(uid))
}

fn word_to_body_bytes(vm: &RegVm, w: JsWord) -> Vec<u8> {
    if w.is_nullish() {
        return Vec::new();
    }
    if let Some(uid) = w.as_u8a_id() {
        return vm.u8arrays.get(uid as usize).cloned().unwrap_or_default();
    }
    if let Some(oid) = w.as_obj_id() {
        if let Some((uid, lo, hi)) = obj_view_span(vm, oid) {
            return vm.u8arrays.get(uid as usize).and_then(|v| v.get(lo..hi)).unwrap_or(&[]).to_vec();
        }
        if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|v| v.as_arr_id()) {
            if let Some(arr) = vm.arrays.get(aid as usize) {
                return arr.iter().map(|&x| (vm.to_num(x) as i64 & 0xFF) as u8).collect();
            }
        }
    }
    vm.format_word(w).into_bytes()
}

fn ensure_global_arr_id(vm: &mut RegVm, key: &str) -> Result<u32, JsTrap> {
    let sym = vm.syms.intern(key);
    if let Some(aid) = vm.globals.get(&sym).and_then(|w| w.as_arr_id()) {
        return Ok(aid);
    }
    let arr_w = vm.alloc_arr(Vec::new())?;
    vm.globals.insert(sym, arr_w);
    arr_w.as_arr_id().ok_or_else(|| JsTrap::RuntimeError("global array alloc".to_string()))
}

fn enqueue_fetch_request(
    vm: &mut RegVm,
    url: &str,
    method: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    prom_id: Option<u32>,
    xhr_recv: Option<JsWord>,
) -> Result<u64, JsTrap> {
    let seq_sym = vm.syms.intern(KEY_PENDING_FETCH_SEQ);
    let next_id = vm
        .globals
        .get(&seq_sym)
        .and_then(|w| w.as_f64())
        .map_or(1u64, |v| (v as u64).saturating_add(1));
    vm.globals.insert(seq_sym, JsWord::from_f64(next_id as f64));

    let req_obj = vm.alloc_obj(None)?;
    let url_w = vm.alloc_str(url.to_string());
    let meth_w = vm.alloc_str(method.to_string());
    let mut flat_hdrs = Vec::with_capacity(headers.len().saturating_mul(2));
    for (k, v) in headers {
        flat_hdrs.push(vm.alloc_str(k));
        flat_hdrs.push(vm.alloc_str(v));
    }
    let hdr_arr = vm.alloc_arr(flat_hdrs)?;
    let body_u8a = alloc_u8a_word(vm, body)?;
    vm.set_obj_prop_name(req_obj, "id", JsWord::from_f64(next_id as f64))?;
    vm.set_obj_prop_name(req_obj, "url", url_w)?;
    vm.set_obj_prop_name(req_obj, "method", meth_w)?;
    vm.set_obj_prop_name(req_obj, "headers", hdr_arr)?;
    vm.set_obj_prop_name(req_obj, "body", body_u8a)?;

    let q_aid = ensure_global_arr_id(vm, KEY_PENDING_FETCH_Q)?;
    if let Some(q) = vm.arrays.get_mut(q_aid as usize) {
        q.push(req_obj);
    }

    let waiter = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(waiter, "id", JsWord::from_f64(next_id as f64))?;
    vm.set_obj_prop_name(waiter, "url", url_w)?;
    if let Some(pid) = prom_id {
        vm.set_obj_prop_name(waiter, "prom", JsWord::from_prom_id(pid))?;
    }
    if let Some(xhr) = xhr_recv {
        vm.set_obj_prop_name(waiter, "xhr", xhr)?;
    }
    let w_aid = ensure_global_arr_id(vm, KEY_FETCH_WAITERS)?;
    if let Some(wlist) = vm.arrays.get_mut(w_aid as usize) {
        wlist.push(waiter);
    }
    Ok(next_id)
}

pub(crate) fn queue_async_fetch_promise(
    vm: &mut RegVm,
    url: &str,
    init: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let mut method = "GET".to_string();
    let mut headers = Vec::new();
    let mut body = Vec::new();
    if let Some(init_oid) = init.and_then(|w| w.as_obj_id()) {
        if let Some(mw) = vm.get_obj_prop_by_name(init_oid, "method").filter(|&w| !w.is_nullish()) {
            method = vm.format_word(mw).trim().to_ascii_uppercase();
        }
        if let Some(hw) = vm.get_obj_prop_by_name(init_oid, "headers").filter(|&w| !w.is_nullish()) {
            headers = read_headers_init(vm, hw);
        }
        if let Some(bw) = vm.get_obj_prop_by_name(init_oid, "body").filter(|&w| !w.is_nullish()) {
            body = word_to_body_bytes(vm, bw);
        }
    }
    let pid = vm.make_pending_promise()?;
    let _id = enqueue_fetch_request(vm, url, &method, headers, body, Some(pid), None)?;
    Ok(JsWord::from_prom_id(pid))
}

pub(crate) fn take_pending_fetches_vm(vm: &mut RegVm) -> Vec<crate::agent_types::PendingFetchReq> {
    let Some(q_aid) = vm.syms.get(KEY_PENDING_FETCH_Q).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let queued = vm.arrays.get_mut(q_aid as usize).map(std::mem::take).unwrap_or_default();
    let mut out = Vec::with_capacity(queued.len());
    for item in queued {
        let Some(oid) = item.as_obj_id() else { continue };
        let id = vm.get_obj_prop_by_name(oid, "id").and_then(|w| w.as_f64()).unwrap_or(0.0) as u64;
        let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
        let method = get_obj_str_prop(vm, oid, "method").unwrap_or_else(|| "GET".to_string());
        let mut headers = Vec::new();
        if let Some(h_aid) = vm.get_obj_prop_by_name(oid, "headers").and_then(|w| w.as_arr_id()) {
            if let Some(h_items) = vm.arrays.get(h_aid as usize) {
                let mut i = 0usize;
                while i.saturating_add(1) < h_items.len() {
                    let k = h_items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
                    let v = h_items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
                    headers.push((k, v));
                    i = i.saturating_add(2);
                }
            }
        }
        let body = vm
            .get_obj_prop_by_name(oid, "body")
            .and_then(|w| w.as_u8a_id())
            .and_then(|uid| vm.u8arrays.get(uid as usize))
            .cloned()
            .unwrap_or_default();
        out.push(crate::agent_types::PendingFetchReq { id, url, method, headers, body });
    }
    out
}

pub(crate) fn make_response_obj(
    vm: &mut RegVm,
    url: &str,
    status: u16,
    headers: &[(String, String)],
    body: Vec<u8>,
) -> Result<JsWord, JsTrap> {
    let resp = alloc_web_obj(vm, "Response", "Response")?;
    let mut hdr_entries = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        push_header_entry(&mut hdr_entries, k, v);
    }
    if hdr_entries.is_empty() {
        let txt_preview = String::from_utf8_lossy(&body[..body.len().min(64)]);
        let trimmed = txt_preview.trim_start();
        let ct = if trimmed.starts_with('{') || trimmed.starts_with('[') {
            "application/json"
        } else {
            "text/plain;charset=UTF-8"
        };
        push_header_entry(&mut hdr_entries, "content-type", ct);
    }
    let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
    if let Some(h_oid) = headers_w.as_obj_id() {
        write_headers_entries(vm, h_oid, &hdr_entries)?;
    }
    let u8a_w = alloc_u8a_word(vm, body)?;
    let url_w = vm.alloc_str(url.to_string());
    let status_text = vm.alloc_str(if status == 200 { "OK".to_string() } else { format!("HTTP {status}") });
    vm.set_obj_prop_name(resp, "ok", JsWord::from_bool((200..300).contains(&status)))?;
    vm.set_obj_prop_name(resp, "status", JsWord::from_int(i32::from(status)))?;
    vm.set_obj_prop_name(resp, "statusText", status_text)?;
    vm.set_obj_prop_name(resp, "url", url_w)?;
    vm.set_obj_prop_name(resp, "headers", headers_w)?;
    vm.set_obj_prop_name(resp, "bodyUsed", JsWord::FALSE)?;
    vm.set_obj_prop_name(resp, KEY_RESP_U8A, u8a_w)?;
    vm.set_obj_prop_name(resp, KEY_RESP_USED, JsWord::FALSE)?;
    Ok(resp)
}

fn init_response_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let body = args.first().copied().map(|w| word_to_body_bytes(vm, w)).unwrap_or_default();
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let status = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "status"))
        .map_or(200u16, |w| (vm.to_num(w) as i64).clamp_u16_status());
    let status_text = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "statusText"))
        .filter(|&w| !w.is_nullish())
        .map_or_else(|| if status == 200 { "OK".to_string() } else { String::new() }, |w| vm.format_word(w));
    let headers = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "headers"))
        .filter(|&w| !w.is_nullish())
        .map_or_else(Vec::new, |w| read_headers_init(vm, w));
    let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
    if let Some(h_oid) = headers_w.as_obj_id() {
        write_headers_entries(vm, h_oid, &headers)?;
    }
    let u8a_w = alloc_u8a_word(vm, body)?;
    let kw = vm.alloc_str("Response".to_string());
    let st_w = vm.alloc_str(status_text);
    let empty_url = vm.alloc_str(String::new());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, "ok", JsWord::from_bool((200..300).contains(&status)))?;
    vm.set_obj_prop_name(inst, "status", JsWord::from_int(i32::from(status)))?;
    vm.set_obj_prop_name(inst, "statusText", st_w)?;
    vm.set_obj_prop_name(inst, "url", empty_url)?;
    vm.set_obj_prop_name(inst, "headers", headers_w)?;
    vm.set_obj_prop_name(inst, "bodyUsed", JsWord::FALSE)?;
    vm.set_obj_prop_name(inst, KEY_RESP_U8A, u8a_w)?;
    vm.set_obj_prop_name(inst, KEY_RESP_USED, JsWord::FALSE)?;
    Ok(inst)
}

trait StatusClampExt {
    fn clamp_u16_status(self) -> u16;
}
impl StatusClampExt for i64 {
    fn clamp_u16_status(self) -> u16 {
        if self < 100 { 200 } else if self > 599 { 599 } else { self as u16 }
    }
}

pub(super) fn consume_body_method(vm: &mut RegVm, recv: JsWord, bytes: Vec<u8>, name: &str) -> Result<JsWord, JsTrap> {
    vm.set_obj_prop_name(recv, "bodyUsed", JsWord::TRUE)?;
    vm.set_obj_prop_name(recv, KEY_RESP_USED, JsWord::TRUE)?;
    match name {
        "text" => {
            let s = String::from_utf8_lossy(&bytes).into_owned();
            let sw = vm.alloc_str(s);
            vm.make_resolved_promise(sw)
        }
        "json" => {
            let s = String::from_utf8_lossy(&bytes).into_owned();
            match crate::reg_json::json_parse(vm, &s) {
                Ok(val) => vm.make_resolved_promise(val),
                Err(e) => {
                    let ew = vm.trap_err_word(&e);
                    vm.make_rejected_promise(ew)
                }
            }
        }
        "bytes" => {
            let u8w = alloc_u8a_word(vm, bytes)?;
            vm.make_resolved_promise(u8w)
        }
        "arrayBuffer" | "blob" => {
            let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
            let bl = bytes.len() as i32;
            let u8w = alloc_u8a_word(vm, bytes)?;
            vm.set_obj_prop_name(ab, "byteLength", JsWord::from_int(bl))?;
            vm.set_obj_prop_name(ab, KEY_TA_ARR, u8w)?;
            vm.make_resolved_promise(ab)
        }
        _ => Err(JsTrap::TypeError(format!("unknown body method {name}"))),
    }
}

fn call_response_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let bytes = vm
        .get_obj_prop_by_name(oid, KEY_RESP_U8A)
        .and_then(|w| w.as_u8a_id())
        .and_then(|uid| vm.u8arrays.get(uid as usize))
        .cloned()
        .unwrap_or_default();
    match name {
        "clone" => {
            let status = vm.get_obj_prop_by_name(oid, "status").map_or(200, |w| vm.to_num(w) as u16);
            let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
            let headers = vm
                .get_obj_prop_by_name(oid, "headers")
                .and_then(|w| w.as_obj_id())
                .map_or_else(Vec::new, |h| read_headers_entries(vm, h));
            make_response_obj(vm, &url, status, &headers, bytes)
        }
        "text" | "json" | "arrayBuffer" | "bytes" | "blob" => consume_body_method(vm, recv, bytes, name),
        _ => Err(JsTrap::TypeError(format!("unknown Response.{name}"))),
    }
}

fn init_request_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let input = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let (raw_url, base_method, base_headers, base_body) = if let Some(in_oid) = input.as_obj_id() {
        let u = get_obj_str_prop(vm, in_oid, "url").unwrap_or_else(|| vm.format_word(input));
        let m = get_obj_str_prop(vm, in_oid, "method").unwrap_or_else(|| "GET".to_string());
        let h = vm
            .get_obj_prop_by_name(in_oid, "headers")
            .and_then(|w| w.as_obj_id())
            .map_or_else(Vec::new, |ho| read_headers_entries(vm, ho));
        let b = vm
            .get_obj_prop_by_name(in_oid, KEY_RESP_U8A)
            .and_then(|w| w.as_u8a_id())
            .and_then(|uid| vm.u8arrays.get(uid as usize))
            .cloned()
            .unwrap_or_default();
        (u, m, h, b)
    } else {
        (vm.format_word(input), "GET".to_string(), Vec::new(), Vec::new())
    };
    let resolved = resolve_page_url(&vm.page_url, &raw_url);
    let method = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "method"))
        .filter(|&w| !w.is_nullish())
        .map_or(base_method, |w| vm.format_word(w).to_ascii_uppercase());
    let headers = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "headers"))
        .filter(|&w| !w.is_nullish())
        .map_or(base_headers, |w| read_headers_init(vm, w));
    let body = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "body"))
        .filter(|&w| !w.is_nullish())
        .map_or(base_body, |w| word_to_body_bytes(vm, w));
    let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
    if let Some(h_oid) = headers_w.as_obj_id() {
        write_headers_entries(vm, h_oid, &headers)?;
    }
    let kw = vm.alloc_str("Request".to_string());
    let uw = vm.alloc_str(resolved);
    let mw = vm.alloc_str(method);
    let u8w = alloc_u8a_word(vm, body)?;
    for (k, v) in [
        (KEY_KIND, kw),
        ("url", uw),
        ("method", mw),
        ("headers", headers_w),
        ("bodyUsed", JsWord::FALSE),
        (KEY_RESP_U8A, u8w),
        (KEY_RESP_USED, JsWord::FALSE),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(inst)
}

fn call_request_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let bytes = vm
        .get_obj_prop_by_name(oid, KEY_RESP_U8A)
        .and_then(|w| w.as_u8a_id())
        .and_then(|uid| vm.u8arrays.get(uid as usize))
        .cloned()
        .unwrap_or_default();
    match name {
        "clone" => {
            let cloned = alloc_web_obj(vm, "Request", "Request")?;
            let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
            let method = get_obj_str_prop(vm, oid, "method").unwrap_or_else(|| "GET".to_string());
            let headers = vm
                .get_obj_prop_by_name(oid, "headers")
                .and_then(|w| w.as_obj_id())
                .map_or_else(Vec::new, |h| read_headers_entries(vm, h));
            let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
            if let Some(h_oid) = headers_w.as_obj_id() {
                write_headers_entries(vm, h_oid, &headers)?;
            }
            let uw = vm.alloc_str(url);
            let mw = vm.alloc_str(method);
            let u8w = alloc_u8a_word(vm, bytes)?;
            vm.set_obj_prop_name(cloned, "url", uw)?;
            vm.set_obj_prop_name(cloned, "method", mw)?;
            vm.set_obj_prop_name(cloned, "headers", headers_w)?;
            vm.set_obj_prop_name(cloned, "bodyUsed", JsWord::FALSE)?;
            vm.set_obj_prop_name(cloned, KEY_RESP_U8A, u8w)?;
            vm.set_obj_prop_name(cloned, KEY_RESP_USED, JsWord::FALSE)?;
            Ok(cloned)
        }
        "text" | "json" | "arrayBuffer" | "bytes" | "blob" => consume_body_method(vm, recv, bytes, name),
        _ => Err(JsTrap::TypeError(format!("unknown Request.{name}"))),
    }
}

fn init_css_style_sheet_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("CSSStyleSheet".to_string());
    let empty_s = vm.alloc_str(String::new());
    let rules = vm.alloc_arr(Vec::new())?;
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_CSS_SHEET_TEXT, empty_s),
        ("cssRules", rules),
        (KEY_CSS_RULES, rules),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(inst)
}

fn call_css_style_sheet_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "replaceSync" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let tw = vm.alloc_str(text);
            vm.set_obj_prop_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
            Ok(JsWord::UNDEFINED)
        }
        "replace" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let tw = vm.alloc_str(text);
            vm.set_obj_prop_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
            vm.make_resolved_promise(recv)
        }
        "insertRule" => {
            let rule_str = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let rw = vm.alloc_str(rule_str);
            let rule_obj = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(rule_obj, "cssText", rw)?;
            let aid = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id());
            let idx = args.get(1).map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
            let inserted = if let Some(aid) = aid {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    let pos = idx.min(arr.len());
                    arr.insert(pos, rule_obj);
                    pos as i32
                } else {
                    0
                }
            } else {
                0
            };
            Ok(JsWord::from_int(inserted))
        }
        "deleteRule" => {
            let idx = args.first().map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    if idx < arr.len() {
                        arr.remove(idx);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown CSSStyleSheet.{name}"))),
    }
}

pub(crate) fn resolve_fetch_vm(
    vm: &mut RegVm,
    id: u64,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(w_aid) = vm.syms.get(KEY_FETCH_WAITERS).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) else {
        return Ok(());
    };
    let waiters_snap = vm.arrays.get(w_aid as usize).cloned().unwrap_or_default();
    let mut found: Option<(usize, String, Option<u32>, Option<JsWord>)> = None;
    for (i, w) in waiters_snap.into_iter().enumerate() {
        if let Some(oid) = w.as_obj_id() {
            let wid = vm.get_obj_prop_by_name(oid, "id").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64;
            if wid == id {
                let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
                let prom = vm.get_obj_prop_by_name(oid, "prom").and_then(|v| v.as_prom_id());
                let xhr = vm.get_obj_prop_by_name(oid, "xhr").filter(|&v| v != JsWord::UNDEFINED);
                found = Some((i, url, prom, xhr));
                break;
            }
        }
    }
    let Some((idx, url, prom_opt, xhr_opt)) = found else {
        return Ok(());
    };
    if let Some(wlist) = vm.arrays.get_mut(w_aid as usize) {
        if idx < wlist.len() {
            wlist.remove(idx);
        }
    }
    if let Some(pid) = prom_opt {
        if status == 0 {
            let ew = vm.alloc_str(format!("TypeError: network error fetching {url}"));
            vm.settle_promise(pid, true, ew)?;
        } else {
            let resp = make_response_obj(vm, &url, status, &headers, body.clone())?;
            vm.settle_promise(pid, false, resp)?;
        }
    }
    if let Some(xhr) = xhr_opt {
        if let Some(oid) = xhr.as_obj_id() {
            let hdr_w = alloc_web_obj(vm, "Headers", "Headers")?;
            if let Some(h_oid) = hdr_w.as_obj_id() {
                let mut norm = Vec::with_capacity(headers.len());
                for (k, v) in &headers {
                    push_header_entry(&mut norm, k, v);
                }
                write_headers_entries(vm, h_oid, &norm)?;
            }
            vm.set_obj_prop_name(xhr, KEY_XHR_RESP_HEADERS, hdr_w)?;
            if status == 0 {
                let empty = vm.alloc_str(String::new());
                let ew = vm.alloc_str("NetworkError".to_string());
                vm.set_obj_prop_name(xhr, "status", JsWord::from_int(0))?;
                vm.set_obj_prop_name(xhr, "statusText", ew)?;
                vm.set_obj_prop_name(xhr, "responseText", empty)?;
                vm.set_obj_prop_name(xhr, "response", empty)?;
                vm.set_obj_prop_name(xhr, "readyState", JsWord::from_int(4))?;
                fire_xhr_handler(vm, xhr, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                fire_xhr_handler(vm, xhr, oid, "onerror", "error", doc)?;
            } else {
                let text = String::from_utf8_lossy(&body).into_owned();
                let tw = vm.alloc_str(text);
                let resp_ty = get_obj_str_prop(vm, oid, "responseType").unwrap_or_default();
                let resp_val = if resp_ty == "arraybuffer" {
                    let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
                    let bl = body.len() as i32;
                    let u8w = alloc_u8a_word(vm, body)?;
                    vm.set_obj_prop_name(ab, "byteLength", JsWord::from_int(bl))?;
                    vm.set_obj_prop_name(ab, KEY_TA_ARR, u8w)?;
                    ab
                } else {
                    tw
                };
                let st_txt = vm.alloc_str(if status == 200 { "OK".to_string() } else { format!("HTTP {status}") });
                let url_w = vm.alloc_str(url);
                vm.set_obj_prop_name(xhr, "status", JsWord::from_int(i32::from(status)))?;
                vm.set_obj_prop_name(xhr, "statusText", st_txt)?;
                vm.set_obj_prop_name(xhr, "responseText", tw)?;
                vm.set_obj_prop_name(xhr, "response", resp_val)?;
                vm.set_obj_prop_name(xhr, "responseURL", url_w)?;
                vm.set_obj_prop_name(xhr, "readyState", JsWord::from_int(4))?;
                fire_xhr_handler(vm, xhr, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                fire_xhr_handler(vm, xhr, oid, "onload", "load", doc)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn make_or_get_history(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_HISTORY_SINGLETON);
    if let Some(&h) = vm.globals.get(&sym) {
        return Ok(h);
    }
    let h = alloc_web_obj(vm, "History", "History")?;
    let init_url = vm.alloc_str(vm.page_url.clone());
    let entry = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(entry, "url", init_url)?;
    vm.set_obj_prop_name(entry, "state", JsWord::NULL)?;
    let entries = vm.alloc_arr(vec![entry])?;
    let scroll_rest = vm.alloc_str("auto".to_string());
    vm.set_obj_prop_name(h, KEY_HISTORY_ENTRIES, entries)?;
    vm.set_obj_prop_name(h, KEY_HISTORY_INDEX, JsWord::from_int(0))?;
    vm.set_obj_prop_name(h, "length", JsWord::from_int(1))?;
    vm.set_obj_prop_name(h, "state", JsWord::NULL)?;
    vm.set_obj_prop_name(h, "scrollRestoration", scroll_rest)?;
    vm.globals.insert(sym, h);
    Ok(h)
}

fn call_history_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_HISTORY_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    let cur_idx = vm.get_obj_prop_by_name(oid, KEY_HISTORY_INDEX).and_then(|w| w.as_int()).unwrap_or(0).max(0) as usize;
    match name {
        "pushState" | "replaceState" => {
            let state = args.first().copied().unwrap_or(JsWord::NULL);
            let raw_url = args.get(2).copied().filter(|&w| !w.is_nullish()).map(|w| vm.format_word(w));
            let next_url = if let Some(raw) = raw_url {
                if url_has_path_smuggling(&raw) {
                    return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
                }
                let resolved = resolve_page_url(&vm.page_url, &raw);
                let clean = check_url_hygiene(&resolved)?;
                if let (Some(o1), Some(o2)) = (url_origin(&vm.page_url), url_origin(&clean)) {
                    if o1 != o2 {
                        return Err(JsTrap::TypeError(format!("history.{name} cross-origin URL blocked")));
                    }
                }
                vm.page_url = clean.clone();
                clean
            } else {
                vm.page_url.clone()
            };
            let url_w = vm.alloc_str(next_url);
            let entry = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(entry, "url", url_w)?;
            vm.set_obj_prop_name(entry, "state", state)?;
            let new_idx = if name == "pushState" {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.truncate(cur_idx.saturating_add(1));
                    arr.push(entry);
                    arr.len().saturating_sub(1)
                } else {
                    0
                }
            } else {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(cur_idx) {
                        *slot = entry;
                    } else {
                        arr.push(entry);
                    }
                }
                cur_idx
            };
            let len = vm.arrays.get(aid as usize).map_or(1, Vec::len);
            vm.set_obj_prop_name(recv, KEY_HISTORY_INDEX, JsWord::from_int(new_idx as i32))?;
            vm.set_obj_prop_name(recv, "length", JsWord::from_int(len as i32))?;
            vm.set_obj_prop_name(recv, "state", state)?;
            Ok(JsWord::UNDEFINED)
        }
        "back" | "forward" | "go" => {
            let delta = match name {
                "back" => -1isize,
                "forward" => 1isize,
                _ => args.first().map_or(0isize, |&w| vm.to_num(w) as isize),
            };
            let len = vm.arrays.get(aid as usize).map_or(1, Vec::len);
            let target = (cur_idx as isize).saturating_add(delta);
            if target >= 0 && (target as usize) < len {
                let tidx = target as usize;
                let entry_oid = vm.arrays.get(aid as usize).and_then(|a| a.get(tidx)).and_then(|w| w.as_obj_id());
                if let Some(eoid) = entry_oid {
                    if let Some(u) = get_obj_str_prop(vm, eoid, "url") {
                        vm.page_url = u;
                    }
                    let st = vm.get_obj_prop_by_name(eoid, "state").unwrap_or(JsWord::NULL);
                    vm.set_obj_prop_name(recv, "state", st)?;
                }
                vm.set_obj_prop_name(recv, KEY_HISTORY_INDEX, JsWord::from_int(tidx as i32))?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown History.{name}"))),
    }
}

pub(crate) fn make_or_get_trusted_types(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_TRUSTED_TYPES_SINGLETON);
    if let Some(&tt) = vm.globals.get(&sym) {
        return Ok(tt);
    }
    let tt = alloc_web_obj(vm, "TrustedTypePolicyFactory", "TrustedTypePolicyFactory")?;
    let empty_html = make_trusted_value(vm, "TrustedHTML", String::new())?;
    let empty_script = make_trusted_value(vm, "TrustedScript", String::new())?;
    vm.set_obj_prop_name(tt, "emptyHTML", empty_html)?;
    vm.set_obj_prop_name(tt, "emptyScript", empty_script)?;
    vm.globals.insert(sym, tt);
    Ok(tt)
}

fn make_trusted_value(vm: &mut RegVm, kind: &str, val: String) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, kind, kind)?;
    let vw = vm.alloc_str(val);
    vm.set_obj_prop_name(obj, KEY_TT_VAL, vw)?;
    Ok(obj)
}

fn call_trusted_types_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "createPolicy" => {
            let pname = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let rules = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let pol = alloc_web_obj(vm, "TrustedTypePolicy", "TrustedTypePolicy")?;
            let pw = vm.alloc_str(pname);
            vm.set_obj_prop_name(pol, "name", pw)?;
            vm.set_obj_prop_name(pol, KEY_TT_POLICY_RULES, rules)?;
            Ok(pol)
        }
        "isHTML" | "isScript" | "isScriptURL" => {
            let expected = match name {
                "isHTML" => "TrustedHTML",
                "isScript" => "TrustedScript",
                _ => "TrustedScriptURL",
            };
            let hit = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| get_obj_str_prop(vm, o, KEY_KIND))
                .is_some_and(|k| k == expected);
            Ok(JsWord::from_bool(hit))
        }
        "getAttributeType" | "getPropertyType" => Ok(JsWord::NULL),
        _ => Err(JsTrap::TypeError(format!("unknown TrustedTypePolicyFactory.{name}"))),
    }
}

fn call_trusted_policy_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kind = match name {
        "createHTML" => "TrustedHTML",
        "createScript" => "TrustedScript",
        "createScriptURL" => "TrustedScriptURL",
        _ => return Err(JsTrap::TypeError(format!("unknown TrustedTypePolicy.{name}"))),
    };
    let raw = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let cb = vm
        .get_obj_prop_by_name(oid, KEY_TT_POLICY_RULES)
        .and_then(|w| w.as_obj_id())
        .and_then(|r| vm.get_obj_prop_by_name(r, name))
        .filter(|&w| is_callable_word(w));
    let out_str = if let Some(fn_w) = cb {
        let res = vm.call_word(fn_w, recv, args, doc.as_deref_mut())?;
        vm.format_word(res)
    } else {
        vm.format_word(raw)
    };
    make_trusted_value(vm, kind, out_str)
}

fn call_trusted_value_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "toString" | "valueOf" | "toJSON" => {
            let s = get_obj_str_prop(vm, oid, KEY_TT_VAL).unwrap_or_default();
            Ok(vm.alloc_str(s))
        }
        _ => Err(JsTrap::TypeError(format!("unknown TrustedValue.{name}"))),
    }
}

fn has_web_event_handlers(vm: &RegVm, target_oid: u32, prop: &str, ev_ty: &str) -> bool {
    let has_on = vm.get_obj_prop_by_name(target_oid, prop).is_some_and(is_callable_word);
    has_on || !collect_web_cbs(vm, target_oid, &ev_ty.to_ascii_lowercase()).is_empty()
}

fn fire_web_event_with_prop(
    vm: &mut RegVm,
    target: JsWord,
    target_oid: u32,
    prop: &str,
    ev: JsWord,
    ev_ty: &str,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if let Some(h) = vm.get_obj_prop_by_name(target_oid, prop).filter(|&w| is_callable_word(w)) {
        let _ = vm.call_word(h, target, &[ev], doc.as_deref_mut())?;
    }
    let cbs = collect_web_cbs(vm, target_oid, &ev_ty.to_ascii_lowercase());
    for cb in cbs {
        let _ = vm.call_word(cb, target, &[ev], doc.as_deref_mut())?;
    }
    Ok(())
}

fn dispatch_web_event_with_prop(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    ev: JsWord,
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ev_ty = if let Some(eoid) = ev.as_obj_id() {
        let _ = vm.set_obj_prop_name(ev, "target", recv);
        let _ = vm.set_obj_prop_name(ev, "currentTarget", recv);
        get_obj_str_prop(vm, eoid, "type").unwrap_or_default()
    } else {
        vm.format_word(ev)
    };
    let prop = format!("on{}", ev_ty.to_ascii_lowercase());
    fire_web_event_with_prop(vm, recv, oid, &prop, ev, &ev_ty, doc)?;
    Ok(JsWord::TRUE)
}

pub(crate) fn is_raf_timer(vm: &RegVm, cb: JsWord) -> bool {
    let Some(fid) = cb.as_func_id() else { return false };
    let Some(cl) = vm.closures.get(fid as usize) else { return false };
    let Some(raf_pid) = vm
        .syms
        .get(KEY_RAF_TRAMP_PROTO)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_int())
    else {
        return false;
    };
    cl.proto_id == raf_pid as u32
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ObserverFlushStats {
    pub mutations: usize,
    pub ce_reactions: usize,
}

pub(crate) fn flush_microtask_observers(vm: &mut RegVm, doc: Option<&mut Document>) -> Result<(), JsTrap> {
    let _ = flush_microtask_observers_counted(vm, doc)?;
    Ok(())
}

pub(crate) fn flush_microtask_observers_counted(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
) -> Result<ObserverFlushStats, JsTrap> {
    let mut stats = ObserverFlushStats::default();
    let Some(d) = doc.as_deref_mut() else {
        return Ok(stats);
    };
    sync_dirty_css_styles(vm, d)?;
    for _ in 0..16 {
        let mut did_work = false;
        if !d.custom_elements.events().is_empty() {
            let ce_n = flush_ce_reactions(vm, d)?;
            stats.ce_reactions = stats.ce_reactions.saturating_add(ce_n);
            if ce_n > 0 {
                did_work = true;
            }
        }
        if d.mutation_observers.has_pending_records() {
            let mos = vm
                .syms
                .get(KEY_MO_INSTANCES)
                .and_then(|s| vm.globals.get(&s))
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                .unwrap_or_default();
            for mo in mos {
                let Some(oid) = mo.as_obj_id() else { continue };
                let Some(obs_id) = vm.get_obj_prop_by_name(oid, "\x01obs_doc_id").and_then(|w| w.as_int()) else {
                    continue;
                };
                if obs_id < 0 {
                    continue;
                }
                let recs = d.take_mutation_records(obs_id as usize);
                if recs.is_empty() {
                    continue;
                }
                did_work = true;
                stats.mutations = stats.mutations.saturating_add(recs.len());
                let mut js_recs = Vec::with_capacity(recs.len());
                for rec in &recs {
                    js_recs.push(mutation_record_to_js(vm, rec)?);
                }
                let arr_w = vm.alloc_arr(js_recs)?;
                if let Some(cb) = vm.get_obj_prop_by_name(oid, "\x01obs_cb").filter(|&w| is_callable_word(w)) {
                    let _ = vm.call_word(cb, mo, &[arr_w, mo], Some(d))?;
                }
            }
        }
        if !did_work {
            break;
        }
    }
    Ok(stats)
}

pub(crate) fn evaluate_viewport_observers(
    vm: &mut RegVm,
    doc: &mut Document,
    layout: &crate::css_layout::LayoutScene,
    viewport_w: f32,
    viewport_h: f32,
) -> Result<(usize, usize), JsTrap> {
    let mut int_total: usize = 0;
    let mut res_total: usize = 0;
    let ios = vm
        .syms
        .get(KEY_IO_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    let now_ms = performance_now_ms(vm);
    for io in ios {
        let Some(oid) = io.as_obj_id() else { continue };
        let Some(cb) = vm.get_obj_prop_by_name(oid, "\x01obs_cb").filter(|&w| is_callable_word(w)) else {
            continue;
        };
        let (rx0, ry0, rx1, ry1) = if let Some(reid) = vm.get_obj_prop_by_name(oid, "root").and_then(|w| w.as_elem_id()) {
            let (rx, ry, rw, rh) = layout.bounds_of(reid as usize).unwrap_or((0, 0, 0, 0));
            (f64::from(rx), f64::from(ry), f64::from(rx) + f64::from(rw), f64::from(ry) + f64::from(rh))
        } else {
            (0.0, 0.0, f64::from(viewport_w), f64::from(viewport_h))
        };
        let targets = vm
            .get_obj_prop_by_name(oid, "\x01obs_targets")
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize).cloned())
            .unwrap_or_default();
        let mut entries = Vec::new();
        for t_word in targets {
            let Some(toid) = t_word.as_obj_id() else { continue };
            let Some(elem) = vm.get_obj_prop_by_name(toid, "elem") else { continue };
            let Some(eid) = elem.as_elem_id() else { continue };
            let bounds = layout.bounds_of(eid as usize);
            let (tx, ty, tw, th) = bounds.unwrap_or((0, 0, 0, 0));
            let (tx0, ty0, tw_f, th_f) = (f64::from(tx), f64::from(ty), f64::from(tw), f64::from(th));
            let (tx1, ty1) = (tx0 + tw_f, ty0 + th_f);
            let ix0 = tx0.max(rx0);
            let iy0 = ty0.max(ry0);
            let ix1 = tx1.min(rx1);
            let iy1 = ty1.min(ry1);
            let iw = (ix1 - ix0).max(0.0);
            let ih = (iy1 - iy0).max(0.0);
            let inter_area = iw * ih;
            let target_area = tw_f * th_f;
            let is_isect = bounds.is_some() && ix1 >= ix0 && iy1 >= iy0 && (iw > 0.0 || ih > 0.0 || (tx0 >= rx0 && tx0 <= rx1 && ty0 >= ry0 && ty0 <= ry1));
            let ratio = if !is_isect {
                0.0
            } else if target_area > 0.0 {
                (inter_area / target_area).min(1.0).max(0.0)
            } else {
                1.0
            };
            let prev_isect = vm.get_obj_prop_by_name(toid, "last_isect").unwrap_or(JsWord::NULL);
            let prev_ratio = vm.get_obj_prop_by_name(toid, "last_ratio").and_then(|w| w.as_f64()).unwrap_or(-1.0);
            let next_isect = JsWord::from_bool(is_isect);
            if prev_isect == JsWord::NULL || prev_isect != next_isect || (prev_ratio - ratio).abs() > 1e-6 {
                vm.set_obj_prop_name(t_word, "last_isect", next_isect)?;
                vm.set_obj_prop_name(t_word, "last_ratio", JsWord::from_f64(ratio))?;
                let entry = vm.alloc_obj(None)?;
                let bcr = make_dom_rect_obj(vm, tx0, ty0, tw_f, th_f)?;
                let ir = make_dom_rect_obj(vm, ix0, iy0, iw, ih)?;
                let rb = make_dom_rect_obj(vm, rx0, ry0, (rx1 - rx0).max(0.0), (ry1 - ry0).max(0.0))?;
                for (k, v) in [
                    ("target", elem),
                    ("isIntersecting", next_isect),
                    ("intersectionRatio", JsWord::from_f64(ratio)),
                    ("boundingClientRect", bcr),
                    ("intersectionRect", ir),
                    ("rootBounds", rb),
                    ("time", JsWord::from_f64(now_ms)),
                ] {
                    vm.set_obj_prop_name(entry, k, v)?;
                }
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            int_total = int_total.saturating_add(entries.len());
            let arr_w = vm.alloc_arr(entries)?;
            let _ = vm.call_word(cb, io, &[arr_w, io], Some(doc))?;
        }
    }
    let ros = vm
        .syms
        .get(KEY_RO_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for ro in ros {
        let Some(oid) = ro.as_obj_id() else { continue };
        let Some(cb) = vm.get_obj_prop_by_name(oid, "\x01obs_cb").filter(|&w| is_callable_word(w)) else {
            continue;
        };
        let targets = vm
            .get_obj_prop_by_name(oid, "\x01obs_targets")
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize).cloned())
            .unwrap_or_default();
        let mut entries = Vec::new();
        for t_word in targets {
            let Some(toid) = t_word.as_obj_id() else { continue };
            let Some(elem) = vm.get_obj_prop_by_name(toid, "elem") else { continue };
            let Some(eid) = elem.as_elem_id() else { continue };
            let (_, _, w, h) = layout.bounds_of(eid as usize).unwrap_or((0, 0, 0, 0));
            let (wf, hf) = (f64::from(w), f64::from(h));
            let prev_w = vm.get_obj_prop_by_name(toid, "last_w").and_then(|v| v.as_f64()).unwrap_or(-1.0);
            let prev_h = vm.get_obj_prop_by_name(toid, "last_h").and_then(|v| v.as_f64()).unwrap_or(-1.0);
            if (wf - prev_w).abs() > 1e-6 || (hf - prev_h).abs() > 1e-6 {
                vm.set_obj_prop_name(t_word, "last_w", JsWord::from_f64(wf))?;
                vm.set_obj_prop_name(t_word, "last_h", JsWord::from_f64(hf))?;
                let entry = vm.alloc_obj(None)?;
                let crect = make_dom_rect_obj(vm, 0.0, 0.0, wf, hf)?;
                let sz_obj = vm.alloc_obj(None)?;
                vm.set_obj_prop_name(sz_obj, "inlineSize", JsWord::from_f64(wf))?;
                vm.set_obj_prop_name(sz_obj, "blockSize", JsWord::from_f64(hf))?;
                let sz_arr = vm.alloc_arr(vec![sz_obj])?;
                for (k, v) in [
                    ("target", elem),
                    ("contentRect", crect),
                    ("borderBoxSize", sz_arr),
                    ("contentBoxSize", sz_arr),
                ] {
                    vm.set_obj_prop_name(entry, k, v)?;
                }
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            res_total = res_total.saturating_add(entries.len());
            let arr_w = vm.alloc_arr(entries)?;
            let _ = vm.call_word(cb, ro, &[arr_w, ro], Some(doc))?;
        }
    }
    Ok((int_total, res_total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zero_js_dom::{JsPolicy, JsVal, NetCapability};

    #[test]
    fn url_and_url_search_params_round_trip_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let out = vm
            .eval_ts(r#"
const u = new URL("/watch?v=abc123&list=PL+1#t=42", "https://www.youtube.com/feed/subscriptions");
const before = u.searchParams.get("v") + "|" + u.searchParams.get("list") + "|" + u.searchParams.has("foo");
u.searchParams.set("v", "xyz 99");
u.searchParams.set("foo", "bar");
const after = u.origin + "|" + u.pathname + "|" + u.search + "|" + u.hash + "|" + u.searchParams.toString();

const p = new URLSearchParams("a=1&b=hello+world&a=2");
const pBefore = p.get("a") + "|" + p.get("b") + "|" + p.has("b");
p.set("a", "9");
const pAfter = p.toString();
before + "::" + after + "::" + pBefore + "::" + pAfter
"#)
            .expect("URL + URLSearchParams");
        let got = vm.word_to_jsval(out);
        assert_eq!(
            got,
            JsVal::Str(
                "abc123|PL 1|false::https://www.youtube.com|/watch|?v=xyz+99&list=PL+1&foo=bar|#t=42|v=xyz+99&list=PL+1&foo=bar::1|hello world|true::a=9&b=hello+world"
                    .to_string()
            )
        );

        let mut vm_cf = RegVm::new(JsPolicy::default());
        vm_cf.install_web_apis();
        let cf = vm_cf
            .eval_ts(r#"new URL("/watch?v=abc123", "https://www.youtube.com/").searchParams.toString()"#)
            .expect("counterfactual url");
        assert_ne!(got, vm_cf.word_to_jsval(cf));

        let bad = vm.eval_ts(r#"new URL("not_a_valid_url")"#);
        assert!(matches!(bad, Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn text_encoder_and_decoder_utf8_round_trip_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const enc = new TextEncoder();
const dec = new TextDecoder("utf-8");
const sample = "BlindOS caf\u00E9 \u{1F680}";
const bytes = enc.encode(sample);
const back = dec.decode(bytes);
const exactUtf8 = bytes[11] === 0xC3 && bytes[12] === 0xA9 && bytes[14] === 0xF0 && bytes[17] === 0x80;
(back === sample && exactUtf8) + "|" + bytes.length + "|" + enc.encoding + "|" + dec.encoding
"#;
        let out = vm.eval_ts(src).expect("TextEncoder/TextDecoder round-trip");
        // "BlindOS " (8) + "caf\u{00E9}" (5 bytes) + " " (1) + "\u{1F680}" (4 bytes) = 18 bytes
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str("true|18|utf-8|utf-8".to_string())
        );

        let ascii_only = vm
            .eval_ts(r#"new TextEncoder().encode("BlindOS").length"#)
            .expect("ascii len");
        assert_ne!(vm.word_to_jsval(out), vm.word_to_jsval(ascii_only));

        // Counterfactual: fatal TextDecoder rejects invalid UTF-8 bytes
        let fatal_err = vm.eval_ts(r#"
const d = new TextDecoder("utf-8", { fatal: true });
d.decode(new Uint8Array([0xFF, 0xFE]));
"#);
        assert!(matches!(fatal_err, Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn abort_controller_and_xhr_and_fetch_signal_counterfactual() {
        let mut vm = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
            ..JsPolicy::default()
        });
        vm.install_web_apis();
        vm.set_page_url("https://api.blindlabs.test/app");
        vm.register_fetch_fixture("https://api.blindlabs.test/v1/status", "{\"ok\":true,\"v\":7}");

        let out = vm
            .eval_ts(r#"
const ctrl = new AbortController();
let abortedEvents = 0;
ctrl.signal.addEventListener("abort", () => { abortedEvents = abortedEvents + 1; });
const beforeAbort = ctrl.signal.aborted;
ctrl.abort("user_cancel");
const afterAbort = ctrl.signal.aborted;

let fetchRejected = "";
fetch("/v1/status", { signal: ctrl.signal }).catch((r) => { fetchRejected = "" + r; });

let xhrLoaded = "";
const xhr = new XMLHttpRequest();
xhr.onload = () => { xhrLoaded = xhr.status + ":" + xhr.responseText; };
xhr.open("GET", "/v1/status");
xhr.send();
"#)
            .expect("abort + xhr eval");
        let _ = out;
        let summary = vm
            .eval_ts(r#"beforeAbort + "|" + afterAbort + "|" + abortedEvents + "|" + fetchRejected + "|" + xhrLoaded"#)
            .expect("read summary");
        assert_eq!(
            vm.word_to_jsval(summary),
            JsVal::Str("false|true|1|user_cancel|200:{\"ok\":true,\"v\":7}".to_string())
        );

        // Counterfactual: unaborted fetch succeeds with status 200
        let mut vm_ok = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
            ..JsPolicy::default()
        });
        vm_ok.install_web_apis();
        vm_ok.set_page_url("https://api.blindlabs.test/app");
        vm_ok.register_fetch_fixture("https://api.blindlabs.test/v1/status", "{\"ok\":true,\"v\":7}");
        vm_ok
            .eval_ts(r#"
let body = "";
const c2 = new AbortController();
fetch("/v1/status", { signal: c2.signal }).then((r) => r.text()).then((t) => { body = t; });
"#)
            .expect("unaborted fetch");
        let body = vm_ok.eval_ts("body").expect("read body");
        assert_eq!(vm_ok.word_to_jsval(body), JsVal::Str("{\"ok\":true,\"v\":7}".to_string()));
        assert_ne!(vm.word_to_jsval(summary), vm_ok.word_to_jsval(body));

        // Security invariant: XHR blocks tok_ and disallowed hosts
        let bad_tok = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "https://api.blindlabs.test/tok_leak"); x.send();"#);
        assert!(matches!(bad_tok, Err(JsTrap::EgressBlocked(_))));
        let bad_host = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "https://evil.test/data"); x.send();"#);
        assert!(matches!(bad_host, Err(JsTrap::EgressBlocked(_))));
        let bad_trav = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "/a/../b?ok=1"); x.send();"#);
        assert!(matches!(bad_trav, Err(JsTrap::EgressBlocked(_))));
        let bad_enc = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "/a/%2e%2e/b"); x.send();"#);
        assert!(matches!(bad_enc, Err(JsTrap::EgressBlocked(_))));
        vm_ok.register_fetch_fixture("https://api.blindlabs.test/async/hpba?yv=3&vet=2ahUKEwi...Ak..i", "HPBA_OK");
        let ok_q = vm_ok.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "/async/hpba?yv=3&vet=2ahUKEwi...Ak..i"); x.send(); x.responseText"#);
        assert_eq!(ok_q.map(|w| vm_ok.word_to_jsval(w)), Ok(JsVal::Str("HPBA_OK".to_string())));
    }

    #[test]
    fn promise_race_finally_date_performance_and_raf_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        vm.eval_ts(r#"
let finFulfill = "";
let finReject = "";
let raceWin = "";
let rafCalled = 0;
let rafCancelled = 0;

Promise.resolve("ok42")
  .finally(() => { finFulfill = finFulfill + "F>"; })
  .then((v) => { finFulfill = finFulfill + v; });

Promise.reject("err99")
  .finally(() => { finReject = finReject + "F>"; })
  .catch((e) => { finReject = finReject + e; });

const slow = new Promise((res) => setTimeout(() => res("slow"), 50));
const fast = new Promise((res) => setTimeout(() => res("fast"), 5));
Promise.race([slow, fast]).then((w) => { raceWin = w; });

const id1 = requestAnimationFrame((ts) => { if (ts >= 0) { rafCalled = 1; } });
const id2 = requestAnimationFrame(() => { rafCancelled = 1; });
cancelAnimationFrame(id2);
"#)
            .expect("async apis");
        let res = vm
            .eval_ts(r#"finFulfill + "|" + finReject + "|" + raceWin + "|" + rafCalled + "|" + rafCancelled + "|" + (Date.now() > 1700000000000) + "|" + (performance.now() >= 0)"#)
            .expect("read async results");
        assert_eq!(
            vm.word_to_jsval(res),
            JsVal::Str("F>ok42|F>err99|fast|1|0|true|true".to_string())
        );

        // Counterfactual: throwing inside finally overrides fulfilled value with rejection
        let mut vm_cf = RegVm::new(JsPolicy::default());
        vm_cf.install_web_apis();
        vm_cf
            .eval_ts(r#"
let caught = "";
Promise.resolve("ok")
  .finally(() => { throw "cleanup_boom"; })
  .then(() => { caught = "wrong"; })
  .catch((e) => { caught = "caught:" + e; });
"#)
            .expect("finally throw");
        let c = vm_cf.eval_ts("caught").expect("read caught");
        assert_eq!(vm_cf.word_to_jsval(c), JsVal::Str("caught:cleanup_boom".to_string()));
        assert_ne!(vm.word_to_jsval(res), vm_cf.word_to_jsval(c));

        // Monotonicity check on performance.now()
        let mono = vm
            .eval_ts(r#"const t1 = performance.now(); const t2 = performance.now(); t2 >= t1"#)
            .expect("perf mono");
        assert_eq!(vm.word_to_jsval(mono), JsVal::Bool(true));
    }

    #[test]
    fn wave4_webapi_streams_dom_observers_and_security_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let mut doc = Document::empty();
        let src = r#"
const ev = new Event("click", { bubbles: true });
const cev = new CustomEvent("ping", { detail: 42 });
let streamOut = "";
const rs = new ReadableStream({
    start(ctrl) {
        ctrl.enqueue("chunk1");
        ctrl.close();
    }
});
const reader = rs.getReader();
reader.read().then((r) => { streamOut = r.value + ":" + r.done; });

let fontStatus = "";
document.fonts.load("16px sans-serif").then((arr) => {
    fontStatus = (document.fonts instanceof FontFaceSet) + ":" + arr.length;
});

const box = document.createElement("div");
box.setAttribute("id", "box");
box.dataset.role = "card";
box.style.color = "red";
box.scrollLeft = 42;
const cs = getComputedStyle(box);
const ro = new ResizeObserver(() => {});
ro.observe(box);
ro.disconnect();
const csInert = document.currentScript;
const csType = csInert ? (csInert.nodeName + ":" + csInert.src) : "null";
const mql = matchMedia("(min-width:1px)");

ev.type + "|" + ev.bubbles + "|" + cev.type + "|" + cev.detail
    + "|" + (box.dataset instanceof DOMStringMap) + "|" + box.dataset.role
    + "|" + box.style.getPropertyValue("color") + "|" + cs.getPropertyValue("color")
    + "|" + box.scrollLeft + "|" + csType + "|" + mql.media + ":" + mql.matches
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave4 dom/webapi");
        let async_out = vm
            .eval_ts_with_doc(r#"streamOut + "|" + fontStatus"#, Some(&mut doc))
            .expect("read stream/font");
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str(
                "click|true|ping|42|true|card|red|red|42|SCRIPT:|(min-width:1px):false".to_string()
            )
        );
        assert_eq!(
            vm.word_to_jsval(async_out),
            JsVal::Str("chunk1:false|true:0".to_string())
        );

        // Counterfactual: script and style tags stay 100% blocked (zerorun_dom_v3_laws:105)
        let blocked_script = vm.eval_ts_with_doc(r#"document.createElement("script")"#, Some(&mut doc));
        let blocked_style = vm.eval_ts_with_doc(r#"document.createElement("style")"#, Some(&mut doc));
        assert!(blocked_script.is_err());
        assert!(blocked_style.is_err());
    }

    #[test]
    fn wave4_es2020_typed_arrays_numbers_math_object_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const ab = new ArrayBuffer(8);
const f32 = new Float32Array(ab);
f32[0] = 1.5;
f32[1] = 2.25;
const arr = new Array(3);
const obj = new Object();
obj.k = 9;
const proto = { base: 7 };
const child = Object.create(proto);
child.own = 11;
const fixed = (3.14159).toFixed(2);
const spl = [1, 2, 3, 4];
const removed = spl.splice(1, 2, 99);
[
    ab.byteLength === 8,
    f32.length === 2,
    f32[0] === 1.5,
    f32[1] === 2.25,
    arr.length === 3,
    obj.k === 9,
    fixed === "3.14",
    Math.cbrt(27) === 3,
    Math.imul(2, -4) === -8,
    "7".padStart(3, "0") === "007",
    spl.join(",") === "1,99,4",
    removed.join(",") === "2,3",
    child.base === 7,
    Object.hasOwn(child, "own") === true,
    Object.hasOwn(child, "base") === false,
    Object.is(NaN, NaN) === true,
    Object.is(+0, -0) === false,
].join(",")
"#;
        let out = vm.eval_ts(src).expect("wave4 es2020");
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str(
                "true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true"
                    .to_string()
            )
        );

        // Counterfactual: __proto__ write must remain blocked by Signal-2
        let proto_trap = vm.eval_ts(r#"const o = {}; o["__proto__"] = { pwn: 1 };"#);
        assert!(matches!(proto_trap, Err(JsTrap::PrototypePollutionBlocked)));
    }

    #[test]
    fn wave5_promise_expando_ns_treewalker_nodefilter_dom_impl() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let mut doc = crate::html_dom::parse_html_sanitized(
            r#"<html><body><div id="root"><span id="a">hi</span><p id="b">ok</p></div></body></html>"#,
        );
        let src = r#"
let resFn = null;
const p = new Promise(function(r) { resFn = r; });
p.__r = 42;
let thenOk = typeof p.then === "function";
resFn(7);

const svgEl = document.createElementNS("http://www.w3.org/2000/svg", "svg:path");
const xhtmlEl = document.createElementNS("http://www.w3.org/1999/xhtml", "div");

const root = document.getElementById("root");
const tw = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT, null, false);
const n1 = tw.nextNode().id;
const n2 = tw.nextNode().id;
const n3 = tw.nextNode();
const prev1 = tw.previousNode().id;
const parOk = tw.parentNode() === root;
const fc = tw.firstChild().id;
const ns = tw.nextSibling().id;
const ps = tw.previousSibling().id;
const lc = (tw.parentNode(), tw.lastChild().id);

const twDoc = document.createTreeWalker(document, NodeFilter.SHOW_ALL, null, false);
const hasDocFirst = twDoc.nextNode() !== null;

const inert = document.implementation.createHTMLDocument("inert");
const inertDiv = inert.createElementNS("http://www.w3.org/1999/xhtml", "section");
inert.body.appendChild(inertDiv);

[
    p.__r === 42,
    thenOk,
    svgEl.tagName === "PATH",
    xhtmlEl.tagName === "DIV",
    NodeFilter.SHOW_ALL === -1,
    NodeFilter.SHOW_ELEMENT === 1,
    NodeFilter.SHOW_TEXT === 4,
    NodeFilter.SHOW_COMMENT === 128,
    NodeFilter.FILTER_ACCEPT === 1,
    NodeFilter.FILTER_REJECT === 2,
    NodeFilter.FILTER_SKIP === 3,
    n1 === "a",
    n2 === "b",
    n3 === null,
    prev1 === "a",
    parOk,
    fc === "a",
    ns === "b",
    ps === "a",
    lc === "b",
    hasDocFirst,
    inert.title === "inert",
    inert.body !== null,
    inertDiv.tagName === "SECTION",
].join(",")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave5 features");
        let expected = vec!["true"; 24].join(",");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));

        // Counterfactual Signal-2 traps:
        let prom_proto = vm.eval_ts_with_doc(
            r#"Promise.resolve(1)["__proto__"] = { pwn: 1 };"#,
            Some(&mut doc),
        );
        assert!(matches!(prom_proto, Err(JsTrap::PrototypePollutionBlocked)));

        for bad in [
            r#"document.createElementNS("http://www.w3.org/1999/xhtml", "script")"#,
            r#"document.createElementNS("http://www.w3.org/2000/svg", "svg:script")"#,
            r#"document.createElementNS("http://www.w3.org/1999/xhtml", "style")"#,
            r#"document.createElementNS("http://www.w3.org/2000/svg", "svg:style")"#,
            r#"document.implementation.createHTMLDocument("x").createElementNS("http://www.w3.org/2000/svg", "svg:script")"#,
        ] {
            let res = vm.eval_ts_with_doc(bad, Some(&mut doc));
            assert!(res.is_err(), "Signal-2 must block: {bad}");
        }
    }

    #[test]
    fn wave6_sparse_obj_proto_locale_domtokenlist_stream_xhr() {
        let policy = JsPolicy {
            net: NetCapability {
                allowed_hosts: vec!["api.blindlabs.test".to_string()],
            },
            ..JsPolicy::default()
        };
        let mut vm = RegVm::new(policy);
        vm.install_web_apis();
        vm.register_fetch_fixture("https://api.blindlabs.test/xhr_ev", "xhr-ok");
        let mut doc = crate::html_dom::parse_html_sanitized(
            r#"<html><body><div id="box" class="a b"></div></body></html>"#,
        );
        let src = r#"
const sp = [];
sp[10] = 42;
const sparseOk = sp.length === 11 && sp[0] === undefined && sp[9] === undefined && sp[10] === 42;

const ev = new Event("e");
const u = new URL("https://blindlabs.ai/docs?k=1");
const usp = new URLSearchParams("x=1&y=2");
const dt = new Date(1700000000000);
const u8 = new Uint8Array([1, 2, 3]);
const mp = new Map([["a", 1]]);
const st = new Set([1]);
const el = document.getElementById("box");
const cl = el.classList;
const ce = new CustomEvent("ce", { detail: 7 });
const ac = new AbortController();
const te = new TextEncoder();
const td = new TextDecoder();
const obs = new MutationObserver(() => {});
const mql = matchMedia("(min-width: 1px)");
const tw = document.createTreeWalker(el, 1, null, false);
const hdoc = document.implementation.createHTMLDocument("t");
const ab = new ArrayBuffer(4);
const f32 = new Float32Array([1, 2]);
const rs0 = new ReadableStream({});
const rdr = rs0.getReader();

const protoOk = [
    ev.hasOwnProperty("currentTarget"),
    ce.hasOwnProperty("detail"),
    !ev.hasOwnProperty("\x01kind"),
    !ev.propertyIsEnumerable("\x01kind"),
    u.toString() === "https://blindlabs.ai/docs?k=1",
    !u.hasOwnProperty("nonexistent"),
    usp.toString() === "x=1&y=2",
    !usp.hasOwnProperty("nonexistent"),
    cl.toString() === "a b",
    cl.hasOwnProperty("length"),
    dt.valueOf() === 1700000000000,
    !dt.hasOwnProperty("nonexistent"),
    u8.hasOwnProperty("0"),
    !mp.hasOwnProperty("x"),
    !st.hasOwnProperty("x"),
    !(42).hasOwnProperty("x"),
    !true.hasOwnProperty("x"),
    !el.hasOwnProperty("nonexistent"),
    typeof el.toString() === "string",
    !document.hasOwnProperty("nonexistent"),
    typeof window.toString() === "string",
    !ac.hasOwnProperty("x"),
    !ac.signal.hasOwnProperty("x"),
    !te.hasOwnProperty("x"),
    !td.hasOwnProperty("x"),
    !obs.hasOwnProperty("x"),
    !mql.hasOwnProperty("x"),
    !el.style.hasOwnProperty("x"),
    !document.fonts.hasOwnProperty("x"),
    !document.implementation.hasOwnProperty("x"),
    !hdoc.hasOwnProperty("x"),
    !tw.hasOwnProperty("x"),
    !ab.hasOwnProperty("x"),
    f32.toString() === "1,2",
    !f32.hasOwnProperty("x"),
    !rs0.hasOwnProperty("x"),
    !rdr.hasOwnProperty("x"),
    !performance.hasOwnProperty("x"),
    !localStorage.hasOwnProperty("x"),
].every(Boolean);

const clLen0 = cl.length;
const clVal0 = cl.value;
const clIt0 = cl.item(0);
const clIt1 = cl.item(1);
const clItNeg = cl.item(-1);
const repOk = cl.replace("a", "c");
const repMiss = cl.replace("missing", "z");
const clLen1 = cl.length;
const clVal1 = cl.value;
cl.add("d");
const clLen2 = cl.length;
const clVal2 = cl.value;
cl.remove("b");
cl.toggle("d", false);
const clLen3 = cl.length;
const clVal3 = cl.value;

let ds0 = null;
let ds1 = null;
const rs = new ReadableStream({
    start(controller) {
        ds0 = controller.desiredSize;
        controller.enqueue("chunk");
        controller.close();
        ds1 = controller.desiredSize;
    }
});
let dsErr = "unset";
const rsErr = new ReadableStream({
    start(controller) {
        controller.error("boom");
        dsErr = controller.desiredSize;
    }
});

let xhrLoads = 0;
let xhrRmv = 0;
const xhr = new XMLHttpRequest();
const rmvFn = () => { xhrRmv = xhrRmv + 1; };
xhr.addEventListener("load", () => { xhrLoads = xhrLoads + 1; });
xhr.addEventListener("load", rmvFn);
xhr.removeEventListener("load", rmvFn);
xhr.open("GET", "https://api.blindlabs.test/xhr_ev");
xhr.send();

[
    sparseOk,
    protoOk,
    (1234567.89).toLocaleString() === "1,234,567.89",
    (-1000).toLocaleString() === "-1,000",
    (42).toLocaleString() === "42",
    "alpha".localeCompare("beta") < 0,
    "alpha".localeCompare("alpha") === 0,
    "zeta".localeCompare("beta") > 0,
    clLen0 === 2 && clVal0 === "a b" && clIt0 === "a" && clIt1 === "b" && clItNeg === null,
    repOk === true && repMiss === false,
    clLen1 === 2 && clVal1 === "c b",
    clLen2 === 3 && clVal2 === "c b d",
    clLen3 === 1 && clVal3 === "c",
    ds0 === 1 && ds1 === 0 && dsErr === null && typeof rs === "object" && typeof rsErr === "object",
    xhrLoads === 1 && xhrRmv === 0 && xhr.responseText === "xhr-ok",
].join(",")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave6 features");
        let expected = vec!["true"; 15].join(",");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));

        // Counterfactual negative traps:
        assert!(matches!(
            vm.eval_ts_with_doc(r#"const a = []; a[1e9] = 1;"#, Some(&mut doc)),
            Err(JsTrap::HeapLimitExceeded)
        ));
        assert!(matches!(
            vm.eval_ts_with_doc(r#"Object.prototype.hasOwnProperty.call(null, "a");"#, Some(&mut doc)),
            Err(JsTrap::TypeError(_))
        ));
        for bad in [
            r#"(new Event("e")).hasOwnProperty("__proto__");"#,
            r#"document.hasOwnProperty("__proto__");"#,
            r#"document.getElementById("box").hasOwnProperty("__proto__");"#,
            r#"(new Map()).hasOwnProperty("__proto__");"#,
            r#"localStorage.hasOwnProperty("__proto__");"#,
            r#"(new WeakMap()).hasOwnProperty("__proto__");"#,
            r#"(new WeakRef({})).hasOwnProperty("__proto__");"#,
            r#"(new WeakSet()).hasOwnProperty("__proto__");"#,
        ] {
            let res = vm.eval_ts_with_doc(bad, Some(&mut doc));
            assert!(matches!(res, Err(JsTrap::PrototypePollutionBlocked)), "must trap __proto__: {bad}");
        }
    }

    #[test]
    fn wave6b_number_constants_and_weak_collections() {
        let mut doc = crate::html_dom::parse_html_sanitized("<html><body></body></html>");
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const k1 = { id: 1 };
const k2 = [2, 3];
const sym = Symbol("weak");
const wm = new WeakMap([[k1, 42]]);
wm.set(k2, "ok").set(sym, 99);
const wmHas1 = wm.has(k1) && wm.get(k1) === 42;
const wmHas2 = wm.get(k2) === "ok" && wm.get(sym) === 99;
const wmPrim = wm.get(123) === undefined && wm.has("x") === false && wm.delete(null) === false;
const wmDel = wm.delete(k1) === true && wm.has(k1) === false;

const wr = new WeakRef(k1);
const wrSym = new WeakRef(sym);
const wrOk = wr.deref() === k1 && wrSym.deref() === sym;

const ws = new WeakSet([k1]);
ws.add(sym);
const wsOk = ws.has(k1) && ws.has(sym) && !ws.has(123) && !ws.delete("x") && ws.delete(k1) && !ws.has(k1);

const isSafe = Number.isSafeInteger;
[
    Number.MIN_SAFE_INTEGER.toString() === "-9007199254740991",
    Number.MAX_SAFE_INTEGER.toString() === "9007199254740991",
    Number.MAX_VALUE > 0 && Number.MIN_VALUE > 0 && Number.EPSILON > 0,
    Number.isNaN(Number.NaN) && Number.POSITIVE_INFINITY === Infinity && Number.NEGATIVE_INFINITY === -Infinity,
    Number.isSafeInteger(9007199254740991) && !Number.isSafeInteger(9007199254740992),
    isSafe(-9007199254740991) && !isSafe(-9007199254740992) && !isSafe(1.5) && !isSafe("1"),
    typeof Math.toString() === "string" && typeof JSON.toString() === "string",
    typeof WeakMap === "function" && typeof WeakRef === "function" && typeof WeakSet === "function",
    wm instanceof WeakMap && wr instanceof WeakRef && ws instanceof WeakSet,
    wmHas1 && wmHas2 && wmPrim && wmDel,
    wrOk && wsOk,
].join(",")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave6b number & weak collections");
        let expected = vec!["true"; 11].join(",");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));

        for bad in [
            r#"(new WeakMap()).set(123, 1);"#,
            r#"(new WeakMap()).set("str", 1);"#,
            r#"(new WeakMap()).set(Symbol.for("reg"), 1);"#,
            r#"new WeakMap([[123, 1]]);"#,
            r#"new WeakRef(42);"#,
            r#"new WeakRef(Symbol.for("reg"));"#,
            r#"(new WeakSet()).add(null);"#,
            r#"(new WeakSet()).add(Symbol.for("reg"));"#,
        ] {
            let res = vm.eval_ts_with_doc(bad, Some(&mut doc));
            assert!(matches!(res, Err(JsTrap::TypeError(_))), "must throw TypeError: {bad}");
        }
    }

    #[test]
    fn webidl_hierarchy_custom_elements_and_pareto_intrinsics() {
        let mut doc = crate::html_dom::parse_html_sanitized(
            r#"<html><body><div id="box"><input name="q">hello<span>end</span></div></body></html>"#,
        );
        let mut vm = RegVm::new(JsPolicy::default());
        vm.page_url = "https://news.example.com/world/index.html".to_string();
        vm.install_web_apis();
        assert_eq!(vm.heap_len(), 0, "install_web_apis must keep startup heap empty");

        let src = r#"
class AstroIsland extends HTMLElement {
  constructor() { super(); }
}
customElements.define("astro-island", AstroIsland);
const ceHit = customElements.get("astro-island") === AstroIsland;
const island = new AstroIsland();
island.setAttribute("uid", "a1");
const t1 = island.toggleAttribute("open");
const t2 = island.hasAttribute("open");
const t3 = island.toggleAttribute("open");
let evSeen = "";
island.addEventListener("ping", function(e) { evSeen = e.type; });
island.dispatchEvent(new CustomEvent("ping"));
const ceOk = ceHit
  && (island instanceof AstroIsland)
  && (island instanceof HTMLElement)
  && (island instanceof Element)
  && (island instanceof Node)
  && (island instanceof EventTarget)
  && Object.getPrototypeOf(AstroIsland) === HTMLElement
  && island.getAttribute("uid") === "a1"
  && t1 === true && t2 === true && t3 === false
  && evSeen === "ping";

const box = document.getElementById("box");
const firstN = box.firstChild;
const txtN = firstN.nextSibling;
const endN = txtN.nextSibling;
const boxTog1 = box.toggleAttribute("data-open");
const boxTog2 = box.hasAttribute("data-open");
const boxTog3 = box.toggleAttribute("data-open", false);
const domOk = Object.getPrototypeOf(box) === HTMLElement.prototype
  && (document instanceof HTMLDocument)
  && (document instanceof Document)
  && (document instanceof Node)
  && (window instanceof Window)
  && (window instanceof EventTarget)
  && firstN.ownerDocument === document
  && firstN.isConnected === true
  && txtN.data === "hello" && txtN.nodeValue === "hello"
  && box.nodeValue === null && box.data === null
  && endN.previousSibling === txtN
  && box.lastChild === endN
  && boxTog1 && boxTog2 && !boxTog3
  && document.getElementsByName("q").length === 1
  && document.compatMode === "CSS1Compat"
  && document.characterSet === "UTF-8";

const u = new URL(".", location);
const urlOk = u.href === "https://news.example.com/world/" && location.toString() === "https://news.example.com/world/index.html";

const bytes = new Uint8Array(16);
crypto.getRandomValues(bytes);
const i32 = new Int32Array(4);
crypto.getRandomValues(i32);
let nz = false;
for (let i = 0; i < 16; i++) { if (bytes[i] !== 0) nz = true; }
const uuid = crypto.randomUUID();
const cryptoOk = nz && i32.length === 4 && uuid.length === 36;

const d = new Date(1700000000000);
const tzOk = d.getTimezoneOffset() === 0 && d.getUTCFullYear() === 2023;
d.setTime(0);
const dateOk = tzOk && d.getTime() === 0 && d.getFullYear() === 1970;

const h = new Headers([["X-One", "1"], ["X-One", "2"]]);
h.set("X-Two", "two");
const hdrOk = h.get("x-one") === "1, 2" && h.has("X-TWO") && h.keys().length === 2;

let intervalHit = 0;
setInterval(function() { intervalHit += 1; }, 1);
const encOk = atob(btoa("ZeroJS!")) === "ZeroJS!"
  && decodeURI(encodeURI("https://a.b/q?k=a b")) === "https://a.b/q?k=a b"
  && decodeURI("https://a.b/q?r=%2F") === "https://a.b/q?r=%2F"
  && typeof console.log.bind === "function"
  && typeof window.screen.width === "number"
  && typeof window.history.length === "number"
  && (new ReadableStream({}).pipeThrough(new TextEncoderStream()) instanceof ReadableStream)
  && (new TextDecoderStream().writable.locked === false)
  && (document.implementation.createHTMLDocument("t") instanceof HTMLDocument);

[ceOk, domOk, urlOk, cryptoOk, dateOk, hdrOk, encOk].join("|")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("webidl hierarchy & pareto");
        let expected = vec!["true"; 7].join("|");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));
    }

    #[test]
    fn webidl_signal2_counterfactual_locks() {
        let mut doc = crate::html_dom::parse_html_sanitized("<html><body><div>x</div></body></html>");
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();

        for bad_ctor in [
            "new HTMLElement();",
            "new Element();",
            "new Node();",
            "new HTMLScriptElement();",
            "class BadScript extends HTMLScriptElement {} new BadScript();",
        ] {
            let res = vm.eval_ts_with_doc(bad_ctor, Some(&mut doc));
            assert!(matches!(res, Err(JsTrap::TypeError(_))), "illegal ctor must fail closed: {bad_ctor}");
        }

        for bad_tag in [
            r#"document.createElement("script");"#,
            r#"document.createElement("iframe");"#,
        ] {
            let res = vm.eval_ts_with_doc(bad_tag, Some(&mut doc));
            assert!(res.is_err(), "blocked tag must stay blocked: {bad_tag}");
        }

        for proto_attack in [
            "HTMLElement.prototype.__proto__ = {};",
            "Element.prototype.__proto__ = {};",
            "Node.prototype.__proto__ = {};",
            "EventTarget.prototype.__proto__ = {};",
            "HTMLElement.prototype.polluted = 1;",
            "Element.prototype.polluted = 1;",
            "Node.prototype.polluted = 1;",
            "Headers.prototype.polluted = 1;",
        ] {
            let res = vm.eval_ts_with_doc(proto_attack, Some(&mut doc));
            assert!(res.is_err(), "sealed WebIDL prototype mutation must fail closed: {proto_attack}");
        }

        let dyn_interval = vm.eval_ts_with_doc(r#"setInterval("1+1", 10);"#, Some(&mut doc));
        assert!(matches!(dyn_interval, Err(JsTrap::DynamicCodeForbidden)));
    }

    #[test]
    fn wave2_comment_characterdata_hasattr_descriptors_counterfactual() {
        let mut doc = crate::parse_html5(
            r#"<html><head><script>var inlineFirst = 1;</script><script src="/static/plausible.js" data-domain="python.org"></script></head><body><div id="rc"><!--$?--><template id="B:0"></template><!--/$--></div></body></html>"#,
        );
        let mut vm = RegVm::new(JsPolicy::default());
        vm.set_page_url("https://www.python.org/downloads/");
        vm.install_web_apis();
        assert_eq!(vm.heap_len(), 0, "startup heap must stay 0 after install_web_apis");

        let src = r##"
const rc = document.getElementById("rc");
const tw = document.createTreeWalker(rc, NodeFilter.SHOW_COMMENT, null, false);
const c1 = tw.nextNode();
const c2 = tw.nextNode();
const cEnd = tw.nextNode();
const tpl = c1.nextSibling;
const c2Prev = c2.previousSibling;

const commentOk = c1 !== null && c2 !== null && cEnd === null
  && c1.nodeType === 8 && c1.nodeName === "#comment"
  && c1.data === "$?" && c1.nodeValue === "$?" && c1.textContent === "$?"
  && c1.length === 2
  && tpl !== null && tpl.id === "B:0" && c2Prev === tpl
  && Node.COMMENT_NODE === 8 && Node.TEXT_NODE === 3;

c1.appendData("!");
const afterAppend = c1.data;
c1.insertData(1, "X");
const afterInsert = c1.data;
const sub = c1.substringData(1, 2);
c1.replaceData(1, 2, "Y");
const afterReplace = c1.data;
c1.deleteData(1, 1);
const afterDelete = c1.data;
c1.data = "$?";

const cClone = c1.cloneNode(false);
const tNode = document.createTextNode("hi");
tNode.appendData("!");
const tClone = tNode.cloneNode(false);

const cCtor = new Comment("abc");
cCtor.appendData("d");
const cCtorClone = cCtor.cloneNode(false);
const tCtor = new Text("xyz");
tCtor.deleteData(1, 1);
const ctorLinksOk = cCtor.parentNode === null && cCtor.previousSibling === null
  && cCtor.nextSibling === null && cCtor.firstChild === null && cCtor.lastChild === null
  && cCtor.isConnected === false && Array.isArray(cCtor.childNodes)
  && tCtor.parentNode === null && tCtor.isConnected === false
  && cCtor.data === "abcd" && cCtorClone.data === "abcd" && cCtorClone.nodeType === 8
  && tCtor.data === "xz";

const inert = document.implementation.createHTMLDocument("");
const inertComment = inert.createComment("inert-c");
const baseEl = inert.createElement("base");
baseEl.href = "https://pytorch.org/";
inert.head.appendChild(baseEl);

const cs = document.currentScript;
const hasDomain = cs.hasAttribute("DATA-DOMAIN");
const hasMissing = cs.hasAttribute("data-missing");
const descSrc = { a: 1, b: "two" };
Object.freeze(descSrc);
const descs = Object.getOwnPropertyDescriptors(descSrc);
const arrDescs = Object.getOwnPropertyDescriptors([10]);
const strDescs = Object.getOwnPropertyDescriptors("ok");

const miscOk = afterAppend === "$?!" && afterInsert === "$X?!" && sub === "X?"
  && afterReplace === "$Y!" && afterDelete === "$!" && c1.data === "$?"
  && cClone.nodeType === 8 && cClone.nodeName === "#comment" && cClone.data === "$?"
  && tNode.data === "hi!" && tClone.nodeType === 3 && tClone.data === "hi!"
  && inertComment.nodeType === 8 && inertComment.data === "inert-c"
  && baseEl.tagName === "BASE" && baseEl.href === "https://pytorch.org/"
  && cs.src === "https://www.python.org/static/plausible.js"
  && hasDomain === true && hasMissing === false && hasDomain !== hasMissing
  && descs.a.value === 1 && descs.a.writable === false && descs.b.enumerable === true
  && arrDescs[0].value === 10 && arrDescs.length.value === 1
  && strDescs[0].value === "o" && strDescs.length.value === 2;

[commentOk, ctorLinksOk, miscOk].join("|")
"##;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave2 webidl features");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str("true|true|true".to_string()));

        // Counterfactual: null.hasAttribute throws TypeError; Object.getOwnPropertyDescriptors(null) throws TypeError
        let null_has_attr = vm.eval_ts_with_doc(r#"null.hasAttribute("id");"#, Some(&mut doc));
        assert!(matches!(null_has_attr, Err(JsTrap::TypeError(_))));
        let null_descs = vm.eval_ts_with_doc(r#"Object.getOwnPropertyDescriptors(null);"#, Some(&mut doc));
        assert!(matches!(null_descs, Err(JsTrap::TypeError(_))));

        // Counterfactual: live document.createElement("base") stays blocked unlike inert HTMLDocument
        let live_base = vm.eval_ts_with_doc(r#"document.createElement("base");"#, Some(&mut doc));
        assert_ne!(live_base.is_ok(), true);

        // Counterfactual: TreeWalker(SHOW_TEXT) skips comment nodes while SHOW_COMMENT finds them
        let tw_text = vm
            .eval_ts_with_doc(
                r#"document.createTreeWalker(document.getElementById("rc"), NodeFilter.SHOW_TEXT, null, false).nextNode() === null"#,
                Some(&mut doc),
            )
            .expect("tw text");
        assert_eq!(vm.word_to_jsval(tw_text), JsVal::Bool(true));

        // Signal-2 prototype pollution traps & sealed_proto = true invariant
        for proto_attack in [
            "Comment.prototype.__proto__ = {};",
            "Comment.prototype.polluted = 1;",
            "CharacterData.prototype.__proto__ = {};",
            "CharacterData.prototype.polluted = 1;",
            "Node.prototype.__proto__ = {};",
            "Node.prototype.polluted = 1;",
            "Element.prototype.__proto__ = {};",
            "Element.prototype.polluted = 1;",
        ] {
            let res = vm.eval_ts_with_doc(proto_attack, Some(&mut doc));
            assert!(res.is_err(), "sealed prototype must fail closed: {proto_attack}");
        }
        for ctor_name in ["Comment", "CharacterData", "Node", "Element"] {
            let sym = vm.syms.intern(ctor_name);
            let cw = *vm.globals.get(&sym).expect("ctor global");
            let poid = vm
                .resolve_proto_prop_mut(cw)
                .expect("proto")
                .and_then(|w| w.as_obj_id())
                .expect("proto oid");
            assert!(vm.objects[poid as usize].sealed_proto, "{ctor_name}.prototype must stay sealed_proto");
        }
    }

    #[test]
    fn wave2_tail_accessor_document_websocket_counterfactual() {
        let mut vm = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["example.com".to_string()] },
            ..JsPolicy::default()
        });
        assert_eq!(vm.heap_len(), 0, "RegVm startup must allocate zero heap objects");
        let mut doc = crate::parse_html5("<!doctype html><html><body><div>hi</div></body></html>");
        let src = r##"
const exp = {};
let backing = 10;
Object.defineProperty(exp, "t", { enumerable: true, get: () => () => 42 });
Object.defineProperty(exp, "v", {
  enumerable: true,
  get: () => backing + 1,
  set: (n) => { backing = n * 2; }
});
const callDirect = exp.t();
const callIndirect = (0, exp.t)();
const beforeSet = exp.v;
exp.v = 7;
const afterSet = exp.v;
const descT = Object.getOwnPropertyDescriptor(exp, "t");
const descsExp = Object.getOwnPropertyDescriptors(exp);
const assigned = Object.assign({}, exp);
const created = Object.create(null, { x: { get: () => 99 } });

const protoObj = {};
Object.defineProperty(protoObj, "inherited", { get: function() { return this.seed + 5; } });
const childObj = Object.create(protoObj);
childObj.seed = 37;

const docOk = document.nodeType === 9 && document.nodeName === "#document"
  && document.nodeValue === null && document.textContent === null
  && document.DOCUMENT_NODE === 9
  && document.implementation.createHTMLDocument("i").nodeName === "#document";

const ws = new WebSocket("wss://example.com/stream");
let wsClosed = false;
ws.onclose = () => { wsClosed = true; };
const wsBefore = ws.readyState;
ws.send("ping");
ws.close();

[
  callDirect === 42 && callIndirect === 42,
  beforeSet === 11 && afterSet === 15,
  typeof descT.get === "function" && descT.value === undefined && typeof descsExp.v.set === "function",
  assigned.v === 15 && created.x === 99 && childObj.inherited === 42,
  docOk,
  ws instanceof WebSocket && ws instanceof EventTarget && WebSocket.OPEN === 1,
  ws.url === "wss://example.com/stream" && wsBefore === 0 && ws.readyState === 3 && wsClosed
].join("|")
"##;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave2 tail builtins");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str("true|true|true|true|true|true|true".to_string()));

        // Counterfactual: element nodeType != document nodeType; redefining accessor as data replaces getter
        let div_nt = vm.eval_ts_with_doc("document.createElement('div').nodeType", Some(&mut doc)).expect("div nodeType");
        assert_ne!(vm.word_to_jsval(div_nt), JsVal::Num(9.0));
        let redef_a = vm.eval_ts("const r = {}; Object.defineProperty(r, 'k', { get: () => 1 }); r.k").expect("redefine before");
        let redef_b = vm.eval_ts("Object.defineProperty(r, 'k', { value: 2 }); r.k").expect("redefine after");
        assert_eq!(vm.word_to_jsval(redef_a), JsVal::Num(1.0));
        assert_eq!(vm.word_to_jsval(redef_b), JsVal::Num(2.0));
        assert_ne!(vm.word_to_jsval(redef_a), vm.word_to_jsval(redef_b));

        // Signal-2 traps: accessor pollution on sealed prototypes / window.eval, plus WebSocket egress blocks
        for atk in [
            "Object.defineProperty(Object.prototype, 'pwn', { get: () => 1 });",
            "Object.defineProperty(window, 'eval', { get: () => 1 });",
            "WebSocket.prototype.polluted = 1;",
        ] {
            assert!(vm.eval_ts(atk).is_err(), "Signal-2 must block: {atk}");
        }
        let ws_sym = vm.syms.intern("WebSocket");
        let ws_cw = *vm.globals.get(&ws_sym).expect("WebSocket global");
        let ws_poid = vm.resolve_proto_prop_mut(ws_cw).expect("proto").and_then(|w| w.as_obj_id()).expect("proto oid");
        assert!(vm.objects[ws_poid as usize].sealed_proto, "WebSocket.prototype must stay sealed_proto");

        for bad_ws in [
            "new WebSocket('wss://evil.test/ws');",
            "new WebSocket('wss://example.com/tok_secret');",
            "new WebSocket('wss://example.com/../leak');",
            "new WebSocket('javascript:alert(1)');",
        ] {
            assert!(matches!(vm.eval_ts(bad_ws), Err(JsTrap::EgressBlocked(_))), "must block: {bad_ws}");
        }
        let mut vm_def = RegVm::new(JsPolicy::default());
        assert!(matches!(vm_def.eval_ts("new WebSocket('wss://example.com');"), Err(JsTrap::EgressBlocked(_))));
    }

    #[test]
    fn wave2b_meta_content_and_webidl_tail_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        assert_eq!(vm.heap_len(), 0, "RegVm startup must allocate zero heap objects");
        let html = r##"<!doctype html><html lang="en" data-named-page-type="Home page">
          <head>
            <meta id="site_theme" name="site_theme" data-site-theme="device"/>
            <meta name="gtm-dataLayer" content="{&quot;event&quot;:&quot;Homepage&quot;,&quot;page_type&quot;:&quot;Homepage&quot;}"/>
            <meta name="empty-meta"/>
            <meta http-equiv="refresh" content="5"/>
            <link id="preload_js" rel="preload" as="script" crossorigin="anonymous" media="screen"/>
            <style class="theme-flash-mitigation"></style>
          </head>
          <body>
            <template id="B:0"></template>
            <script nomodule nonce="n-1" src="/legacy.js"></script>
          </body>
        </html>"##;
        let mut doc = crate::parse_html5(html);
        let src = r##"
const metaContent = document.head.querySelector('meta[name="gtm-dataLayer"]')?.content;
const parsed = JSON.parse(metaContent);
parsed.event = "AP Configuration";
const emptyMetaContent = document.querySelector('meta[name="empty-meta"]')?.content;
const refreshMeta = document.querySelector('meta[http-equiv="refresh"]');
const refreshEquiv = refreshMeta?.httpEquiv;
const refreshContent = refreshMeta?.content;
const tplContent = document.getElementById("B:0").content;
const lnk = document.getElementById("preload_js");
const sc = document.querySelector("script[nomodule]");
const mql = window.matchMedia("(prefers-color-scheme: dark)");
const siteTheme = document.querySelector("#site_theme").dataset.siteTheme;
const styleTag = document.querySelector(".theme-flash-mitigation");
[
  parsed.event === "AP Configuration" && parsed.page_type === "Homepage",
  emptyMetaContent === "" && refreshEquiv === "refresh" && refreshContent === "5",
  typeof tplContent !== "string" && tplContent !== undefined && tplContent.nodeType === 11,
  lnk.as === "script" && lnk.crossOrigin === "anonymous" && lnk.media === "screen",
  sc.noModule === true && sc.nonce === "n-1" && sc.crossOrigin === null,
  document.documentElement.lang === "en" && mql.matches === false && siteTheme === "device",
  styleTag === null
].join("|")
"##;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave2b reflected IDL");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str("true|true|true|true|true|true|true".to_string()));

        // Counterfactual: <meta>.content is a string ("5") while <template>.content is a DocumentFragment (nodeType 11)
        let meta_ty = vm
            .eval_ts_with_doc("typeof document.head.querySelector('meta[http-equiv=\"refresh\"]').content", Some(&mut doc))
            .expect("meta content type");
        let tpl_ty = vm
            .eval_ts_with_doc("typeof document.getElementById('B:0').content", Some(&mut doc))
            .expect("template content type");
        assert_ne!(vm.word_to_jsval(meta_ty), vm.word_to_jsval(tpl_ty));
        assert_eq!(vm.word_to_jsval(meta_ty), JsVal::Str("string".to_string()));

        // Counterfactual: Signal-2 <style> and prototype pollution remain locked
        assert!(matches!(
            vm.eval_ts_with_doc("document.createElement('style');", Some(&mut doc)),
            Err(JsTrap::TypeError(_))
        ));
        for atk in [
            "Element.prototype.polluted = 1;",
            "Element.prototype.__proto__ = {};",
            "HTMLElement.prototype.polluted = 1;",
            "WebSocket.prototype.__proto__ = {};",
        ] {
            assert!(
                matches!(vm.eval_ts_with_doc(atk, Some(&mut doc)), Err(JsTrap::PrototypePollutionBlocked)),
                "Signal-2 must block: {atk}"
            );
        }
        for ctor_name in ["Element", "HTMLElement", "WebSocket", "MediaQueryList"] {
            let sym = vm.syms.intern(ctor_name);
            let cw = *vm.globals.get(&sym).expect("ctor global");
            let poid = vm
                .resolve_proto_prop_mut(cw)
                .expect("proto")
                .and_then(|w| w.as_obj_id())
                .expect("proto oid");
            assert!(vm.objects[poid as usize].sealed_proto, "{ctor_name}.prototype must stay sealed_proto");
        }
    }

    #[test]
    fn webidl_dag_acyclic_and_inheritance_laws() {
        assert!(webidl_table::dag_is_acyclic(), "WEBIDL_DAG must be strictly acyclic");
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "HTMLMediaElement"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "HTMLElement"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "Element"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "Node"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "EventTarget"));
        assert!(webidl_table::dag_inherits("PointerEvent", "MouseEvent"));
        assert!(webidl_table::dag_inherits("PointerEvent", "UIEvent"));
        assert!(webidl_table::dag_inherits("PointerEvent", "Event"));
        assert!(webidl_table::dag_inherits("File", "Blob"));
        // Counterfactual: Event does not inherit from Node, and feature-probe traps are absent
        assert!(!webidl_table::dag_inherits("Event", "Node"));
        for trap in ["ActiveXObject", "Polymer", "ManagedMediaSource", "WebAssembly", "Worker"] {
            assert!(
                !webidl_table::WEBIDL_DAG.iter().any(|&(k, _)| k == trap),
                "feature-probe trap {trap} must stay out of WEBIDL_DAG"
            );
        }
    }
}
