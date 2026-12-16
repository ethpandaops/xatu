use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize()?;
    let mut protos = Vec::new();
    for dir in [
        "eth/v1",
        "eth/v2",
        "libp2p",
        "libp2p/gossipsub",
        "mevrelay",
        "noderecord",
        "telemetry",
        "telemetry/cl",
        "telemetry/metrics",
        "telemetry/orbit",
        "telemetry/pq",
        "xatu",
    ] {
        let d = root.join("pkg/proto").join(dir);
        for entry in std::fs::read_dir(&d)? {
            let p = entry?.path();
            if p.extension().is_some_and(|e| e == "proto") {
                println!("cargo:rerun-if-changed={}", p.display());
                protos.push(p);
            }
        }
    }
    protos.sort();
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    let descriptor = out.join("xatu_descriptor.bin");

    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        .file_descriptor_set_path(&descriptor)
        .compile_well_known_types(true)
        .extern_path(".google.protobuf.Timestamp", "crate::Timestamp")
        .extern_path(".google.protobuf", "::pbjson_types")
        .compile_protos(&protos, std::slice::from_ref(&root))?;

    let set = std::fs::read(&descriptor)?;
    pbjson_build::Builder::new()
        .register_descriptors(&set)?
        .ignore_unknown_fields()
        .ignore_unknown_enum_variants()
        .build(&[".xatu"])?;
    for entry in std::fs::read_dir(&out)? {
        let path = entry?.path();
        if path.to_string_lossy().ends_with(".serde.rs") {
            let code = std::fs::read_to_string(&path)?;
            std::fs::write(
                &path,
                code.replace("::pbjson::private::NumberDeserialize", "crate::NumberDeserialize"),
            )?;
        }
    }
    Ok(())
}
