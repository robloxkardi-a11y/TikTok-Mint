use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/mint-browser.ico");
    println!("cargo:rerun-if-env-changed=RC");

    // Linux Codespaces can still run the Rust checks. The Windows icon resource
    // is embedded only when Cargo targets Windows.
    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is missing"),
    );
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is missing"));
    let icon_path = manifest_dir.join("assets").join("mint-browser.ico");
    if !icon_path.is_file() {
        panic!("MINT app icon is missing: {}", icon_path.display());
    }

    let rc_path = out_dir.join("mint-browser-icon.rc");
    let resource_path = out_dir.join("mint-browser-icon.res");
    // The resource script runs with the project root as its working directory.
    // A relative path also avoids code-page issues in non-ASCII Windows paths.
    let rc_source = "IDI_APP_ICON ICON \"assets/mint-browser.ico\"\n";
    fs::write(&rc_path, rc_source).expect("failed to write Windows resource script");

    let resource_compiler = env::var_os("RC").unwrap_or_else(|| "rc.exe".into());
    let status = Command::new(&resource_compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource_path)
        .arg(&rc_path)
        .current_dir(&manifest_dir)
        .status()
        .unwrap_or_else(|error| {
            panic!(
                "failed to run {}. Install the Windows SDK and ensure rc.exe is on PATH: {error}",
                resource_compiler.to_string_lossy()
            )
        });

    if !status.success() {
        panic!("Windows Resource Compiler failed with status {status}");
    }

    // MSVC link.exe accepts .res files as link inputs; rustc forwards this
    // argument to the final MINT Browser executable.
    println!("cargo:rustc-link-arg={}", resource_path.display());
}
