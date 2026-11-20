fn main() {
    // Embed the Windows manifest (common controls v6, DPI awareness) into the exe.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/siftshot.rc");
        println!("cargo:rerun-if-changed=assets/siftshot.exe.manifest");
        embed_resource::compile("assets/siftshot.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
