use std::process::Command;

#[test]
fn version_prints_the_full_version_with_platform_to_stdout() {
    let output = Command::new(env!("CARGO_BIN_EXE_xatu"))
        .arg("version")
        .output()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{}\n", xatu_common::version::full_with_platform())
    );
}
