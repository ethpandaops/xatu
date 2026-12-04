use std::{fmt::Write as _, path::PathBuf};

use heck::{ToSnakeCase, ToUpperCamelCase};
use prost::Message as _;
use prost_types::{FileDescriptorSet, field_descriptor_proto::Type};

const JSON_NAMED_ONEOFS: [(&str, &str); 3] = [
    ("DecoratedEvent", "data"),
    ("CannonLocation", "Data"),
    ("RelayMonitorLocation", "Data"),
];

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
    let mut xatu = std::fs::read_to_string(out.join("xatu.rs"))?;
    xatu.push_str(&json_named_oneofs(&FileDescriptorSet::decode(set.as_slice())?)?);
    std::fs::write(out.join("xatu.rs"), xatu)?;

    pbjson_build::Builder::new()
        .register_descriptors(&set)?
        .build(&[".xatu"])?;
    Ok(())
}

fn json_named_oneofs(set: &FileDescriptorSet) -> Result<String, Box<dyn std::error::Error>> {
    let mut code = String::new();
    for (message, oneof) in JSON_NAMED_ONEOFS {
        let desc = set
            .file
            .iter()
            .filter(|f| f.package() == "xatu")
            .flat_map(|f| &f.message_type)
            .find(|m| m.name() == message)
            .ok_or_else(|| format!("message xatu.{message} not found"))?;
        let index = desc
            .oneof_decl
            .iter()
            .position(|o| o.name() == oneof)
            .ok_or_else(|| format!("oneof xatu.{message}.{oneof} not found"))?;
        let mut fields = Vec::new();
        for f in desc.field.iter().filter(|f| f.oneof_index == Some(index as i32)) {
            if !matches!(f.r#type(), Type::Message | Type::String) {
                return Err(format!(
                    "xatu.{message}.{}: only message and string fields are supported",
                    f.name()
                )
                .into());
            }
            fields.push((f.name().to_upper_camel_case(), f.json_name()));
        }
        let ty = format!("{}::{}", message.to_snake_case(), oneof.to_upper_camel_case());
        let mut names = String::new();
        let mut json_name = String::new();
        let mut serialize = String::new();
        let mut deserialize = String::new();
        for (variant, name) in &fields {
            writeln!(names, "        {name:?},")?;
            writeln!(json_name, "            Self::{variant}(_) => {name:?},")?;
            writeln!(
                serialize,
                "            {ty}::{variant}(v) => ::serde::Serialize::serialize(v, serializer),"
            )?;
            writeln!(
                deserialize,
                "            {name:?} => ::serde::Deserialize::deserialize(deserializer).map(Self::{variant}),"
            )?;
        }
        write!(
            code,
            r"
const _: () = {{
struct Value<'a>(&'a {ty});

impl ::serde::Serialize for Value<'_> {{
    fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> ::core::result::Result<S::Ok, S::Error> {{
        match self.0 {{
{serialize}        }}
    }}
}}

impl {ty} {{
    /// The `json_name` of every field of the oneof, in declaration order.
    pub const JSON_NAMES: &'static [&'static str] = &[
{names}    ];

    /// The `json_name` of the field that is set.
    pub fn json_name(&self) -> &'static str {{
        match self {{
{json_name}        }}
    }}

    /// The value of the field that is set, serializing as proto3 JSON.
    pub fn value(&self) -> impl ::serde::Serialize + '_ {{
        Value(self)
    }}

    /// Deserializes the proto3 JSON value of the field named `json_name`, or `None` when no field has that name.
    pub fn deserialize_value<'de, D: ::serde::Deserializer<'de>>(
        json_name: &str,
        deserializer: D,
    ) -> ::core::option::Option<::core::result::Result<Self, D::Error>> {{
        ::core::option::Option::Some(match json_name {{
{deserialize}            _ => return ::core::option::Option::None,
        }})
    }}
}}
}};
"
        )?;
    }
    Ok(code)
}
