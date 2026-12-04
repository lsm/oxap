fn main() {
    autocfg::rerun_path("build.rs");
    autocfg::emit_possibility("oxap_grant_channel");
    let backend = "
        pub use std::os::unix::net::{UnixListener, UnixStream};
        pub use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    ";
    if autocfg::new().probe_raw(backend).is_ok() {
        autocfg::emit("oxap_grant_channel");
    }
}
