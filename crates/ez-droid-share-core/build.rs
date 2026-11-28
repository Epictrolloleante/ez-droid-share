fn main() -> std::io::Result<()> {
    let protos = [
        "../../proto/ukey.proto",
        "../../proto/securemessage.proto",
        "../../proto/securegcm.proto",
        "../../proto/device_to_device_messages.proto",
        "../../proto/offline_wire_formats.proto",
        "../../proto/sharing_enums.proto",
        "../../proto/wire_format.proto",
    ];
    for p in &protos {
        println!("cargo:rerun-if-changed={p}");
    }
    prost_build::compile_protos(&protos, &["../../proto"])
}
