// The Windows version resource (assets/windows/koopagit.rc).
include!("../../assets/windows/resource.rs");

fn main() {
    embed(Resource {
        original_filename: "koopagit_explorer.dll",
        description: "KoopaGit shell extension",
        bin: None,
    });
}
