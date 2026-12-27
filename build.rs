// 把图标放进 Windows 程序文件。icon.res 由 packaging/icon/make.py 生成。
fn main() {
    println!("cargo:rerun-if-changed=packaging/icon/icon.res");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg-bins={}/packaging/icon/icon.res", env!("CARGO_MANIFEST_DIR"));
    }
}
