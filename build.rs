fn main() {
    slint_build::compile("ui/app.slint").expect("Slint compile failed");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "Ollama 控制面板");
        res.set("FileDescription", "Ollama Control Panel");
        res.set("CompanyName", "Ollama Control Panel");
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        res.set("FileVersion", env!("CARGO_PKG_VERSION"));
        if let Err(e) = res.compile() {
            println!("cargo:warning=Windows resource compile failed: {e}");
        }
    }
}