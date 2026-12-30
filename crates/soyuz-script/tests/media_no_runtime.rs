//! The media functions without the FFmpeg libraries. A runtime is loaded once and stays for
//! the whole process, so this has a test binary of its own (like `soyuz-ai`'s): keep tests
//! that load the runtime out of this file.

use soyuz_script::{ActionCtx, Limits, ScriptSet};

#[test]
fn media_functions_need_the_libraries() {
    let src = r#"
        register_action(#{ title: "info", run: |c| media_info(c.focused) });
        register_action(#{ title: "conv", run: |c| convert(c.focused, "mkv-copy") });
    "#;
    let s = ScriptSet::from_sources(&[("t.rhai", src)], Limits::default());
    let dir = std::env::temp_dir();
    let clip = dir.join("clip.avi");
    let c = ActionCtx { dir: Some(dir), focused: Some(clip.clone()), selected: vec![clip], other_dir: None };
    for action in ["t/info", "t/conv"] {
        let e = s.run_action(action, &c).unwrap_err();
        assert!(e.message.contains("FFmpeg libraries not loaded"), "{action}: {}", e.message);
    }
    assert!(soyuz_media::Runtime::loaded().is_none());
}
