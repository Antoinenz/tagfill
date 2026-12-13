fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // Windows: embed the icon in the .exe (Explorer, taskbar, Alt+Tab).
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Tagfill");
        res.set("FileDescription", "Tagfill");
        res.set("LegalCopyright", "© 2026 Antoine Rossi");
        res.compile().expect("Windows resources");
    }
}
