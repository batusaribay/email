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
fn no_pager_is_accepted() {
    let dir = temp_dir("no-pager");
    let out = email(&["--no-pager", "list"], &dir);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("unexpected argument"), "{stderr}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn send_without_a_recipient_exits_2() {
    let dir = temp_dir("recipient");
    let config = dir.join("email");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.toml"),
        r#"
[[accounts]]
email = "alice@example.com"
preset = "custom"
imap = { host = "imap.example.com", port = 993, tls = "tls" }
smtp = { host = "smtp.example.com", port = 465, tls = "tls" }
"#,
    )
    .unwrap();
    let out = email(
        &["send", "-t", "", "-s", "Hi", "-b", "Body", "--dry-run"],
        &dir,
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("at least one recipient"));
    std::fs::remove_dir_all(dir).unwrap();
}
