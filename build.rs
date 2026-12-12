fn main() {
    println!("cargo:rerun-if-changed=assets/phoenixgram.rc");
    println!("cargo:rerun-if-changed=assets/phoenixgram.ico");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/phoenixgram.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("could not embed the Phoenixgram icon");
    }
}
