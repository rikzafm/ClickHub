//! Puts the icon and version details into the program. The Windows manifest comes from GPUI.

fn main() {
    println!("cargo:rerun-if-changed=assets/clickhub.rc");
    println!("cargo:rerun-if-changed=assets/clickhub.ico");
    println!("cargo:rerun-if-changed=assets/clickhub-cream.ico");
    embed_resource::compile("assets/clickhub.rc", embed_resource::NONE).manifest_required().unwrap();
}
