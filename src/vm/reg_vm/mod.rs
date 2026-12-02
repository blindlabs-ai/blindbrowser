//! 64-bit NaN-boxed W^X register VM with flat r0..r255 stack frames,
//! V8-style Hidden-Class Inline Caches, and numeric loop superinstructions.

mod async_gen;
mod cold_trace;
mod frame_exec;
mod frame_ic;
mod init_env;
#[cfg(test)]
mod tests;
mod types;

#[cfg(test)]
pub(crate) use tests::eval_ts_str;
pub(crate) use types::{
    is_catchable, parse_bigint, PendingFramePush, PromCombKind, PromCombinator, COLL_TOMB,
};
pub use types::{
    BuiltInProtoKind, FetchFn, FetchHook, FuelExhaustTrace, GenExecMode, GenState, Microtask,
    NativeFn, OpenHashIndex, PromHandler, RegClosure, RegEventBinding, RegPromise, RegVm,
    SuspendedAsyncFrame, TimerEntry, VmProbe,
};
