// tauri-plugin-dialog 依赖 ComCtl32 v6（TaskDialogIndirect），Windows 产物必须带这份清单。
const APP_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
    #[cfg(windows)]
    {
        // tauri-build 默认把清单和版本信息、图标打进同一份资源（libresource.a），
        // 并且只链给二进制（rustc-link-arg-bins）。lib 的单元测试拿不到这份资源，
        // 缺清单会在启动时报 STATUS_ENTRYPOINT_NOT_FOUND；而若再把同一份资源链给所有
        // 产物（rustc-link-arg），二进制会链入两份，ld 报 "multiple non-default
        // manifests" 与 "duplicate leaf"。Cargo 没有只针对 lib 单元测试的链接参数，
        // 无法把两者分开。
        //
        // 所以这里让 tauri-build 的资源只含版本信息与图标，清单单独编一份资源，
        // 链给所有产物：每个可执行文件恰好一份清单，二进制也不再重复。
        let attributes = tauri_build::Attributes::new()
            .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        tauri_build::try_build(attributes).expect("failed to run tauri-build");

        let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR is not set");
        let out_dir = std::path::Path::new(&out_dir);

        let manifest = out_dir.join("app-manifest.xml");
        std::fs::write(&manifest, APP_MANIFEST).expect("failed to write the application manifest");

        // rc 字符串里反斜杠是转义符，路径统一写成正斜杠。
        let rc = out_dir.join("app-manifest.rc");
        std::fs::write(&rc, format!("1 24 \"{}\"\n", manifest.to_string_lossy().replace('\\', "/")))
            .expect("failed to write the manifest resource script");

        embed_resource::compile_for_everything(&rc, embed_resource::NONE)
            .manifest_required()
            .expect("failed to compile the application manifest resource");
    }

    #[cfg(not(windows))]
    tauri_build::build();
}
