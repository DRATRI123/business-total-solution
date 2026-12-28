fn main() {
    // sqlx::migrate! embeds the directory but cargo does not notice new files on its own.
    println!("cargo:rerun-if-changed=../../database/migrations");
}
