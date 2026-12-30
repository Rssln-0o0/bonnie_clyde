//! Stamps each build with the time it was made, so the two players' logs
//! show whether they run the same build. Cargo runs this again whenever a
//! file of the package changes.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(unified)");
    println!("cargo:rustc-check-cfg=cfg(wingvin)");
    // A paired build shares one stamp across the two target manifests.
    let secs = option_env!("BC_PAIRED_BUILD_UNIX").and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    println!("cargo:rustc-env=COOP_BUILD_UNIX={secs}");
}
