use std::{fs, path::Path};

fn main() {
    embuild::espidf::sysenv::output();

    // `espflash` otherwise flashes its own DIO 40 MHz bootloader, so stage ESP-IDF's
    // configured bootloader at the path referenced by `espflash.toml`.
    let Some(link_args) = embuild::espidf::sysenv::link_args() else {
        return;
    };
    let Some(build_dir) = link_args
        .args
        .windows(2)
        .find_map(|w| (w[0] == "--ldproxy-cwd").then_some(&w[1]))
    else {
        return;
    };
    let src = Path::new(build_dir).join("bootloader/bootloader.bin");
    if src.exists() {
        println!("cargo:rerun-if-changed={}", src.display());
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&target).expect("failed to create target directory");
        fs::copy(&src, target.join("bootloader.bin")).expect("failed to stage ESP-IDF bootloader");
    }
}
