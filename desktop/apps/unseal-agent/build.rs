//! Compiles the window (`ui/setup.slint`) and, for Windows, the icon and the description of the program.

/// Present controls of Windows, sharp text on every screen, the rights of the user and no more.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
</assembly>"#;

fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let style = if os == "macos" { "cupertino" } else { "fluent" };
    slint_build::compile_with_config("ui/setup.slint", slint_build::CompilerConfiguration::new().with_style(style.into())).expect("ui");
    if os == "windows" {
        println!("cargo:rerun-if-changed=../../packaging/icon/Unseal.ico");
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../packaging/icon/Unseal.ico").set("ProductName", "Unseal").set("FileDescription", "Unseal").set_manifest(MANIFEST);
        r.compile().expect("resources (windres)");
    }
}
