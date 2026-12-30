use phos::driver::Driver;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(super) struct Project {
    pub(super) root: PathBuf,
    pub(super) driver: Driver,
}
impl Project {
    pub(super) fn new(src: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/macros-{}-{id}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let driver = Driver::with_cache_dir(root.join("cache")).unwrap();
        fs::write(
            root.join("phos.toml"),
            "[package]\nname = \"macros\"\nnamespace = \"test/macros\"",
        )
        .unwrap();
        fs::write(root.join("main.phos"), src).unwrap();
        Self { root, driver }
    }
    pub(super) fn run(&self, prod: bool) -> String {
        let (out, _) = self
            .driver
            .run(&self.root.join("main.phos"), prod)
            .unwrap_or_else(|e| panic!("{}", e.render()));
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    pub(super) fn error(&self) -> String {
        self.driver
            .check(&self.root.join("main.phos"))
            .unwrap_err()
            .render()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
