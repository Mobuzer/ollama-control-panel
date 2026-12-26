fn main() {
    // 面板自更新渠道：编译时写死本项目的 GitHub 仓库，不用再手动配环境变量
    println!("cargo:rustc-env=PANEL_UPDATE_REPO=Mobuzer/ollama-control-panel");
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