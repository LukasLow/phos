use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

pub struct Project(pub PathBuf);

impl Project {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("phos-cli-{}-{tag}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let project = Self(dir);
        project.write("phos.toml", "name = \"meinproj\"\n");
        project
    }

    pub fn write(&self, path: &str, source: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }

    pub fn invoke_with_lib(&self, command: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&self.0)
            .env("PHOS_HOME", &self.0)
            .env("PHOS_STDLIB", self.0.join("lib"))
            .args(command.split_ascii_whitespace())
            .args(args)
            .output()
            .unwrap()
    }

    pub fn invoke(&self, command: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&self.0)
            .env("PHOS_HOME", &self.0)
            .args(command.split_ascii_whitespace())
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
