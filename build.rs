fn main() {
    println!("cargo:rerun-if-changed=assets/icon/yurust.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon/yurust.ico");
        res.compile().expect("compilation de l'icône Windows");
    }
}
