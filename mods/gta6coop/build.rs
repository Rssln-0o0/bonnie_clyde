//! Stamps each build with the time it was made, so the two players' logs
//! show whether they run the same build. Cargo runs this again whenever a
//! file of the package changes.

fn main() {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    println!("cargo:rustc-env=COOP_BUILD_UNIX={secs}");
}
