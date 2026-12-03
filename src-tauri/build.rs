fn main() {
    tauri_build::build();

    // Windows GNU debug 下 tauri-plugin-dialog 依赖 ComCtl32 v6 (TaskDialogIndirect),
    // `--lib` 单元测试不会自动链接含 ComCtl32 清单的资源对象; 仅非 release 补充链入以避免打包重复资源警告。
    #[cfg(windows)]
    if std::env::var("PROFILE").as_deref() != Ok("release") {
        if let Ok(out_dir) = std::env::var("OUT_DIR") {
            let gnu_res = std::path::Path::new(&out_dir).join("libresource.a");
            if gnu_res.exists() {
                println!("cargo:rustc-link-arg=-Wl,--whole-archive");
                println!("cargo:rustc-link-arg={}", gnu_res.display());
                println!("cargo:rustc-link-arg=-Wl,--no-whole-archive");
            }
        }
    }
}
