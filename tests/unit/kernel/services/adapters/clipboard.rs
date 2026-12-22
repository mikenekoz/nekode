use super::*;

#[cfg(target_os = "linux")]
#[test]
fn wl_paste_uses_no_newline_flag() {
    let cmd = linux::wl_paste_command();
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect();

    assert_eq!(args, vec!["--no-newline"]);
}

#[cfg(target_os = "macos")]
#[test]
fn the_clipboard_is_always_read_and_written_as_utf8() {
    let command = macos::command("pbcopy");
    let value = command.get_envs().find(|(name, _)| *name == "LC_ALL");
    assert_eq!(value.unwrap().1.unwrap(), "en_US.UTF-8");
}
