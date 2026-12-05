use std::process::{Command, Output, Stdio};

fn email(args: &[&str], config_home: &std::path::Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_email"))
        .args(args)
        .env("XDG_CONFIG_HOME", config_home)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run email")
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "email-cli-test-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn help_is_plain() {
    let dir = temp_dir("help");
    let out = email(&["--help"], &dir);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Usage: email"));
    assert!(!text.contains('\u{1b}'));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_account_addresses_exit_2() {
    let dir = temp_dir("address");
    let out = email(&["account", "add", "-e", "not an address"], &dir);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a valid email address"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unknown_presets_exit_2() {
    let dir = temp_dir("preset");
    let out = email(
        &[
            "account",
            "add",
            "-e",
            "alice@example.com",
            "--preset",
            "nope",
        ],
        &dir,
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid value"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pager_requires_a_terminal() {
    let dir = temp_dir("pager");
    let out = email(&["--pager", "list"], &dir);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs a terminal"));
    std::fs::remove_dir_all(dir).unwrap();
}
