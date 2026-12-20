//! 64-bit NaN-boxed register VM, GC, inline caches, and JS/host intrinsics.

pub mod nanbox;
pub(crate) mod nanbox_shape;
pub mod reg_bytecode;
pub(crate) mod reg_gc;
pub mod reg_intrinsics;
pub(crate) mod reg_intrinsics_std;
pub(crate) mod reg_intrinsics_val;
pub(crate) mod reg_json;
pub(crate) mod reg_mop;
pub(crate) mod reg_mop_cap;
pub(crate) mod reg_mop_ssot;
pub mod reg_vm;
pub(crate) mod reg_vm_call;
pub(crate) mod reg_vm_ic;
pub(crate) mod reg_vm_ops;
pub mod use_counter;
