//! Puts the icon and the name Windows shows into scute.exe (packaging/windows/scute.rc), and into Linux's program where an
//! installed one's PDFium is (scripts/pdfium.sh).

fn main() -> Result<(), embed_resource::CompilationResult> {
    println!("cargo::rerun-if-changed=../../packaging/windows/scute.rc");
    println!("cargo::rerun-if-changed=../../packaging/scute.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN/../lib/scute");
    }
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.split(['-', '+']).next().unwrap_or(version);
    let macros = [
        format!("VERSION=\"{version}\""),
        format!("NUMBERS={},0", numbers.replace('.', ",")),
    ];
    embed_resource::compile(
        "../../packaging/windows/scute.rc",
        embed_resource::ParamsMacros(macros),
    )
    .manifest_optional()
}
