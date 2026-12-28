use std::process::Command;

#[test]
fn translate_subcommand_cli_runs_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_zara");

    let rd_out = Command::new(bin)
        .args(["translate", "examples/functions.zara"])
        .output()
        .unwrap();
    assert!(rd_out.status.success());
    let rd_stdout = String::from_utf8_lossy(&rd_out.stdout);
    assert!(rd_stdout.contains("fn int calculate(int x, int y) {"));
    assert!(rd_stdout.contains("t0 = x + y"));
    assert!(rd_stdout.contains("return t0"));

    for parser in ["lr", "bu"] {
        let out = Command::new(bin)
            .args(["translate", "--parser", parser, "examples/functions.zara"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "translate failed with parser {parser}"
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), rd_stdout);
    }
}

#[test]
fn translate_subcommand_cli_reports_parse_errors() {
    let bin = env!("CARGO_BIN_EXE_zara");
    let path = std::env::temp_dir().join(format!(
        "zara_translate_invalid_{}.zara",
        std::process::id()
    ));
    std::fs::write(&path, "fn void main( {").unwrap();

    let out = Command::new(bin)
        .args(["translate", path.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);

    assert!(!out.status.success());
}
