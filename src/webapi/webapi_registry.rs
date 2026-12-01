//! Static WebIDL constructor, global function, and instance method descriptor tables.

use crate::constants::vm_sentinels::{HOOK_ATOB, HOOK_BTOA, HOOK_DECODE_URI, HOOK_ENCODE_URI, HOOK_GET_COMPUTED_STYLE, HOOK_ILLEGAL_CTOR, HOOK_MATCH_MEDIA, HOOK_RAF, KEY_CANCEL_RAF, KEY_RIC, KEY_SET_INTERVAL};
use crate::constants::webapi::{CLS_ABORT_CONTROLLER, CLS_ABORT_SIGNAL, CLS_ANIMATION, CLS_ANIMATION_EVENT, CLS_ARRAY_BUFFER, CLS_ATTR, CLS_BI64_ARR, CLS_BLOB, CLS_BU64_ARR, CLS_CDATA_SECTION, CLS_CHARACTER_DATA, CLS_CLIPBOARD_EVENT, CLS_CLOSE_EVENT, CLS_COMMENT, CLS_COMPRESSION_STREAM, CLS_CSS, CLS_CSS_STYLE_DECL, CLS_CSS_STYLE_SHEET, CLS_CUSTOM_ELEMENTS, CLS_CUSTOM_ELEMENT_REGISTRY, CLS_CUSTOM_EVENT, CLS_DATA_VIEW, CLS_DATE, CLS_DECOMPRESSION_STREAM, CLS_DOCUMENT, CLS_DOCUMENT_FRAGMENT, CLS_DOM_EXCEPTION, CLS_DOM_MATRIX, CLS_DOM_MATRIX_RO, CLS_DOM_PARSER, CLS_DOM_RECT, CLS_DOM_RECT_RO, CLS_DOM_STRING_MAP, CLS_DOM_TOKEN_LIST, CLS_ELEMENT, CLS_ERROR_EVENT, CLS_EVENT, CLS_EVENT_TARGET, CLS_F32_ARR, CLS_F64_ARR, CLS_FILE, CLS_FILE_READER, CLS_FOCUS_EVENT, CLS_FONT_FACE, CLS_FONT_FACE_SET, CLS_FORM_DATA, CLS_HASHCHANGE_EVENT, CLS_HEADERS, CLS_HISTORY, CLS_HTML_DOCUMENT, CLS_HTML_ELEMENT, CLS_HTML_MEDIA_ELEMENT, CLS_HTML_SCRIPT_EL, CLS_HTML_SLOT_EL, CLS_HTML_TEMPLATE_EL, CLS_I16_ARR, CLS_I32_ARR, CLS_I8_ARR, CLS_INPUT_EVENT, CLS_INTERSECTION_OBSERVER, CLS_INTL, CLS_KEYBOARD_EVENT, CLS_LOCAL_STORAGE, CLS_MEDIA_QUERY_LIST, CLS_MEDIA_SOURCE, CLS_MESSAGE_CHANNEL, CLS_MESSAGE_EVENT, CLS_MESSAGE_PORT, CLS_MOUSE_EVENT, CLS_MUTATION_OBSERVER, CLS_NAMED_NODE_MAP, CLS_NODE, CLS_NODE_FILTER, CLS_OFFSCREEN_CANVAS, CLS_PERFORMANCE, CLS_PERF_ENTRY, CLS_PERF_OBSERVER, CLS_POINTER_EVENT, CLS_POPSTATE_EVENT, CLS_PROC_INSTR, CLS_PROGRESS_EVENT, CLS_PROM_REJ_EVENT, CLS_RANGE, CLS_READABLE_STREAM, CLS_REQUEST, CLS_RESIZE_OBSERVER, CLS_RESPONSE, CLS_RS_CONTROLLER, CLS_RS_READER, CLS_SESSION_STORAGE, CLS_SHADOW_ROOT, CLS_SOURCE_BUFFER, CLS_STORAGE, CLS_STORAGE_EVENT, CLS_TEXT, CLS_TEXT_DECODER, CLS_TEXT_DEC_STREAM, CLS_TEXT_ENCODER, CLS_TEXT_ENC_STREAM, CLS_TOUCH_EVENT, CLS_TRANSFORM_STREAM, CLS_TRANSITION_EVENT, CLS_TREE_WALKER, CLS_TRUSTED_HTML, CLS_TRUSTED_POLICY, CLS_TRUSTED_SCRIPT, CLS_TRUSTED_SCRIPT_URL, CLS_TRUSTED_TYPES, CLS_U16_ARR, CLS_U32_ARR, CLS_U8C_ARR, CLS_UI_EVENT, CLS_URL, CLS_URL_SEARCH_PARAMS, CLS_WEAK_MAP, CLS_WEAK_REF, CLS_WEAK_SET, CLS_WEBSOCKET, CLS_WHEEL_EVENT, CLS_WINDOW, CLS_WRITABLE_STREAM, CLS_XHR, CLS_XML_SERIALIZER, METHODS_ABORT_CTRL, METHODS_ANIMATION, METHODS_ARRAY_BUF, METHODS_BLOB, METHODS_CHARACTER_DATA, METHODS_CSS_STYLE, METHODS_CSS_STYLE_SHEET, METHODS_CUSTOM_ELEM_REG, METHODS_DATA_VIEW, METHODS_DOCUMENT, METHODS_DOM_PARSER, METHODS_DOM_RECT, METHODS_DOM_TOKEN_LIST, METHODS_ELEMENT, METHODS_EVENT_TARGET, METHODS_FILE_READER, METHODS_FONT_FACE, METHODS_FONT_FACE_SET, METHODS_FORM_DATA, METHODS_HEADERS, METHODS_HISTORY, METHODS_HTML_ELEMENT, METHODS_HTML_MEDIA, METHODS_HTML_SLOT, METHODS_MEDIA_SOURCE, METHODS_MESSAGE_PORT, METHODS_NAMED_NODE_MAP, METHODS_NODE, METHODS_OBSERVER, METHODS_OFFSCREEN_CANVAS, METHODS_PERF, METHODS_RANGE, METHODS_READABLE_STREAM, METHODS_REQUEST, METHODS_RESPONSE, METHODS_RS_CTRL, METHODS_RS_READER, METHODS_SHADOW_ROOT, METHODS_SOURCE_BUFFER, METHODS_STORAGE, METHODS_TEXT_DEC, METHODS_TEXT_ENC, METHODS_TREE_WALKER, METHODS_TRUSTED_POLICY, METHODS_TRUSTED_TYPES, METHODS_TRUSTED_VALUE, METHODS_TYPED_ARR, METHODS_URL, METHODS_USP, METHODS_WEAK_MAP, METHODS_WEAK_REF, METHODS_WEAK_SET, METHODS_WEBSOCKET, METHODS_WINDOW, METHODS_WRITABLE_STREAM, METHODS_XHR, METHODS_XML_SERIALIZER};
use super::webapi_abort_ws::{call_abort_ctrl_method, call_abort_signal_method, call_websocket_method, init_abort_ctrl, init_websocket_obj};
use super::webapi_crypto_text::{call_text_decoder_method, call_text_encoder_method, init_text_decoder, init_text_encoder};
use super::webapi_cssom::{call_css_style_method, call_css_style_sheet_method, call_font_face_set_method, call_inert_event_target_method, init_css_style_sheet_obj};
use super::webapi_dataview::{call_array_buffer_method, call_data_view_method, init_array_buffer, init_data_view};
use super::webapi_doc::{call_dom_implementation_method, call_html_document_method, call_html_script_method};
use super::webapi_dom_nodes::{call_web_node_elem_method, init_audio_obj, init_char_data_comment, init_char_data_text, init_web_kind};
use super::webapi_elem::{call_dom_token_list_method, call_named_node_map_method};
use super::webapi_events::{call_event_method, init_event_obj, init_ui_event_obj};
use super::webapi_fetch::{call_request_method, call_response_method, init_request_obj, init_response_obj};
use super::webapi_geom::{call_dom_rect_method, call_range_method, init_dom_matrix_obj, init_dom_rect_obj, init_range_obj};
use super::webapi_headers_usp::{call_kv_pair_list_method, init_headers_obj, init_usp_obj};
use super::webapi_media::{call_animation_method, call_media_source_method, call_message_channel_method, call_message_port_method, call_source_buffer_method, init_media_source_obj, init_message_channel};
use super::webapi_observers::{call_observer_method, init_observer_kind};
use super::webapi_platform::{call_blob_method, call_dom_parser_method, call_form_data_method, call_xml_serializer_method, init_blob_obj, init_dom_exception_obj, init_event_subclass, init_form_data_obj, init_tagged_obj};
use super::webapi_readable_stream::{call_readable_stream_method, call_rs_controller_method, call_rs_reader_method, init_readable_stream, init_transform_stream};
use super::webapi_streams_intl::{call_file_reader_method, call_font_face_method, call_intl_fmt_method, call_offscreen_canvas_method, call_writable_stream_method, call_writable_writer_method, init_file_reader_obj, init_font_face_obj, init_offscreen_canvas_obj, init_writable_stream};
use super::webapi_timers::{call_date_ms_method, init_date};
use super::webapi_tree_walker::call_tree_walker_method;
use super::webapi_typed_arrays::{call_typed_array_method, init_typed_array};
use super::webapi_url::{call_url_method, init_url_obj};
use super::webapi_weak::{call_weak_map_method, call_weak_ref_method, call_weak_set_method, init_weak_collection, init_weak_ref};
use super::webapi_window::{call_history_method, call_trusted_policy_method, call_trusted_types_method, call_trusted_value_method};
use super::webapi_xhr::{call_xhr_method, init_xhr};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) type WebApiCtorInitFn = fn(&mut RegVm, JsWord, &[JsWord], Option<&mut Document>) -> Result<JsWord, JsTrap>;
pub(super) type WebApiMethodFn = fn(&mut RegVm, JsWord, u32, &str, &[JsWord], Option<&mut Document>) -> Result<JsWord, JsTrap>;

pub(super) struct WebApiCtorDesc {
    pub(super) global_name: &'static str,
    pub(super) internal_tag: &'static str,
    pub(super) parent_global: Option<&'static str>,
    pub(super) hook_name: &'static str,
    pub(super) argc: u8,
    pub(super) check_absent: bool,
    pub(super) subclass_only: bool,
    pub(super) init: Option<WebApiCtorInitFn>,
    pub(super) proto_methods: &'static [&'static str],
}

pub(super) struct WebApiKindDesc {
    pub(super) kind: &'static str,
    pub(super) call: WebApiMethodFn,
}

pub(super) struct GlobalFnDesc {
    pub(super) global_name: &'static str,
    pub(super) hook_name: &'static str,
    pub(super) argc: u8,
}


pub(super) const WEBAPI_CTORS: &[WebApiCtorDesc] = &[
    WebApiCtorDesc { global_name: "EventTarget", internal_tag: CLS_EVENT_TARGET, parent_global: None, hook_name: "\x01ctor_event_target", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "EventTarget")), proto_methods: METHODS_EVENT_TARGET },
    WebApiCtorDesc { global_name: "Node", internal_tag: CLS_NODE, parent_global: Some("EventTarget"), hook_name: "\x01ctor_node", argc: 0, check_absent: false, subclass_only: true, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "Node")), proto_methods: METHODS_NODE },
    WebApiCtorDesc { global_name: "Element", internal_tag: CLS_ELEMENT, parent_global: Some("Node"), hook_name: "\x01ctor_element", argc: 0, check_absent: false, subclass_only: true, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "Element")), proto_methods: METHODS_ELEMENT },
    WebApiCtorDesc { global_name: "HTMLElement", internal_tag: CLS_HTML_ELEMENT, parent_global: Some("Element"), hook_name: "\x01ctor_html_element", argc: 0, check_absent: false, subclass_only: true, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "HTMLElement")), proto_methods: METHODS_HTML_ELEMENT },
    WebApiCtorDesc { global_name: "DocumentFragment", internal_tag: CLS_DOCUMENT_FRAGMENT, parent_global: Some("Node"), hook_name: "\x01ctor_doc_frag", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_web_kind(vm, inst, "DocumentFragment")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ShadowRoot", internal_tag: CLS_SHADOW_ROOT, parent_global: Some("DocumentFragment"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_SHADOW_ROOT },
    WebApiCtorDesc { global_name: "CharacterData", internal_tag: CLS_CHARACTER_DATA, parent_global: Some("Node"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_CHARACTER_DATA },
    WebApiCtorDesc { global_name: "Text", internal_tag: CLS_TEXT, parent_global: Some("CharacterData"), hook_name: "\x01ctor_text", argc: 1, check_absent: false, subclass_only: false, init: Some(init_char_data_text), proto_methods: &[] },
    WebApiCtorDesc { global_name: "Comment", internal_tag: CLS_COMMENT, parent_global: Some("CharacterData"), hook_name: "\x01ctor_comment", argc: 1, check_absent: false, subclass_only: false, init: Some(init_char_data_comment), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CDATASection", internal_tag: CLS_CDATA_SECTION, parent_global: Some("CharacterData"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "ProcessingInstruction", internal_tag: CLS_PROC_INSTR, parent_global: Some("CharacterData"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Attr", internal_tag: CLS_ATTR, parent_global: Some("Node"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "TreeWalker", internal_tag: CLS_TREE_WALKER, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TREE_WALKER },
    WebApiCtorDesc { global_name: "HTMLSlotElement", internal_tag: CLS_HTML_SLOT_EL, parent_global: Some("HTMLElement"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_HTML_SLOT },
    WebApiCtorDesc { global_name: "HTMLTemplateElement", internal_tag: CLS_HTML_TEMPLATE_EL, parent_global: Some("HTMLElement"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Document", internal_tag: CLS_DOCUMENT, parent_global: Some("Node"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_DOCUMENT },
    WebApiCtorDesc { global_name: "HTMLDocument", internal_tag: CLS_HTML_DOCUMENT, parent_global: Some("Document"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Window", internal_tag: CLS_WINDOW, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_WINDOW },
    WebApiCtorDesc { global_name: "CustomElementRegistry", internal_tag: CLS_CUSTOM_ELEMENT_REGISTRY, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_CUSTOM_ELEM_REG },
    WebApiCtorDesc { global_name: "customElements", internal_tag: CLS_CUSTOM_ELEMENTS, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Headers", internal_tag: CLS_HEADERS, parent_global: None, hook_name: "\x01ctor_headers", argc: 1, check_absent: false, subclass_only: false, init: Some(init_headers_obj), proto_methods: METHODS_HEADERS },
    WebApiCtorDesc { global_name: "DOMTokenList", internal_tag: CLS_DOM_TOKEN_LIST, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_DOM_TOKEN_LIST },
    WebApiCtorDesc { global_name: "NamedNodeMap", internal_tag: CLS_NAMED_NODE_MAP, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_NAMED_NODE_MAP },
    WebApiCtorDesc { global_name: "MediaQueryList", internal_tag: CLS_MEDIA_QUERY_LIST, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "localStorage", internal_tag: CLS_LOCAL_STORAGE, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "sessionStorage", internal_tag: CLS_SESSION_STORAGE, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Storage", internal_tag: CLS_STORAGE, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_STORAGE },
    WebApiCtorDesc { global_name: "HTMLMediaElement", internal_tag: CLS_HTML_MEDIA_ELEMENT, parent_global: Some("HTMLElement"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_HTML_MEDIA },
    WebApiCtorDesc { global_name: "HTMLAudioElement", internal_tag: "\x01HTMLAudioElement", parent_global: Some("HTMLMediaElement"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Audio", internal_tag: "\x01Audio", parent_global: Some("HTMLAudioElement"), hook_name: "\x01ctor_audio", argc: 1, check_absent: true, subclass_only: false, init: Some(init_audio_obj), proto_methods: METHODS_HTML_MEDIA },
    WebApiCtorDesc { global_name: "performance", internal_tag: CLS_PERFORMANCE, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: METHODS_PERF },
    WebApiCtorDesc { global_name: "URL", internal_tag: CLS_URL, parent_global: None, hook_name: "\x01ctor_url", argc: 2, check_absent: false, subclass_only: false, init: Some(|vm, inst, args, doc| init_url_obj(vm, inst, args, doc)), proto_methods: METHODS_URL },
    WebApiCtorDesc { global_name: "URLSearchParams", internal_tag: CLS_URL_SEARCH_PARAMS, parent_global: None, hook_name: "\x01ctor_usp", argc: 1, check_absent: false, subclass_only: false, init: Some(|vm, inst, args, _| init_usp_obj(vm, inst, args.first().copied(), None)), proto_methods: METHODS_USP },
    WebApiCtorDesc { global_name: "AbortController", internal_tag: CLS_ABORT_CONTROLLER, parent_global: None, hook_name: "\x01ctor_abort_ctrl", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_abort_ctrl(vm, inst)), proto_methods: METHODS_ABORT_CTRL },
    WebApiCtorDesc { global_name: "AbortSignal", internal_tag: CLS_ABORT_SIGNAL, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: false, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "NodeFilter", internal_tag: CLS_NODE_FILTER, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "TextEncoder", internal_tag: CLS_TEXT_ENCODER, parent_global: None, hook_name: "\x01ctor_text_enc", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_text_encoder(vm, inst)), proto_methods: METHODS_TEXT_ENC },
    WebApiCtorDesc { global_name: "TextDecoder", internal_tag: CLS_TEXT_DECODER, parent_global: None, hook_name: "\x01ctor_text_dec", argc: 2, check_absent: false, subclass_only: false, init: Some(|vm, inst, args, _| init_text_decoder(vm, inst, args)), proto_methods: METHODS_TEXT_DEC },
    WebApiCtorDesc { global_name: "TextEncoderStream", internal_tag: CLS_TEXT_ENC_STREAM, parent_global: None, hook_name: "\x01ctor_text_enc_stream", argc: 0, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "TextDecoderStream", internal_tag: CLS_TEXT_DEC_STREAM, parent_global: None, hook_name: "\x01ctor_text_dec_stream", argc: 2, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "XMLHttpRequest", internal_tag: CLS_XHR, parent_global: Some("EventTarget"), hook_name: "\x01ctor_xhr", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, inst, _, _| init_xhr(vm, inst)), proto_methods: METHODS_XHR },
    WebApiCtorDesc { global_name: "Date", internal_tag: CLS_DATE, parent_global: None, hook_name: "\x01ctor_date", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_date(vm, inst, args)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "Event", internal_tag: CLS_EVENT, parent_global: None, hook_name: "\x01ctor_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_event_obj(vm, inst, args, false)), proto_methods: &["preventDefault", "stopPropagation", "stopImmediatePropagation", "composedPath", "initEvent"] },
    WebApiCtorDesc { global_name: "CustomEvent", internal_tag: CLS_CUSTOM_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_custom_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_event_obj(vm, inst, args, true)), proto_methods: &["initCustomEvent"] },
    WebApiCtorDesc { global_name: "UIEvent", internal_tag: CLS_UI_EVENT, parent_global: Some("Event"), hook_name: "\x01ctor_ui_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_ui_event_obj(vm, inst, args, "UIEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "MouseEvent", internal_tag: CLS_MOUSE_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_mouse_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_ui_event_obj(vm, inst, args, "MouseEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "KeyboardEvent", internal_tag: CLS_KEYBOARD_EVENT, parent_global: Some("UIEvent"), hook_name: "\x01ctor_keyboard_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_ui_event_obj(vm, inst, args, "KeyboardEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ReadableStream", internal_tag: CLS_READABLE_STREAM, parent_global: None, hook_name: "\x01ctor_readable_stream", argc: 2, check_absent: true, subclass_only: false, init: Some(init_readable_stream), proto_methods: METHODS_READABLE_STREAM },
    WebApiCtorDesc { global_name: "ReadableStreamDefaultController", internal_tag: CLS_RS_CONTROLLER, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_RS_CTRL },
    WebApiCtorDesc { global_name: "ReadableStreamDefaultReader", internal_tag: CLS_RS_READER, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_RS_READER },
    WebApiCtorDesc { global_name: "FontFaceSet", internal_tag: CLS_FONT_FACE_SET, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_FONT_FACE_SET },
    WebApiCtorDesc { global_name: "ResizeObserver", internal_tag: CLS_RESIZE_OBSERVER, parent_global: None, hook_name: "\x01ctor_resize_observer", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "ResizeObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "MutationObserver", internal_tag: CLS_MUTATION_OBSERVER, parent_global: None, hook_name: "\x01ctor_mutation_observer", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "MutationObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "IntersectionObserver", internal_tag: CLS_INTERSECTION_OBSERVER, parent_global: None, hook_name: "\x01ctor_intersection_observer", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, d| init_observer_kind(vm, i, a, d, "IntersectionObserver")), proto_methods: METHODS_OBSERVER },
    WebApiCtorDesc { global_name: "DOMStringMap", internal_tag: CLS_DOM_STRING_MAP, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "CSSStyleDeclaration", internal_tag: CLS_CSS_STYLE_DECL, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_CSS_STYLE },
    WebApiCtorDesc { global_name: "HTMLScriptElement", internal_tag: CLS_HTML_SCRIPT_EL, parent_global: Some("HTMLElement"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "ArrayBuffer", internal_tag: CLS_ARRAY_BUFFER, parent_global: None, hook_name: "\x01ctor_array_buffer", argc: 1, check_absent: true, subclass_only: false, init: Some(init_array_buffer), proto_methods: METHODS_ARRAY_BUF },
    WebApiCtorDesc { global_name: "Float32Array", internal_tag: CLS_F32_ARR, parent_global: None, hook_name: "\x01ctor_ta_f32", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Float32Array", 4)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Float64Array", internal_tag: CLS_F64_ARR, parent_global: None, hook_name: "\x01ctor_ta_f64", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Float64Array", 8)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Int32Array", internal_tag: CLS_I32_ARR, parent_global: None, hook_name: "\x01ctor_ta_i32", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Int32Array", 4)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Uint32Array", internal_tag: CLS_U32_ARR, parent_global: None, hook_name: "\x01ctor_ta_u32", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Uint32Array", 4)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Int16Array", internal_tag: CLS_I16_ARR, parent_global: None, hook_name: "\x01ctor_ta_i16", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Int16Array", 2)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Uint16Array", internal_tag: CLS_U16_ARR, parent_global: None, hook_name: "\x01ctor_ta_u16", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Uint16Array", 2)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Int8Array", internal_tag: CLS_I8_ARR, parent_global: None, hook_name: "\x01ctor_ta_i8", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Int8Array", 1)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "Uint8ClampedArray", internal_tag: CLS_U8C_ARR, parent_global: None, hook_name: "\x01ctor_ta_u8c", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_typed_array(vm, i, a, "Uint8ClampedArray", 1)), proto_methods: METHODS_TYPED_ARR },
    WebApiCtorDesc { global_name: "WeakMap", internal_tag: CLS_WEAK_MAP, parent_global: None, hook_name: "\x01ctor_weak_map", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_weak_collection(vm, i, a, true)), proto_methods: METHODS_WEAK_MAP },
    WebApiCtorDesc { global_name: "WeakRef", internal_tag: CLS_WEAK_REF, parent_global: None, hook_name: "\x01ctor_weak_ref", argc: 1, check_absent: true, subclass_only: false, init: Some(init_weak_ref), proto_methods: METHODS_WEAK_REF },
    WebApiCtorDesc { global_name: "WeakSet", internal_tag: CLS_WEAK_SET, parent_global: None, hook_name: "\x01ctor_weak_set", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_weak_collection(vm, i, a, false)), proto_methods: METHODS_WEAK_SET },
    WebApiCtorDesc { global_name: "WebSocket", internal_tag: CLS_WEBSOCKET, parent_global: Some("EventTarget"), hook_name: "\x01ctor_websocket", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, inst, args, _| init_websocket_obj(vm, inst, args)), proto_methods: METHODS_WEBSOCKET },
    WebApiCtorDesc { global_name: "Response", internal_tag: CLS_RESPONSE, parent_global: None, hook_name: "\x01ctor_response", argc: 2, check_absent: true, subclass_only: false, init: Some(init_response_obj), proto_methods: METHODS_RESPONSE },
    WebApiCtorDesc { global_name: "Request", internal_tag: CLS_REQUEST, parent_global: None, hook_name: "\x01ctor_request", argc: 2, check_absent: true, subclass_only: false, init: Some(init_request_obj), proto_methods: METHODS_REQUEST },
    WebApiCtorDesc { global_name: "MediaSource", internal_tag: CLS_MEDIA_SOURCE, parent_global: Some("EventTarget"), hook_name: "\x01ctor_media_source", argc: 0, check_absent: true, subclass_only: false, init: Some(init_media_source_obj), proto_methods: METHODS_MEDIA_SOURCE },
    WebApiCtorDesc { global_name: "SourceBuffer", internal_tag: CLS_SOURCE_BUFFER, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_SOURCE_BUFFER },
    WebApiCtorDesc { global_name: "CSSStyleSheet", internal_tag: CLS_CSS_STYLE_SHEET, parent_global: None, hook_name: "\x01ctor_css_style_sheet", argc: 1, check_absent: true, subclass_only: false, init: Some(init_css_style_sheet_obj), proto_methods: METHODS_CSS_STYLE_SHEET },
    WebApiCtorDesc { global_name: "History", internal_tag: CLS_HISTORY, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_HISTORY },
    WebApiCtorDesc { global_name: "TrustedTypePolicyFactory", internal_tag: CLS_TRUSTED_TYPES, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_TYPES },
    WebApiCtorDesc { global_name: "TrustedTypePolicy", internal_tag: CLS_TRUSTED_POLICY, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_POLICY },
    WebApiCtorDesc { global_name: "TrustedHTML", internal_tag: CLS_TRUSTED_HTML, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_VALUE },
    WebApiCtorDesc { global_name: "TrustedScript", internal_tag: CLS_TRUSTED_SCRIPT, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_VALUE },
    WebApiCtorDesc { global_name: "TrustedScriptURL", internal_tag: CLS_TRUSTED_SCRIPT_URL, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_TRUSTED_VALUE },
    WebApiCtorDesc { global_name: "MessageChannel", internal_tag: CLS_MESSAGE_CHANNEL, parent_global: None, hook_name: "\x01ctor_message_channel", argc: 0, check_absent: true, subclass_only: false, init: Some(|vm, inst, _, _| init_message_channel(vm, inst)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "MessagePort", internal_tag: CLS_MESSAGE_PORT, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_MESSAGE_PORT },
    WebApiCtorDesc { global_name: "Animation", internal_tag: CLS_ANIMATION, parent_global: Some("EventTarget"), hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: METHODS_ANIMATION },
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
    WebApiCtorDesc { global_name: "PerformanceEntry", internal_tag: CLS_PERF_ENTRY, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "WritableStream", internal_tag: CLS_WRITABLE_STREAM, parent_global: None, hook_name: "\x01ctor_writable_stream", argc: 2, check_absent: true, subclass_only: false, init: Some(init_writable_stream), proto_methods: METHODS_WRITABLE_STREAM },
    WebApiCtorDesc { global_name: "TransformStream", internal_tag: CLS_TRANSFORM_STREAM, parent_global: None, hook_name: "\x01ctor_transform_stream", argc: 3, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CompressionStream", internal_tag: CLS_COMPRESSION_STREAM, parent_global: None, hook_name: "\x01ctor_compression_stream", argc: 1, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DecompressionStream", internal_tag: CLS_DECOMPRESSION_STREAM, parent_global: None, hook_name: "\x01ctor_decompression_stream", argc: 1, check_absent: true, subclass_only: false, init: Some(init_transform_stream), proto_methods: &[] },
    WebApiCtorDesc { global_name: "FileReader", internal_tag: CLS_FILE_READER, parent_global: Some("EventTarget"), hook_name: "\x01ctor_file_reader", argc: 0, check_absent: true, subclass_only: false, init: Some(init_file_reader_obj), proto_methods: METHODS_FILE_READER },
    WebApiCtorDesc { global_name: "OffscreenCanvas", internal_tag: CLS_OFFSCREEN_CANVAS, parent_global: Some("EventTarget"), hook_name: "\x01ctor_offscreen_canvas", argc: 2, check_absent: true, subclass_only: false, init: Some(init_offscreen_canvas_obj), proto_methods: METHODS_OFFSCREEN_CANVAS },
    WebApiCtorDesc { global_name: "FontFace", internal_tag: CLS_FONT_FACE, parent_global: None, hook_name: "\x01ctor_font_face", argc: 3, check_absent: true, subclass_only: false, init: Some(init_font_face_obj), proto_methods: METHODS_FONT_FACE },
    WebApiCtorDesc { global_name: "CSS", internal_tag: CLS_CSS, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
    WebApiCtorDesc { global_name: "Intl", internal_tag: CLS_INTL, parent_global: None, hook_name: HOOK_ILLEGAL_CTOR, argc: 0, check_absent: true, subclass_only: false, init: None, proto_methods: &[] },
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
    WebApiKindDesc { kind: "AbortSignal", call: |vm, _r, oid, n, a, _d| call_abort_signal_method(vm, oid, n, a) },
    WebApiKindDesc { kind: "TextEncoder", call: |vm, _r, _o, n, a, _d| call_text_encoder_method(vm, n, a) },
    WebApiKindDesc { kind: "TextDecoder", call: |vm, _r, oid, n, a, _d| call_text_decoder_method(vm, oid, n, a) },
    WebApiKindDesc { kind: "XMLHttpRequest", call: |vm, recv, oid, n, a, d| call_xhr_method(vm, recv, oid, n, a, d) },
    WebApiKindDesc { kind: "Date", call: call_date_ms_method },
    WebApiKindDesc { kind: "DOMTokenList", call: |vm, r, oid, n, a, d| call_dom_token_list_method(vm, r, oid, n, a, d) },
    WebApiKindDesc { kind: "NamedNodeMap", call: call_named_node_map_method },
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
    WebApiKindDesc { kind: "HTMLAudioElement", call: call_web_node_elem_method },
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

