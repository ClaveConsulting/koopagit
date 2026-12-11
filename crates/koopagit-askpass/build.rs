// The Windows version resource and icon (assets/windows/koopagit.rc).
include!("../../assets/windows/resource.rs");

fn main() {
    embed(Resource {
        original_filename: "koopagit-askpass.exe",
        description: "KoopaGit SshAskPass",
        bin: Some("koopagit-askpass"),
    });
}
