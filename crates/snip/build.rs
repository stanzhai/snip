//! Windows: the icon of the `.exe` itself (Explorer, the taskbar's pinned entry).
//! `Options::icon` only sets the icon of an open window; the file's own icon lives in its
//! resources, so an `.rc` naming `assets/icon.ico` is compiled in when the target is Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/icon.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
