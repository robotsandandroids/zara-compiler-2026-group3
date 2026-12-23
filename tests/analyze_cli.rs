use std::process::Command;

#[test]
fn analyze_subcommand_cli_runs_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_zara");

    let ok_out = Command::new(bin)
        .args(["analyze", "examples/functions.zara"])
        .output()
        .unwrap();
    assert!(ok_out.status.success());
    assert!(String::from_utf8_lossy(&ok_out.stdout).contains("Semantic analysis passed"));

    let rd_err = Command::new(bin)
        .args(["analyze", "examples/analyze.zara"])
        .output()
        .unwrap();
    assert!(!rd_err.status.success());
    let rd_stderr = String::from_utf8_lossy(&rd_err.stderr);
    assert!(rd_stderr.contains("Undefined identifier 'age'"));
    assert!(rd_stderr.contains("2:15"));

    let lr_err = Command::new(bin)
        .args(["analyze", "--parser", "lr", "examples/analyze.zara"])
        .output()
        .unwrap();
    assert!(!lr_err.status.success());
    let lr_stderr = String::from_utf8_lossy(&lr_err.stderr);
    assert!(lr_stderr.contains("Undefined identifier 'age'"));
    assert!(!lr_stderr.contains(":1:1]"));
}
