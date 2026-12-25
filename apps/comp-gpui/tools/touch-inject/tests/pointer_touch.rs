//! Runs the vendored `WM_POINTER` touch tracking tests on every platform: the crate it lives in
//! only builds for Windows.

#[path = "../../../vendor/gpui-pre-windows/src/pointer_touch.rs"]
mod pointer_touch;
