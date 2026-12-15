//! The WebAssembly surface refuses a request that is too large instead of aborting (0.2.2).
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use btx_swap_core_js::{call, clear, input, output, run, MAX_INPUT};

#[test]
fn too_large_is_refused_and_the_module_stays_usable() {
    let max = u32::try_from(MAX_INPUT).unwrap();
    assert_eq!(input(u32::MAX), 0);
    assert_eq!(input(max + 1), 0);
    assert_eq!(input(0xfff0_0000), 0);
    clear();
    assert_ne!(input(max), 0, "the limit itself is allowed");
    clear();
    // a normal round trip after the refusals (the buffers are not readable natively without unsafe,
    // so only the lengths are checked; the bytes are the same code path as `call`)
    assert_ne!(input(2), 0);
    assert_eq!(run(2), u32::try_from(call("\0\0").len()).unwrap());
    assert_ne!(output(), 0);
    clear();
    assert_eq!(
        call(r#"{"cmd":"version"}"#),
        r#"{"core":"btx-swap-core","protocol":2}"#
    );
    assert_eq!(
        call(r#"{"cmd":"version","cmd":"version"}"#),
        r#"{"error":"JS_INPUT"}"#
    );
}
