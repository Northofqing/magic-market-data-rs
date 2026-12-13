use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_magic-market-tdx-agent");

#[test]
fn help_requires_neither_credentials_nor_monitor_files() {
    for flag in ["-h", "--help"] {
        let output = Command::new(BIN).arg(flag).output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("--check-config") && text.contains("--auth-token-env"));
        assert!(text.lines().all(|line| line.len() <= 80));
        assert_eq!(
            text.lines().filter(|line| line.starts_with("  --")).count(),
            13
        );
    }
}

#[test]
fn missing_values_and_misplaced_secrets_are_actionable_and_private() {
    for args in [
        vec!["--server-uri", "--queue-capacity", "2"],
        vec!["--auth-token-env=PRIVATE_TEST_VALUE"],
    ] {
        let output = Command::new(BIN)
            .arg("--check-config")
            .args(&args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("--help") && !error.contains("PRIVATE_TEST_VALUE"));
        if args.len() > 1 {
            assert!(error.contains("missing value for --server-uri"));
        }
    }
}

fn check_command(uri: &str, tls: [&str; 4]) -> Command {
    let mut command = Command::new(BIN);
    command.args(["--check-config", "--server-uri", uri]);
    command.args(
        "--auth-token-env TEST_AGENT_KEY
        --max-frame-bytes 4096 --queue-capacity 4 --connect-timeout-ms 500 --command-timeout-ms 500
        --heartbeat-interval-ms 1000 --reconnect-delay-ms 1000 --shutdown-timeout-ms 500"
            .split_whitespace(),
    );
    for (key, value) in ["--tls-domain", "--tls-ca", "--tls-cert", "--tls-key"]
        .into_iter()
        .zip(tls)
    {
        command.args([key, value]);
    }
    command.env("TEST_AGENT_KEY", "PRIVATE_TEST_VALUE");
    command
}

#[test]
fn check_rejects_invalid_ports_and_mixed_transport_settings() {
    let https = ["example.invalid", "ca.pem", "cert.pem", "key.pem"];
    for (uri, tls, expected) in [
        ("http://[::1]:50051", ["-"; 4], true),
        ("https://example.invalid", https, true),
        ("https://example.invalid:50051", https, true),
        ("https://example.invalid:xyz", https, false),
        ("https://example.invalid:70000", https, false),
        ("http://127.0.0.1:50051", https, false),
        ("http://example.invalid:50051", ["-"; 4], false),
        (
            "http://127.0.0.1:50051@example.invalid:50051",
            ["-"; 4],
            false,
        ),
    ] {
        let out = check_command(uri, tls).output().unwrap();
        assert_eq!(out.status.success(), expected, "{uri}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn check_only_validates_arguments_and_token_without_launching_a_monitor() {
    let mut command = check_command("http://127.0.0.1:50051", ["-"; 4]);
    let missing = command.env_remove("TEST_AGENT_KEY").output().unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--auth-token-env"));
    let valid = command
        .env("TEST_AGENT_KEY", "PRIVATE_TEST_VALUE")
        .output()
        .unwrap();
    assert!(valid.status.success());
    assert!(valid.stdout.is_empty());
    let message = String::from_utf8(valid.stderr).unwrap();
    assert!(message.contains("configuration_valid") && !message.contains("PRIVATE_TEST_VALUE"));
}
