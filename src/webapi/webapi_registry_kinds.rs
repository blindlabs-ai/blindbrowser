//! Static WebIDL global function descriptors and runtime kind-method dispatch table.

use crate::constants::vm_sentinels::{
    HOOK_ATOB, HOOK_BTOA, HOOK_DECODE_URI, HOOK_ENCODE_URI, HOOK_GET_COMPUTED_STYLE,
    HOOK_MATCH_MEDIA, HOOK_RAF, KEY_CANCEL_RAF, KEY_RIC, KEY_SET_INTERVAL,
};
use super::webapi_abort_ws::{call_abort_ctrl_method, call_abort_signal_method};
use super::webapi_canvas2d::{
    call_canvas2d_method, call_canvas_gradient_method, call_canvas_pattern_method,
};
use super::webapi_crypto_text::{call_text_decoder_method, call_text_encoder_method};
use super::webapi_cssom::{
    call_css_style_method, call_css_style_sheet_method, call_font_face_set_method,
    call_inert_event_target_method,
};
use super::webapi_dataview::{call_array_buffer_method, call_data_view_method};
use super::webapi_doc::{
    call_dom_implementation_method, call_html_document_method, call_html_script_method,
};
use super::webapi_dom_idl_ext::{call_collection_method, call_node_iterator_method};
use super::webapi_dom_nodes::call_web_node_elem_method;
use super::webapi_dom_parser::call_dom_parser_method;
use super::webapi_elem::{call_element_internals_method, call_named_node_map_method};
use super::webapi_token_list::call_dom_token_list_method;
use super::webapi_events::call_event_method;
use super::webapi_fetch::{call_request_method, call_response_method};
use super::webapi_file_css::call_file_reader_method;
use super::webapi_geom::{call_dom_rect_method, call_range_method};
use super::webapi_headers_usp::call_kv_pair_list_method;
use super::webapi_intl_extra::call_intl_extra_method;
use super::webapi_media::{
    call_animation_method, call_media_source_method, call_message_channel_method,
    call_message_port_method, call_source_buffer_method,
};
use super::webapi_observers::call_observer_method;
use super::webapi_platform::{
    call_blob_method, call_form_data_method, call_xml_serializer_method,
};
use super::webapi_readable_stream::{call_rs_controller_method, call_rs_reader_method};
use super::webapi_streams::{
    call_readable_stream_method_ext, call_tf_controller_method, call_transform_stream_method,
    call_writable_stream_method, call_ws_writer_method,
};
use super::webapi_streams_intl::call_intl_fmt_method;
use super::webapi_timers::call_date_ms_method;
use super::webapi_tree_walker::call_tree_walker_method;
use super::webapi_typed_arrays::call_typed_array_method;
use super::webapi_url::call_url_method;
use super::webapi_weak::{call_weak_map_method, call_weak_ref_method, call_weak_set_method};
use super::webapi_window::{
    call_history_method, call_trusted_policy_method, call_trusted_types_method,
    call_trusted_value_method,
};
use super::webapi_xhr::call_xhr_method;
use super::webapi_xpath::{
    call_xpath_evaluator_method, call_xpath_expression_method, call_xpath_result_method,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) type WebApiMethodFn =
    fn(&mut RegVm, JsWord, u32, &str, &[JsWord], Option<&mut Document>) -> Result<JsWord, JsTrap>;

pub(super) struct WebApiKindDesc {
    pub(super) kind: &'static str,
    pub(super) call: WebApiMethodFn,
}

pub(super) struct GlobalFnDesc {
    pub(super) global_name: &'static str,
    pub(super) hook_name: &'static str,
    pub(super) argc: u8,
}

pub(super) const GLOBAL_FN_DESCS: &[GlobalFnDesc] = &[
    GlobalFnDesc { global_name: "requestAnimationFrame", hook_name: HOOK_RAF, argc: 1 },
    GlobalFnDesc { global_name: "cancelAnimationFrame", hook_name: KEY_CANCEL_RAF, argc: 1 },
    GlobalFnDesc { global_name: "requestIdleCallback", hook_name: KEY_RIC, argc: 1 },
    GlobalFnDesc { global_name: "cancelIdleCallback", hook_name: KEY_CANCEL_RAF, argc: 1 },
    GlobalFnDesc { global_name: "setInterval", hook_name: KEY_SET_INTERVAL, argc: 2 },
    GlobalFnDesc { global_name: "decodeURI", hook_name: HOOK_DECODE_URI, argc: 1 },
    GlobalFnDesc { global_name: "encodeURI", hook_name: HOOK_ENCODE_URI, argc: 1 },
    GlobalFnDesc { global_name: "atob", hook_name: HOOK_ATOB, argc: 1 },
    GlobalFnDesc { global_name: "btoa", hook_name: HOOK_BTOA, argc: 1 },
    GlobalFnDesc { global_name: "matchMedia", hook_name: HOOK_MATCH_MEDIA, argc: 1 },
    GlobalFnDesc { global_name: "getComputedStyle", hook_name: HOOK_GET_COMPUTED_STYLE, argc: 1 },
];

pub(super) const WEBAPI_KINDS: &[WebApiKindDesc] = &[
    WebApiKindDesc { kind: "URL", call: |vm, _r, oid, n, _a, _d| call_url_method(vm, oid, n) },
    WebApiKindDesc { kind: "URLSearchParams", call: |vm, r, oid, n, a, d| call_kv_pair_list_method(vm, r, oid, n, a, d, false) },
    WebApiKindDesc { kind: "Headers", call: |vm, r, oid, n, a, d| call_kv_pair_list_method(vm, r, oid, n, a, d, true) },
    WebApiKindDesc { kind: "AbortController", call: |vm, _r, oid, n, a, d| call_abort_ctrl_method(vm, oid, n, a, d) },
    WebApiKindDesc {
        kind: "AbortSignal",
        call: |vm, r, oid, n, a, d| call_abort_signal_method(vm, r, oid, n, a, d),
    },
    WebApiKindDesc { kind: "TextEncoder", call: |vm, _r, _o, n, a, _d| call_text_encoder_method(vm, n, a) },
    WebApiKindDesc { kind: "TextDecoder", call: |vm, _r, oid, n, a, _d| call_text_decoder_method(vm, oid, n, a) },
    WebApiKindDesc { kind: "XMLHttpRequest", call: |vm, recv, oid, n, a, d| call_xhr_method(vm, recv, oid, n, a, d) },
    WebApiKindDesc { kind: "Date", call: call_date_ms_method },
    WebApiKindDesc { kind: "DOMTokenList", call: |vm, r, oid, n, a, d| call_dom_token_list_method(vm, r, oid, n, a, d) },
    WebApiKindDesc { kind: "NodeList", call: |vm, r, oid, n, a, d| call_collection_method(vm, r, oid, "NodeList", n, a, d) },
    WebApiKindDesc { kind: "HTMLCollection", call: |vm, r, oid, n, a, d| call_collection_method(vm, r, oid, "HTMLCollection", n, a, d) },
    WebApiKindDesc { kind: "NodeIterator", call: |vm, r, oid, n, _a, d| call_node_iterator_method(vm, r, oid, n, d) },
    WebApiKindDesc { kind: "Attr", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "NamedNodeMap", call: call_named_node_map_method },
    WebApiKindDesc { kind: "Event", call: call_event_method },
    WebApiKindDesc { kind: "ReadableStream", call: call_readable_stream_method_ext },
    WebApiKindDesc { kind: "ReadableStreamDefaultController", call: call_rs_controller_method },
    WebApiKindDesc { kind: "ReadableStreamDefaultReader", call: call_rs_reader_method },
    WebApiKindDesc { kind: "WritableStream", call: call_writable_stream_method },
    WebApiKindDesc { kind: "WritableStreamDefaultWriter", call: call_ws_writer_method },
    WebApiKindDesc { kind: "TransformStream", call: call_transform_stream_method },
    WebApiKindDesc { kind: "TransformStreamDefaultController", call: call_tf_controller_method },
    WebApiKindDesc { kind: "TextEncoderStream", call: call_transform_stream_method },
    WebApiKindDesc { kind: "TextDecoderStream", call: call_transform_stream_method },
    WebApiKindDesc { kind: "DecompressionStream", call: call_transform_stream_method },
    WebApiKindDesc { kind: "FontFaceSet", call: call_font_face_set_method },
    WebApiKindDesc { kind: "Observer", call: call_observer_method },
    WebApiKindDesc { kind: "MediaQueryList", call: call_inert_event_target_method },
    WebApiKindDesc { kind: "CSSStyleDeclaration", call: call_css_style_method },
    WebApiKindDesc { kind: "HTMLScriptElement", call: call_html_script_method },
    WebApiKindDesc { kind: "HTMLElement", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "HTMLAnchorElement", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "HTMLAreaElement", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "HTMLAudioElement", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "ElementInternals", call: call_element_internals_method },
    WebApiKindDesc { kind: "Element", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Node", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "EventTarget", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "DocumentFragment", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "DocumentType", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "ShadowRoot", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Text", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "Comment", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "CDATASection", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "ProcessingInstruction", call: call_web_node_elem_method },
    WebApiKindDesc { kind: "DOMImplementation", call: call_dom_implementation_method },
    WebApiKindDesc { kind: "HTMLDocument", call: call_html_document_method },
    WebApiKindDesc { kind: "Document", call: call_html_document_method },
    WebApiKindDesc { kind: "TreeWalker", call: call_tree_walker_method },
    WebApiKindDesc { kind: "ArrayBuffer", call: call_array_buffer_method },
    WebApiKindDesc { kind: "TypedArray", call: call_typed_array_method },
    WebApiKindDesc { kind: "WeakMap", call: call_weak_map_method },
    WebApiKindDesc { kind: "WeakRef", call: call_weak_ref_method },
    WebApiKindDesc { kind: "WeakSet", call: call_weak_set_method },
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
    WebApiKindDesc { kind: "FileReader", call: call_file_reader_method },
    WebApiKindDesc { kind: "IntlFormatter", call: call_intl_fmt_method },
    WebApiKindDesc { kind: "IntlCollator", call: call_intl_extra_method },
    WebApiKindDesc { kind: "IntlRelativeTimeFormat", call: call_intl_extra_method },
    WebApiKindDesc { kind: "IntlLocale", call: call_intl_extra_method },
    WebApiKindDesc { kind: "XPathEvaluator", call: call_xpath_evaluator_method },
    WebApiKindDesc { kind: "XPathExpression", call: call_xpath_expression_method },
    WebApiKindDesc { kind: "XPathResult", call: call_xpath_result_method },
    WebApiKindDesc { kind: "CanvasRenderingContext2D", call: call_canvas2d_method },
    WebApiKindDesc { kind: "CanvasGradient", call: call_canvas_gradient_method },
    WebApiKindDesc { kind: "CanvasPattern", call: call_canvas_pattern_method },
];

