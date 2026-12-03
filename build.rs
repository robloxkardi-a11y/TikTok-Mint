fn main() {
    #[cfg(windows)]
    {
        // Раньше здесь был зашит assets/mint.ico — отдельный файл, который не
        // совпадал с иконкой, используемой инсталлятором Inno Setup и проверкой
        // CI (assets/mint-browser.ico). Из-за этого в итоговом MINTBrowser.exe
        // была одна иконка, а на ярлыках и в самом установщике — другая.
        if std::path::Path::new("assets/mint-browser.ico").is_file() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("assets/mint-browser.ico");
            res.set("ProductName", "MINT Browser");
            res.set("FileDescription", "MINT Browser Launcher");
            if let Err(e) = res.compile() {
                println!("cargo:warning=Не удалось встроить ресурсы Windows: {}", e);
            }
        }
    }
}
