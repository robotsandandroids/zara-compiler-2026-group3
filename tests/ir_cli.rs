use std::process::Command;

#[test]
fn ir_subcommand_cli_lowers_valid_file() {
    let bin = env!("CARGO_BIN_EXE_zara");

    let out = Command::new(bin)
        .args(["ir", "examples/functions.zara"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("fn int calculate("), "{stdout}");
    assert!(stdout.contains("call calculate(10, 20)"), "{stdout}");
}
