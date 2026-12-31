//! Source-only corrections for local imports and module separators.
use crate::{
    ast::ModulePath, driver::local_import_suggestion, lexer, manifest, parser, source, span::Span,
};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    span: Span,
    from: String,
    to: String,
    start: usize,
    end: usize,
}

/// Snapshot and ordered byte edits. Only the original source may be rewritten.
pub struct Plan {
    path: PathBuf,
    original: String,
    meta: fs::Metadata,
    edits: Vec<Edit>,
}

fn safe_path(path: &Path) -> Result<PathBuf, String> {
    if !source::is_source(path) {
        return Err("Explizite Phos-Quelldatei erwartet (.phos).".into());
    }
    let absolute = std::env::current_dir()
        .map_err(|e| e.to_string())?
        .join(path);
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                return Err("Pfad mit `..` nicht erlaubt; expliziten Pfad angeben.".into());
            }
            Component::CurDir => continue,
            _ => resolved.push(component.as_os_str()),
        }
        // Check the whole path, not merely the last component.
        if matches!(component, Component::Normal(_)) {
            let m = fs::symlink_metadata(&resolved).map_err(|e| e.to_string())?;
            if m.file_type().is_symlink() {
                return Err("Symbolische Links sind nicht erlaubt.".into());
            }
        }
    }
    let canonical = resolved.canonicalize().map_err(|e| e.to_string())?;
    if canonical != resolved {
        return Err("Nichtkanonischer Pfad oder Link.".into());
    }
    Ok(resolved)
}

fn regular(meta: &fs::Metadata) -> bool {
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    true
}

fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        #[cfg(target_os = "macos")]
        {
            use std::os::macos::fs::MetadataExt as MacMetadataExt;
            if a.st_flags() != b.st_flags() || a.st_gen() != b.st_gen() {
                return false;
            }
        }
        a.ino() == b.ino()
            && a.dev() == b.dev()
            && a.mode() == b.mode()
            && a.uid() == b.uid()
            && a.gid() == b.gid()
            && a.len() == b.len()
            && a.mtime() == b.mtime()
            && a.mtime_nsec() == b.mtime_nsec()
            && a.ctime() == b.ctime()
            && a.ctime_nsec() == b.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        a.created().ok() == b.created().ok()
            && a.modified().ok() == b.modified().ok()
            && a.len() == b.len()
    }
}

fn snapshot(path: &Path) -> Result<(String, fs::Metadata), String> {
    let before = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !regular(&before) {
        return Err("Keine reguläre Datei ohne Hardlinks.".into());
    }
    let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !regular(&meta) || !same_file(&before, &meta) {
        return Err("Quelldatei wurde ersetzt.".into());
    }
    let mut content = String::new();
    f.read_to_string(&mut content).map_err(|e| e.to_string())?;
    let after = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !regular(&after) || !same_file(&meta, &after) {
        return Err("Quelldatei wurde ersetzt.".into());
    }
    Ok((content, meta))
}

/// Only readable, opaque auto-provenance bytes are comparable across a
/// replacement. All other observable extended metadata is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ExtendedMetadata(Option<Vec<u8>>);

fn require_same_metadata(
    expected: &ExtendedMetadata,
    actual: &ExtendedMetadata,
    location: &str,
) -> Result<(), String> {
    if expected != actual {
        return Err(format!(
            "com.apple.provenance {location} ist nicht identisch; keine sichere Korrektur möglich."
        ));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn provenance_list_kind(names: &[u8]) -> Result<bool, String> {
    match names {
        b"" => Ok(false),
        b"com.apple.provenance\0" => Ok(true),
        _ => Err("Datei besitzt erweiterte Attribute (z. B. Resource Fork); keine sichere Korrektur möglich.".into()),
    }
}

// Replacing an inode would lose ACLs and other extended attributes. On Linux
// list their names through the actual open descriptor; no value is read.
#[cfg(target_os = "linux")]
fn extended_metadata(file: &fs::File) -> Result<ExtendedMetadata, String> {
    use std::{
        ffi::{c_char, c_int},
        os::fd::AsRawFd,
    };
    unsafe extern "C" {
        fn flistxattr(fd: c_int, list: *mut c_char, size: usize) -> isize;
    }
    // SAFETY: Linux permits a null buffer with size zero to query the list length.
    let size = unsafe { flistxattr(file.as_raw_fd(), std::ptr::null_mut(), 0) };
    match size {
        0 => Ok(ExtendedMetadata(None)),
        n if n > 0 => Err(
            "Datei besitzt erweiterte Attribute (z. B. ACL); keine sichere Korrektur möglich."
                .into(),
        ),
        _ => Err(format!(
            "Erweiterte Attribute nicht prüfbar: {}",
            std::io::Error::last_os_error()
        )),
    }
}

// Darwin has independent ACL, flag and xattr interfaces. A sole readable
// automatic provenance value is admitted for byte comparison only; never
// interpret, write or remove it.
#[cfg(target_os = "macos")]
fn extended_metadata(file: &fs::File) -> Result<ExtendedMetadata, String> {
    use std::{
        ffi::{c_int, c_long, c_ulong, c_void},
        os::{fd::AsRawFd, macos::fs::MetadataExt},
    };

    // Apple SDK: sys/unistd.h, sys/xattr.h, sys/acl.h, sys/attr.h.
    const PC_EXTENDED_SECURITY_NP: c_int = 13;
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    const ATTR_CMN_EXTENDED_SECURITY: u32 = 0x0040_0000;
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
    const FSOPT_REPORT_FULLSIZE: c_ulong = 0x4;
    const FSOPT_PACK_INVAL_ATTRS: c_ulong = 0x8;
    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        common: u32,
        volume: u32,
        directory: u32,
        file: u32,
        fork: u32,
    }
    unsafe extern "C" {
        fn fpathconf(fd: c_int, name: c_int) -> c_long;
        fn fgetattrlist(
            fd: c_int,
            attrs: *mut AttrList,
            buffer: *mut c_void,
            size: usize,
            options: c_ulong,
        ) -> c_int;
        fn acl_get_fd_np(fd: c_int, acl_type: c_int) -> *mut c_void;
        fn acl_free(acl: *mut c_void) -> c_int;
    }
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if metadata.st_flags() != 0 {
        return Err("Datei besitzt Dateiflags; keine sichere Korrektur möglich.".into());
    }
    let fd = file.as_raw_fd();
    // SAFETY: live descriptor and Darwin pathconf selector.
    if unsafe { fpathconf(fd, PC_EXTENDED_SECURITY_NP) } != 1 {
        return Err("ACL-Unterstützung des Dateisystems nicht sicher prüfbar.".into());
    }
    // A successful explicit READ_SECURITY query is required in addition to
    // the ACL getter. Without a returned ACL bit, the XNU result is absent ACL
    // OR an unsupported attribute. Filesystem capability plus the independent
    // getter below guard against taking the missing bit alone as proof.
    let mut attrs = AttrList {
        bitmapcount: 5,
        reserved: 0,
        common: ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_EXTENDED_SECURITY,
        volume: 0,
        directory: 0,
        file: 0,
        fork: 0,
    };
    // Size + five returned bitmaps + optional 8-byte attrreference; no ACL
    // data is needed. FULLSIZE exposes truncation, which is always refused.
    let mut result = [0u32; 8];
    // SAFETY: repr(C) matches sys/attr.h, aligned writable buffer exact size.
    let rc = unsafe {
        fgetattrlist(
            fd,
            &mut attrs,
            result.as_mut_ptr().cast(),
            std::mem::size_of_val(&result),
            FSOPT_REPORT_FULLSIZE | FSOPT_PACK_INVAL_ATTRS,
        )
    };
    if rc != 0 {
        return Err(format!(
            "ACL-Metadaten nicht prüfbar: {}",
            std::io::Error::last_os_error()
        ));
    }
    if result[1] & ATTR_CMN_EXTENDED_SECURITY != 0 {
        return Err("Datei besitzt eine ACL; keine sichere Korrektur möglich.".into());
    }
    if result[0] != 32
        || result[1] != ATTR_CMN_RETURNED_ATTRS
        || result[2..6].iter().any(|&v| v != 0)
        || result[7] != 0
    {
        return Err("ACL-Metadaten unvollständig oder unerwartet.".into());
    }
    // SAFETY: live fd and Darwin ACL_TYPE_EXTENDED. Do not interpret entry
    // iterators or assume Linux semantics. Explicit ACL objects (even empty)
    // are refused; acl_free is the matching Apple API, including its sentinel.
    let acl = unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) };
    if !acl.is_null() {
        let _ = unsafe { acl_free(acl) };
        return Err("Datei besitzt eine ACL; keine sichere Korrektur möglich.".into());
    }
    let error = std::io::Error::last_os_error();
    // Apple Libc acl_file.c -> filesec_get_property(FILESEC_ACL) reports
    // ENOENT for a missing ACL property. Accept only this documented-source
    // case after the capability/security checks above and file identity recheck.
    if error.raw_os_error() != Some(2) {
        return Err(format!("ACL nicht sicher prüfbar: {error}"));
    }
    // ACL checks are independent of any provenance or other xattr, so an
    // automatic provenance attribute does not mask an explicit ACL.
    provenance_metadata(fd)
}

#[cfg(target_os = "macos")]
fn provenance_metadata(fd: std::ffi::c_int) -> Result<ExtendedMetadata, String> {
    use std::ffi::{c_char, c_int, c_void};
    use std::io::Error;

    // Darwin sys/xattr.h and getxattr(2), listxattr(2). Include compression
    // metadata in the list. ENOATTR is the Darwin "attribute not found" errno.
    const XATTR_SHOWCOMPRESSION: c_int = 0x20;
    const ENOATTR: i32 = 93;
    const PROVENANCE: &[u8] = b"com.apple.provenance\0";
    // The value is opaque and undocumented. Limit allocation without assuming
    // the observed 11-byte value is a stable platform ABI.
    const MAX_VALUE: usize = 4096;
    unsafe extern "C" {
        fn flistxattr(fd: c_int, list: *mut c_char, size: usize, options: c_int) -> isize;
        fn fgetxattr(
            fd: c_int,
            name: *const c_char,
            value: *mut c_void,
            size: usize,
            position: u32,
            options: c_int,
        ) -> isize;
    }

    fn observe(fd: c_int) -> Result<ExtendedMetadata, String> {
        // SAFETY: live descriptor; null/zero asks for required list size.
        let len = unsafe { flistxattr(fd, std::ptr::null_mut(), 0, XATTR_SHOWCOMPRESSION) };
        if len < 0 {
            return Err(format!(
                "Erweiterte Attribute nicht prüfbar: {}",
                Error::last_os_error()
            ));
        }
        // Only a list of zero bytes or exactly the bytes for the one known
        // name is admissible. Still verify the actual list with spare room.
        if len != 0 && len as usize != PROVENANCE.len() {
            return Err("Datei besitzt erweiterte Attribute (z. B. Resource Fork); keine sichere Korrektur möglich.".into());
        }
        let mut names = [0u8; PROVENANCE.len() + 1];
        // SAFETY: writable buffer of the supplied length and live fd.
        let listed = unsafe {
            flistxattr(
                fd,
                names.as_mut_ptr().cast(),
                names.len(),
                XATTR_SHOWCOMPRESSION,
            )
        };
        if listed < 0 {
            return Err(format!(
                "Erweiterte Attribute nicht prüfbar: {}",
                Error::last_os_error()
            ));
        }
        if listed != len {
            return Err(
                "Liste erweiterter Attribute hat sich geändert; keine sichere Korrektur möglich."
                    .into(),
            );
        }
        let has_provenance = provenance_list_kind(&names[..listed as usize])?;
        // SAFETY: fixed NUL-terminated name, null/zero length-only query,
        // zero position (not a resource fork), live fd. No metadata is modified.
        let size = unsafe {
            fgetxattr(
                fd,
                PROVENANCE.as_ptr().cast(),
                std::ptr::null_mut(),
                0,
                0,
                XATTR_SHOWCOMPRESSION,
            )
        };
        if size < 0 {
            let error = Error::last_os_error();
            if !has_provenance && error.raw_os_error() == Some(ENOATTR) {
                return Ok(ExtendedMetadata(None));
            }
            return Err(format!(
                "com.apple.provenance nicht sicher prüfbar: {error}"
            ));
        }
        if !has_provenance || size == 0 || size as usize > MAX_VALUE {
            return Err("com.apple.provenance nicht konsistent auflistbar oder unerwartete Größe; keine sichere Korrektur möglich.".into());
        }
        // Read with one spare byte and require exactly the queried size.
        let mut value = vec![0u8; size as usize + 1];
        // SAFETY: allocated writable buffer, same fixed name, live descriptor.
        let got = unsafe {
            fgetxattr(
                fd,
                PROVENANCE.as_ptr().cast(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                XATTR_SHOWCOMPRESSION,
            )
        };
        if got < 0 {
            return Err(format!(
                "com.apple.provenance nicht sicher lesbar: {}",
                Error::last_os_error()
            ));
        }
        if got != size {
            return Err("com.apple.provenance hat sich beim Lesen geändert; keine sichere Korrektur möglich.".into());
        }
        value.truncate(got as usize);
        Ok(ExtendedMetadata(Some(value)))
    }

    let first = observe(fd)?;
    let again = observe(fd)?;
    require_same_metadata(&first, &again, "bei der Metadatenprüfung")?;
    Ok(again)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn extended_metadata(_file: &fs::File) -> Result<ExtendedMetadata, String> {
    Err("Korrekturen können nur unter Linux und macOS sicher angewendet werden; Vorschau verwenden.".into())
}

fn std_names() -> Result<HashSet<String>, String> {
    if let Some(path) = std::env::var_os("PHOS_STDLIB").filter(|p| !p.is_empty()) {
        let root = PathBuf::from(path)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        // Don't infer missing packages from an unreadable override.
        for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
            let p = entry.map_err(|e| e.to_string())?.path();
            if p.is_dir() {
                for child in fs::read_dir(&p).map_err(|e| e.to_string())? {
                    child.map_err(|e| e.to_string())?;
                }
            }
        }
        return Ok(crate::stdlib_loader::available_std_packages(&root));
    }
    Ok(crate::embedded_stdlib::bundled_files()
        .iter()
        .filter_map(|(path, _)| {
            if let Some(id) = crate::source::stdlib_file_id(Path::new(path)) {
                return Some(id);
            }
            let base = path.strip_suffix("/__init__.phos")?;
            // A first-level folder is a namespace.
            (base.contains('/')).then(|| base.replace('/', "__"))
        })
        .collect())
}

fn range(source: &str, span: Span) -> Option<(usize, usize)> {
    let mut lines = source.split_inclusive('\n');
    let start_line = lines
        .by_ref()
        .take(span.line.checked_sub(1)?)
        .map(str::len)
        .sum::<usize>();
    let line = lines.next()?;
    let a = span.col_start.checked_sub(1)?;
    let b = span.col_end.checked_sub(1)?;
    if a >= b || !line.is_char_boundary(a) || !line.is_char_boundary(b) {
        return None;
    }
    Some((start_line.checked_add(a)?, start_line.checked_add(b)?))
}

fn replacement(source: &str, path: &ModulePath, to: String) -> Result<Option<Edit>, String> {
    let from = path.display_str();
    let (start, end) = range(source, path.span).ok_or("Ungültiger Importbereich.")?;
    // Do not collapse whitespace within a parsed path. Its spelling must be exact.
    let actual = source.get(start..end).ok_or("Ungültiger Importbereich.")?;
    if actual != from {
        if actual
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .eq(from.chars())
        {
            return Ok(None);
        }
        return Err("Importbereich stimmt nicht mit Quelltext überein.".into());
    }
    Ok(Some(Edit {
        span: path.span,
        from,
        to,
        start,
        end,
    }))
}

fn corrected(source: &str, edits: &[Edit]) -> Result<String, String> {
    let mut result = String::new();
    let mut prev = 0;
    for edit in edits {
        if edit.start < prev
            || edit.start >= edit.end
            || range(source, edit.span) != Some((edit.start, edit.end))
            || source.get(edit.start..edit.end) != Some(&edit.from)
        {
            return Err("Ungültige, überlappende oder veraltete Korrektur.".into());
        }
        result.push_str(source.get(prev..edit.start).ok_or("Ungültiger Bereich.")?);
        result.push_str(&edit.to);
        prev = edit.end;
    }
    result.push_str(source.get(prev..).ok_or("Ungültiger Bereich.")?);
    Ok(result)
}

impl Plan {
    pub fn create(path: &Path) -> Result<Self, String> {
        let path = safe_path(path)?;
        let (original, meta) = snapshot(&path)?;
        let manifest = manifest::discover_file_manifest(&path)?
            .unwrap_or_else(|| manifest::standalone_manifest(&path));
        let display = path.to_string_lossy();
        let tokens = lexer::lex(&original, &display).map_err(|e| e.to_string())?;
        // A conditional binding can change the meaning of a later dot.
        let conditional = tokens.iter().any(|t| t.kind == lexer::TokenKind::Comptime);
        let (program, mut dots) =
            parser::parse_for_lint(tokens, &display).map_err(|e| e.to_string())?;
        let names = std_names()?;
        let mut edits = Vec::new();
        // Do not speculate about non-active comptime branches or generated templates.
        for import in program
            .imports
            .iter()
            .map(|i| &i.path)
            .chain(program.from_imports.iter().map(|i| &i.path))
        {
            if let Some(to) = local_import_suggestion(import, &path, &manifest, &names)
                && let Some(edit) = replacement(&original, import, to)?
            {
                edits.push(edit);
            }
        }
        if !conditional {
            dots.retain(|d| program.imports.iter().any(|i| i.local_name() == d.module));
            for dot in crate::checker::module_dots(&program, &display, dots) {
                let span = dot.span;
                let Some((start, end)) = range(&original, span) else {
                    continue;
                };
                let from = format!("{}.{}", dot.module, dot.member);
                // Generated/interpolated expressions may have synthetic offsets.
                // Only replace an exact, contiguous spelling in the input.
                if original.get(start..end) == Some(from.as_str()) {
                    edits.push(Edit {
                        span,
                        from,
                        to: format!("{}:{}", dot.module, dot.member),
                        start,
                        end,
                    });
                }
            }
        }
        edits.sort_by_key(|e| e.start);
        corrected(&original, &edits)?;
        Ok(Self {
            path,
            original,
            meta,
            edits,
        })
    }

    pub fn render(&self) -> String {
        self.edits
            .iter()
            .map(|e| {
                format!(
                    "{}:{}-{}: {} -> {}\n",
                    e.span.line, e.span.col_start, e.span.col_end, e.from, e.to
                )
            })
            .collect()
    }

    fn recheck(&self) -> Result<ExtendedMetadata, String> {
        if safe_path(&self.path)? != self.path {
            return Err("Quelldatei wurde ersetzt.".into());
        }
        let (current, meta) = snapshot(&self.path)?;
        if !same_file(&self.meta, &meta) || current != self.original {
            return Err("Quelldatei seit Vorschau geändert; erneut prüfen.".into());
        }
        // Re-evaluate the diagnostic against current local module candidates and stdlib.
        let current_plan = Self::create(&self.path)?;
        if current_plan.edits != self.edits
            || current_plan.original != self.original
            || !same_file(&self.meta, &current_plan.meta)
        {
            return Err("Importkandidaten seit Vorschau geändert; erneut prüfen.".into());
        }
        let mut extended = ExtendedMetadata(None);
        if !self.edits.is_empty() {
            let file = fs::File::open(&self.path).map_err(|e| e.to_string())?;
            let meta = file.metadata().map_err(|e| e.to_string())?;
            if !regular(&meta) || !same_file(&self.meta, &meta) {
                return Err("Quelldatei wurde ersetzt.".into());
            }
            extended = extended_metadata(&file)?;
            let after = fs::symlink_metadata(&self.path).map_err(|e| e.to_string())?;
            if !regular(&after) || !same_file(&self.meta, &after) {
                return Err("Quelldatei wurde ersetzt.".into());
            }
        }
        Ok(extended)
    }

    pub fn apply(&self) -> Result<(), String> {
        let output = corrected(&self.original, &self.edits)?;
        let source_extended = self.recheck()?;
        if self.edits.is_empty() {
            return Ok(());
        }
        if self.meta.permissions().readonly() {
            return Err("Quelldatei ist schreibgeschützt.".into());
        }
        let parent = self.path.parent().ok_or("Kein Elternverzeichnis.")?;
        // Create a sibling exclusively; never truncate the destination or follow a link.
        let mut temp = None;
        for i in 0..100 {
            let path = parent.join(format!(".phos-lint-{}-{i}.tmp", std::process::id()));
            let mut opts = fs::OpenOptions::new();
            opts.read(true).write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&path) {
                Ok(file) => {
                    temp = Some((path, file));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        let (temp, mut file) = temp.ok_or("Temporäre Datei konnte nicht erstellt werden.")?;
        let result = (|| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let m = file.metadata().map_err(|e| e.to_string())?;
                if m.uid() != self.meta.uid()
                    || m.gid() != self.meta.gid()
                    || self.meta.mode() & 0o7000 != 0
                {
                    return Err("Dateieigentümer oder Sonderrechte nicht sicher erhaltbar.".into());
                }
            }
            // A directory can grant default ACLs to a new file. Refuse
            // them too; a sole provenance must already match the source.
            let stage_extended = extended_metadata(&file)?;
            require_same_metadata(
                &source_extended,
                &stage_extended,
                "in Quelle und temporärer Datei",
            )?;
            file.write_all(output.as_bytes())
                .map_err(|e| e.to_string())?;
            file.set_permissions(self.meta.permissions())
                .map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            let staged = file.metadata().map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if staged.uid() != self.meta.uid()
                    || staged.gid() != self.meta.gid()
                    || staged.mode() != self.meta.mode()
                {
                    return Err("Dateieigentümer oder Dateimodus nicht sicher erhaltbar.".into());
                }
            }
            let source_final = self.recheck()?;
            require_same_metadata(
                &source_extended,
                &source_final,
                "der Quelle bei erneuter Prüfung",
            )?;
            let stage_final = extended_metadata(&file)?;
            require_same_metadata(
                &stage_extended,
                &stage_final,
                "der temporären Datei bei erneuter Prüfung",
            )?;
            require_same_metadata(
                &source_final,
                &stage_final,
                "in Quelle und temporärer Datei",
            )?;
            let current = fs::symlink_metadata(&temp).map_err(|e| e.to_string())?;
            if !regular(&current) || !same_file(&staged, &current) {
                return Err("Temporäre Datei wurde ersetzt.".into());
            }
            drop(file);
            fs::rename(&temp, &self.path).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_provenance_is_exactly_the_sole_supported_xattr() {
        assert!(!provenance_list_kind(b"").unwrap());
        assert!(provenance_list_kind(b"com.apple.provenance\0").unwrap());
        for names in [
            &b"com.apple.provenance"[..],
            b"com.apple.provenance\0\0",
            b"com.apple.provenance\0user.test\0",
            b"user.test\0com.apple.provenance\0",
            b"com.apple.ResourceFork\0",
            b"com.apple.system.test\0",
            b"com.apple.quarantine\0",
            b"\0",
        ] {
            assert!(provenance_list_kind(names).is_err(), "{names:?}");
        }
    }

    #[test]
    fn lint_provenance_matching_requires_exact_observed_bytes() {
        let absent = ExtendedMetadata(None);
        let source = ExtendedMetadata(Some(vec![0, 0x80, 0xff, 1]));
        let same = source.clone();
        let other = ExtendedMetadata(Some(vec![0, 0x80, 0xff, 2]));
        assert!(require_same_metadata(&absent, &absent, "test").is_ok());
        assert!(require_same_metadata(&source, &same, "test").is_ok());
        for (a, b) in [(&source, &absent), (&absent, &source), (&source, &other)] {
            let error = require_same_metadata(a, b, "test").unwrap_err();
            assert!(error.contains("com.apple.provenance"));
            assert!(!error.contains("255")); // never disclose opaque attribute bytes
        }
    }

    #[test]
    fn lint_malformed_and_overlapping_ranges_fail_closed() {
        let source = "import modul\n";
        let make = |span, start, end| Edit {
            span,
            from: "modul".into(),
            to: ".modul".into(),
            start,
            end,
        };
        let good = make(Span::new(1, 8, 13), 7, 12);
        assert_eq!(
            corrected(source, std::slice::from_ref(&good)).unwrap(),
            "import .modul\n"
        );
        assert!(corrected(source, &[good.clone(), good]).is_err());
        for bad in [
            make(Span::new(1, 8, 13), 7, 99),
            make(Span::new(1, 7, 12), 7, 12),
            make(Span::new(1, 8, 13), 12, 7),
        ] {
            assert!(corrected(source, &[bad]).is_err());
        }
        assert!(range("ä\n", Span::new(1, 2, 3)).is_none());
        assert!(range(source, Span::new(99, 1, 2)).is_none());
    }

    #[test]
    fn lint_stale_source_or_candidate_never_written() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("phos-lint-unit-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Guard(PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _guard = Guard(dir.clone());
        fs::write(dir.join("phos.toml"), "name = \"fixture\"\n").unwrap();
        fs::write(dir.join("local.phos"), "def item() -> Int:\n    return 1\n").unwrap();
        let main = dir.join("main.phos");
        let original = "import local\n\ndef main():\n    print(1)\n";
        fs::write(&main, original).unwrap();
        let plan = Plan::create(&main).unwrap();
        assert!(!plan.edits.is_empty());
        let changed = original.replace("print(1)", "print(2)");
        fs::write(&main, &changed).unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(fs::read_to_string(&main).unwrap(), changed);
        fs::write(&main, original).unwrap();
        let plan = Plan::create(&main).unwrap();
        fs::create_dir(dir.join("local")).unwrap();
        fs::write(
            dir.join("local/__init__.phos"),
            "def item() -> Int:\n    return 2\n",
        )
        .unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(fs::read_to_string(&main).unwrap(), original);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
    }

    #[test]
    fn lint_project_prefix_new_relative_candidate_makes_plan_stale() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("phos-lint-prefix-unit-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Guard(PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _guard = Guard(dir.clone());
        fs::write(dir.join("phos.toml"), "name = \"demo\"\n").unwrap();
        fs::write(
            dir.join("helper.phos"),
            "def answer() -> Int:\n    return 11\n",
        )
        .unwrap();
        fs::create_dir(dir.join("inner")).unwrap();
        let main = dir.join("inner/main.phos");
        let original =
            "from demo:helper import answer # keep\n\ndef main():\n    print(answer())\n";
        fs::write(&main, original).unwrap();
        let plan = Plan::create(&main).unwrap();
        assert!(plan.render().contains("demo:helper -> ..helper"));
        fs::create_dir(dir.join("inner/demo")).unwrap();
        fs::write(
            dir.join("inner/demo/helper.phos"),
            "def answer() -> Int:\n    return 22\n",
        )
        .unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(fs::read_to_string(&main).unwrap(), original);
        assert!(Plan::create(&main).unwrap().render().is_empty());
    }
}
