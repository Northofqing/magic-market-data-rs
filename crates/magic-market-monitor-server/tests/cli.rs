use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_magic-market-monitor-server");

#[test]
fn help_is_readable_without_starting_discovery() {
    for flag in ["-h", "--help"] {
        let output = Command::new(BIN).arg(flag).output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("--check-config"));
        assert!(text.contains("EQUITY:SH:600000"));
        assert!(text.lines().all(|line| line.len() <= 80));
        assert_eq!(
            text.lines().filter(|line| line.starts_with("  --")).count(),
            38
        );
    }
}

#[test]
fn errors_name_the_missing_value_without_emitting_frames() {
    for args in [
        vec!["--watchlist"],
        vec!["--watchlist", "--max-instruments", "2"],
    ] {
        let output = Command::new(BIN).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("--watchlist") && error.contains("--help"));
        assert!(error.len() < 300);
    }
}

#[test]
fn deployment_example_can_be_checked_without_a_terminal() {
    let example = include_str!("../../../docs/DEPLOYMENT.md")
        .split_once("magic-market-monitor-server.exe ^")
        .unwrap()
        .1
        .split_once("1>tdx-events.frames")
        .unwrap()
        .0;
    let output = Command::new(BIN)
        .arg("--check-config")
        .args(example.split_whitespace().filter(|word| *word != "^"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(output.stdout.is_empty());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("configuration_valid") && message.contains("instruments=1"));
}
