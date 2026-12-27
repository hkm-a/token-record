//! Windows 构建脚本：把应用图标（icons/icon.ico）编译进可执行文件资源，
//! 让桌面/资源管理器/任务栏显示品牌图标，而不是系统默认 exe 图标。

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=icons/icon.rc");
        // 只给桌面程序（token-record.exe）嵌图标；trcli 保持控制台程序原样。
        // 缺少 Windows SDK 的 rc.exe 时 embed-resource 会返回 NotAttempted（manifest_optional 视为 Ok），
        // 不阻断构建，但真正编译失败要给出警告，避免悄悄产出无图标 exe。
        if let Err(e) = embed_resource::compile_for("icons/icon.rc", ["token-record"], embed_resource::NONE)
            .manifest_optional()
        {
            println!("cargo:warning=图标资源编译失败，exe 将不包含图标: {e:?}");
        }
    }
}
