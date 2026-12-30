//! Embeds the archive made by payload.py. Without it the program compiles (for checks) but only explains itself.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-env-changed=BUSINESSOS_PAYLOAD");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("payload.tar.gz");
    match env::var("BUSINESSOS_PAYLOAD") {
        Ok(file) => {
            println!("cargo::rerun-if-changed={file}");
            fs::copy(&file, out).unwrap_or_else(|e| panic!("BUSINESSOS_PAYLOAD {file}: {e}"));
        }
        Err(_) => fs::write(out, []).unwrap(),
    }
}
