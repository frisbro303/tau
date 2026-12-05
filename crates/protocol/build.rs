fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    let text = std::fs::read_to_string("src/lib.rs").expect("the protocol is there");
    let text = text.split("#[cfg(test)]").next().unwrap_or_default();
    let kept = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//"));
    let hash = kept.flat_map(|line| line.bytes().chain([b'\n'])).fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3));
    let out = std::path::Path::new(&std::env::var("OUT_DIR").expect("cargo says where")).join("protocol.rs");
    std::fs::write(out, format!("pub const PROTOCOL: &str = \"{hash:016x}\";\n")).expect("it can be written");
}
