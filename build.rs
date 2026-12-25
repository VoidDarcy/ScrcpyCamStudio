fn main() {
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=ui/index.html");
    println!("cargo:rerun-if-changed=ui/styles.css");
    println!("cargo:rerun-if-changed=ui/app.js");
    println!("cargo:rerun-if-changed=ui/modules");
    println!("cargo:rerun-if-changed=ui/assets/fonts/InterVariable.woff2");
    println!("cargo:rerun-if-changed=assets/app.ico");

    #[cfg(feature = "tauri-app")]
    tauri_build::build();
}
