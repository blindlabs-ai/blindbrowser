//! Shared VM, compiler, and garbage-collector internal sentinels, bitmasks,
//! PRNG constants, and bounded execution limits.

pub const SENTINEL_BYTE: u8 = 0x01;
pub const SENTINEL_CHAR: char = '\x01';
pub const SENTINEL_PROTO: &str = "\x01proto";
pub const SENTINEL_THIS: &str = "\x01this";

pub const PREFIX_PRIV: &str = "\x01priv:";
pub const PREFIX_PRIV_FMT: &str = "\x01p";
pub const PREFIX_GET: &str = "\x01get:";
pub const PREFIX_SET: &str = "\x01set:";
pub const PREFIX_VAR0: &str = "\x01var0:";
pub const PREFIX_VAR1: &str = "\x01var1:";
pub const PREFIX_PROP: &str = "\x01prop:";
pub const PREFIX_NFE: &str = "\x01nfe_";
pub const PREFIX_CE_REG: &str = "\x01ce_reg:";
pub const PREFIX_WIN: &str = "\x01win_";
pub const PREFIX_EXPR_TMP: &str = "\x01e";
pub const PREFIX_SPILL_TMP: &str = "\x01t";
pub const PREFIX_VAR_SPILL: &str = "\x01v";
pub const PREFIX_HTML: &str = "\x01HTML";
pub const PREFIX_SYM: &str = "@@sym:";
pub const PREFIX_SYM_FOR: &str = "@@sym_for:";

pub const KEY_CLASS_FIELDS: &str = "\x01__fields__";
pub const KEY_ITER_DONE: &str = "\x01iter_done";
pub const KEY_ITER_IDX: &str = "\x01iter_idx";
pub const KEY_ITER_ITEMS: &str = "\x01iter_items";
pub const KEY_PRIM_VAL: &str = "\x01prim_val";
pub const KEY_WEAK_MAP_ID: &str = "\x01wm_id";
pub const KEY_WEAK_SET_ID: &str = "\x01ws_id";
pub const KEY_WEAK_REF_TARGET: &str = "\x01wr_target";

pub const HOOK_ILLEGAL_CTOR: &str = "\x01illegal_ctor";
pub const KEY_CANCEL_RAF: &str = "\x01cancel_raf";
pub const KEY_RIC: &str = "\x01ric";
pub const KEY_SET_INTERVAL: &str = "\x01set_interval";
pub const KEY_KIND: &str = "\x01kind";
pub const KEY_TA_ARR: &str = "\x01ta_arr";
pub const KEY_TA_KIND: &str = "\x01ta_kind";
pub const KEY_TA_OFFSET: &str = "\x01ta_offset";
pub const KEY_TA_LEN: &str = "\x01ta_len";
pub const KEY_WS_SINK: &str = "\x01ws_sink";
pub const KEY_PRNG_STATE: &str = "\x01prng_state";
pub const KEY_STEALTH_MODE: &str = "\x01stealth_mode";
pub const KEY_EV_IMM_STOP: &str = "\x01ev_imm_stop";
pub const KEY_COOKIE_ORIGIN_MAP: &str = "\x01cookie_origin_map";
pub const KEY_LOCAL_ORIGIN_MAP: &str = "\x01local_origin_map";
pub const KEY_SESSION_ORIGIN_MAP: &str = "\x01session_origin_map";
pub const KEY_WEBAPIS_INSTALLED: &str = "\x01webapis_installed";
pub const KEY_ASYNC_FETCH_FLAG: &str = "\x01async_fetch";
pub const KEY_COOP_LOOP_FLAG: &str = "\x01coop_event_loop";

pub const CLS_ELEMENT: &str = "\x01Element";
pub const CLS_NODE: &str = "\x01Node";
pub const CLS_WEBSOCKET: &str = "\x01WebSocket";

pub const HOOK_RAF: &str = "\x01raf";
pub const HOOK_ATOB: &str = "\x01atob";
pub const HOOK_BTOA: &str = "\x01btoa";
pub const HOOK_DECODE_URI: &str = "\x01decode_uri";
pub const HOOK_ENCODE_URI: &str = "\x01encode_uri";
pub const HOOK_MATCH_MEDIA: &str = "\x01match_media";
pub const HOOK_GET_COMPUTED_STYLE: &str = "\x01get_computed_style";
pub const HOOK_MC_DELIVER: &str = "\x01mc_deliver";
pub const HOOK_ANIM_FINISH_CB: &str = "\x01anim_finish_cb";

pub const SLOT_LEN_MASK: u32 = 0x3FFF_FFFF;
pub const SLOT_HIGH_BIT: u32 = 0x8000_0000;
pub const SLOT_TAG_MASK: u32 = 0xC000_0000;
pub const SLOT_TAG_ARR: u32 = 0x5000_0000;
pub const SLOT_TAG_SET: u32 = 0xD000_0000;
pub const SLOT_TAG_MAP: u32 = 0xE000_0000;
pub const SLOT_TAG_U8A: u32 = 0xF000_0000;
pub const U31_MAX: u32 = 0x7FFF_FFFF;
pub const U16_MASK: u32 = 0xFFFF;
pub const PROM_ID_TAG_LIMIT: u32 = 0x1000_0000;

pub const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
pub const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
pub const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;
pub const STR_HASH_SEED: u64 = 0x5354_5231_9E37_79B9;
pub const BIGINT_HASH_SEED: u64 = 0x4249_4749_9E37_79B9;

pub const MAX_PROXY_DEPTH: usize = 16;
pub const MAX_DOM_NODES: usize = 65_536;
pub const MAX_DOM_DEPTH: usize = 64;
pub const MAX_MICROTASK_DRAIN: usize = 1_024;
pub const MAX_DATA_JS_BYTES: usize = 1_048_576;
pub const MAX_DYNAMIC_SCRIPT_CHUNKS: usize = 64;

pub const REGEX_MAX_STEPS: usize = 50_000;
pub const REGEX_MAX_OPS: usize = 4_096;
pub const REGEX_MAX_DEPTH: usize = 64;
pub const REGEX_MAX_UNROLL: usize = 64;
