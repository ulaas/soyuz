//! `soyuz-elevate-test-helper`: the elevated helper with test-mode checks (no elevation,
//! no image check), for `tests/helper.rs`. Not part of any release.

fn main() {
    std::process::exit(soyuz_elevate::helper_main_test().unwrap_or(2));
}
