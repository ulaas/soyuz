//! The media tools without the FFmpeg libraries. A runtime is loaded once and stays for the
//! whole process, so this has a test binary of its own: beside the tests of `media.rs`, one
//! of them could load it at any moment. Keep tests that load the runtime out of this file.

use serde_json::json;
use soyuz_ai::tools::{CallContext, FsToolHost, MediaAccess, Risk, Scope, dispatch};
use soyuz_core::config::AiPrivacy;
use soyuz_media::{Runtime, fixtures};

#[test]
fn without_runtime_the_error_is_readable() {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.avi");
    let frames = vec![fixtures::jpeg_solid(32, 24, [200, 40, 40]); 10];
    std::fs::write(&clip, fixtures::avi(32, 24, 5, fixtures::AviCodec::Mjpeg, &frames)).unwrap();
    let host =
        FsToolHost::new(Scope::new(vec![dir.path().to_path_buf()], &[], false)).with_media(MediaAccess::default());
    let ctx = CallContext::new("test", Risk::Write, AiPrivacy::MetadataOnly);
    for (tool, args) in
        [("media_info", json!({"path": clip})), ("media_convert", json!({"path": clip, "preset": "mkv-copy"}))]
    {
        let Err(e) = dispatch(&host, tool, args, &ctx) else { panic!("{tool}: expected an error") };
        assert!(e.to_string().contains("FFmpeg libraries not loaded"), "{tool}: {e}");
    }
    assert!(Runtime::loaded().is_none());
}
