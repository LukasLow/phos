//! Build a deterministic, uncompressed VSIX without npm or runtime tooling.
use std::{fs, path::Path};

const ASSETS: &[&str] = &[
    "package.json",
    "README.md",
    "language-configuration.json",
    "icons/phos-128.png",
    "icons/phos-pulsar.svg",
    "syntaxes/phos.tmLanguage.json",
];

pub fn build(out: &Path) {
    let root = Path::new("src/cli/args/editor/static/vscode");
    println!("cargo:rerun-if-changed={}", root.display());
    let package = fs::read_to_string(root.join("package.json")).unwrap();
    let version = package
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("\"version\": \"")?
                .split_once('"')
                .map(|x| x.0)
        })
        .expect("VS Code extension version");
    let mut files = vec![
        (
            "extension.vsixmanifest".to_owned(),
            include_str!("static/extension.vsixmanifest")
                .replace("@VERSION@", version)
                .into_bytes(),
        ),
        (
            "[Content_Types].xml".to_owned(),
            include_bytes!("static/content-types.xml").to_vec(),
        ),
    ];
    for name in ASSETS {
        files.push((
            format!("extension/{name}"),
            fs::read(root.join(name)).unwrap(),
        ));
    }
    fs::write(out.join("phos.vsix"), zip(files)).unwrap();
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn zip(files: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut data = Vec::new();
    let mut directory = Vec::new();
    let count = u16::try_from(files.len()).unwrap().to_le_bytes();
    for (name, bytes) in files {
        let offset = u32::try_from(data.len()).unwrap().to_le_bytes();
        let size = u32::try_from(bytes.len()).unwrap().to_le_bytes();
        data.extend(b"PK\x03\x04");
        directory.extend(b"PK\x01\x02\x14\x00");
        for buf in [&mut data, &mut directory] {
            // ZIP 2.0, stored, date 1980-01-01. All entry names are ASCII.
            buf.extend([20, 0, 0, 0, 0, 0, 0, 0, 33, 0]);
            buf.extend(crc32(&bytes).to_le_bytes());
            buf.extend(size);
            buf.extend(size);
            buf.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
            buf.extend([0; 2]);
        }
        directory.extend([0; 10]);
        directory.extend(offset);
        directory.extend(name.as_bytes());
        data.extend(name.as_bytes());
        data.extend(bytes);
    }
    let offset = u32::try_from(data.len()).unwrap().to_le_bytes();
    data.extend(&directory);
    data.extend(b"PK\x05\x06");
    data.extend([0; 4]);
    data.extend(count);
    data.extend(count);
    data.extend(u32::try_from(directory.len()).unwrap().to_le_bytes());
    data.extend(offset);
    data.extend([0; 2]);
    data
}
