//! Bundles the agent (when SHOPIMAGER_AGENT_EXE points at it; see scripts\build-release.ps1) and embeds the
//! app icon and version information.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(shopimager_agent)");
    println!("cargo:rerun-if-env-changed=SHOPIMAGER_AGENT_EXE");
    println!("cargo:rerun-if-changed=assets/shopimager.ico");
    if let Ok(path) = std::env::var("SHOPIMAGER_AGENT_EXE") {
        if std::path::Path::new(&path).is_file() {
            println!("cargo:rerun-if-changed={path}");
            println!("cargo:rustc-env=SHOPIMAGER_AGENT_EXE={path}");
            println!("cargo:rustc-cfg=shopimager_agent");
        } else {
            println!("cargo:warning=SHOPIMAGER_AGENT_EXE={path} doesn't exist; the agent won't be bundled");
        }
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/shopimager.ico")
            .set("ProductName", "ShopImager")
            .set("FileDescription", "ShopImager: Windows install station")
            .set("LegalCopyright", "MIT license");
        resource.compile().expect("couldn't embed the icon");
    }
}