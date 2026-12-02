use crate::constants::vm_sentinels::KEY_CLASS_FIELDS;
use crate::nanbox::JsWord;

pub(super) const FIELDS_INIT_KEY: &str = KEY_CLASS_FIELDS;

pub(crate) enum ClassStaticLookup {
    Prop(JsWord),
    Method(u32),
}
