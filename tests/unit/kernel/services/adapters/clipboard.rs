use super::*;

#[test]
fn wl_paste_uses_no_newline_flag() {
    let cmd = linux::wl_paste_command();
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect();

    assert_eq!(args, vec!["--no-newline"]);
}
