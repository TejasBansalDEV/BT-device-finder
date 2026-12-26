//! Puts the icon and version details into the Windows .exe.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "BT Finder")
            .set("FileDescription", "BT Finder")
            .compile()
            .expect("could not embed the icon");
    }
}
