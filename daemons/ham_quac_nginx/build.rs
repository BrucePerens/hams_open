//! Link the module so it stays loaded.

fn main() {
    // nginx unloads modules while a worker exits; the QUAC thread is still running this code then
    println!("cargo:rustc-cdylib-link-arg=-Wl,-z,nodelete");
    println!("cargo:rerun-if-changed=build.rs");
}
