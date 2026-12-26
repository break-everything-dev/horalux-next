//! On Windows, give the program its icon, version and description (Explorer,
//! the Task Manager and Settings > Apps > Startup show them). Nothing happens
//! on other systems.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=../../dist/windows/horalux.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../dist/windows/horalux.ico")
            .set("ProductName", "Horalux")
            .set("FileDescription", "Horalux on-screen clock")
            .set("LegalCopyright", "MIT licence, Horalux contributors");
        if let Err(e) = res.compile() {
            println!("cargo::warning=no icon and version information: {e}");
        }
    }
}
