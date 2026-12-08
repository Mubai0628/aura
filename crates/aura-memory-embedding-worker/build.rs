fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    // The process must reach the CRT verifier before importing any of the release DLLs.
    for argument in [
        "/NODEFAULTLIB:msvcrt.lib",
        "/NODEFAULTLIB:vcruntime.lib",
        "/NODEFAULTLIB:ucrt.lib",
        "/DEFAULTLIB:libcmt.lib",
        "/DEFAULTLIB:libvcruntime.lib",
        "/DEFAULTLIB:libucrt.lib",
    ] {
        println!("cargo:rustc-link-arg-bin=aura-memory-embedding-worker={argument}");
    }
}
