// Shared by the build.rs of koopagit-proc, koopagit-merge, koopagit-askpass and
// koopagit-explorer, which `include!` it: compiles assets/windows/koopagit.rc
// into the crate's program or DLL when the target is Windows, and does nothing
// otherwise. The resource is not linked into the crate's tests.

/// What the resource says about one program or DLL.
struct Resource {
    /// `OriginalFilename`, for example `koopagit-proc.exe`.
    original_filename: &'static str,
    /// `FileDescription`, the name Explorer shows in the file's properties.
    description: &'static str,
    /// The `[[bin]]` that gets the resource, or `None` for the crate's DLL.
    bin: Option<&'static str>,
}

fn embed(resource: Resource) {
    let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let assets = manifest.join("../../assets/windows");
    println!("cargo:rerun-if-changed=build.rs");
    for f in ["koopagit.rc", "KoopaGit.ico", "resource.rs"] {
        println!("cargo:rerun-if-changed={}", assets.join(f).display());
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let var = |name: &str| std::env::var(name).unwrap();
    // A string in the .rc: a backslash and a quote are escaped as in C.
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut header = format!(
        "#define KOOPAGIT_FILEVERSION {},{},{},0\n\
         #define KOOPAGIT_VERSION {}\n\
         #define KOOPAGIT_FILETYPE {}\n\
         #define KOOPAGIT_DESCRIPTION {}\n\
         #define KOOPAGIT_ORIGINAL_FILENAME {}\n",
        var("CARGO_PKG_VERSION_MAJOR"),
        var("CARGO_PKG_VERSION_MINOR"),
        var("CARGO_PKG_VERSION_PATCH"),
        quoted(&var("CARGO_PKG_VERSION")),
        if resource.bin.is_some() {
            "0x1L"
        } else {
            "0x2L"
        },
        quoted(resource.description),
        quoted(resource.original_filename),
    );
    if resource.bin.is_some() {
        header.push_str("#define KOOPAGIT_ICON\n");
    }
    // The values go in a header rather than on rc.exe's command line, where
    // quotes and spaces would need a second round of escaping.
    let out_dir = std::path::PathBuf::from(var("OUT_DIR"));
    std::fs::write(out_dir.join("koopagit-resource.h"), header).unwrap();

    let rc = assets.join("koopagit.rc");
    let params = embed_resource::ParamsIncludeDirs([out_dir.as_os_str(), assets.as_os_str()]);
    let result = match resource.bin {
        Some(bin) => embed_resource::compile_for(&rc, [bin], params),
        None => embed_resource::compile_for_cdylib(&rc, params),
    };
    result.manifest_required().unwrap();
}
