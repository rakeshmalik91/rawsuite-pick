use super::*;

pub(super) fn unique_copy_path(dest_dir: &Path, src: &Path) -> PathBuf {
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "file".to_string());
    let ext = src.extension().map(|e| e.to_string_lossy().into_owned());
    let make_name = |suffix: &str| match &ext {
        Some(ext) if !ext.is_empty() => format!("{stem}{suffix}.{ext}"),
        _ => format!("{stem}{suffix}"),
    };
    let first = dest_dir.join(make_name(" (copy)"));
    if !first.exists() {
        return first;
    }
    let mut n = 2usize;
    loop {
        let candidate = dest_dir.join(make_name(&format!(" (copy {n})")));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

pub(super) fn unique_move_path(dest_dir: &Path, src: &Path) -> PathBuf {
    if let Some(name) = src.file_name() {
        let direct = dest_dir.join(name);
        if !direct.exists() {
            return direct;
        }
    }
    unique_copy_path(dest_dir, src)
}

fn sidecar_path_with_suffix(image_path: &Path, suffix: &str) -> PathBuf {
    let mut os = image_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn xmp_sidecar_path(image_path: &Path) -> PathBuf {
    image_path.with_extension("xmp")
}

fn copy_sidecars(src: &Path, dest: &Path) {
    let pairs = [
        (xmp_sidecar_path(src), xmp_sidecar_path(dest)),
        (
            sidecar_path_with_suffix(src, ".rawsuite-develop.json"),
            sidecar_path_with_suffix(dest, ".rawsuite-develop.json"),
        ),
    ];
    for (src_sidecar, dest_sidecar) in pairs {
        if src_sidecar.is_file() {
            let _ = std::fs::copy(src_sidecar, dest_sidecar);
        }
    }
}

fn move_sidecars(src: &Path, dest: &Path) {
    let pairs = [
        (xmp_sidecar_path(src), xmp_sidecar_path(dest)),
        (
            sidecar_path_with_suffix(src, ".rawsuite-develop.json"),
            sidecar_path_with_suffix(dest, ".rawsuite-develop.json"),
        ),
    ];
    for (src_sidecar, dest_sidecar) in pairs {
        if src_sidecar.is_file() {
            let _ = move_single_file(&src_sidecar, &dest_sidecar);
        }
    }
}

fn move_single_file(src: &Path, dest: &Path) -> Result<(), String> {
    if dest.exists() && src != dest {
        let _ = rawsuite_pick_io::trash_ops::move_paths_to_trash(
            &[dest.to_path_buf()],
            "overwrite",
        );
    }
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest).map_err(|e| format!("Failed to copy {}: {e}", src.display()))?;
    std::fs::remove_file(src).map_err(|e| format!("Failed to remove {}: {e}", src.display()))?;
    Ok(())
}

pub(super) fn copy_file_with_sidecars(src: &Path, dest: &Path) -> Result<(), String> {
    if dest.exists() && src != dest {
        let _ = rawsuite_pick_io::trash_ops::move_paths_to_trash(
            &[dest.to_path_buf()],
            "overwrite",
        );
    }
    std::fs::copy(src, dest).map_err(|e| format!("Failed to copy {}: {e}", src.display()))?;
    copy_sidecars(src, dest);
    Ok(())
}

pub(super) fn move_file_with_sidecars(src: &Path, dest: &Path) -> Result<(), String> {
    move_single_file(src, dest)?;
    move_sidecars(src, dest);
    Ok(())
}

#[cfg(windows)]
pub(super) fn read_file_from_os_clipboard() -> Option<PathBuf> {
    let _clipboard = clipboard_win::Clipboard::new_attempts(3).ok()?;
    let mut files: Vec<String> = Vec::new();
    clipboard_win::raw::get_file_list(&mut files).ok()?;
    files.into_iter().map(PathBuf::from).find(|p| {
        p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| rawsuite_pick_io::scanner::is_supported_extension(&e.to_ascii_lowercase()))
    })
}

#[cfg(not(windows))]
pub(super) fn read_file_from_os_clipboard() -> Option<PathBuf> {
    None
}

impl RawSuitePickApp {
    pub(super) fn has_pasteable_file(&self) -> bool {
        self.file_clipboard
            .as_ref()
            .is_some_and(|p| p.is_file())
            || read_file_from_os_clipboard().is_some()
    }

    pub(super) fn copy_file_path_to_clipboard(&mut self, path: &Path) {
        if !path.is_file() {
            self.set_toast("The file no longer exists.", true);
            return;
        }
        self.file_clipboard = Some(path.to_path_buf());
        #[cfg(windows)]
        {
            let Some(clip_path) = super::shortcuts::windows_clipboard_path(path) else {
                self.set_toast("Could not resolve file path for Explorer.", true);
                return;
            };
            let paths = [clip_path];
            let clipboard = match clipboard_win::Clipboard::new_attempts(10) {
                Ok(clipboard) => clipboard,
                Err(error) => {
                    self.set_toast(
                        format!("Could not open the Windows clipboard: {error}"),
                        true,
                    );
                    return;
                }
            };
            if let Err(error) =
                clipboard_win::raw::set_file_list_with(&paths, clipboard_win::options::DoClear)
            {
                self.set_toast(format!("Could not copy the file: {error}"), true);
                return;
            }
            drop(clipboard);
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        self.set_toast(format!("File copied: {name}"), false);
    }

    pub(super) fn paste_file_to_folder(&mut self, dest_dir: &Path, ctx: &egui::Context) {
        let Some(src) = self
            .file_clipboard
            .clone()
            .filter(|p| p.is_file())
            .or_else(read_file_from_os_clipboard)
        else {
            self.set_toast("No copied image file in clipboard.", true);
            return;
        };
        if !dest_dir.is_dir() {
            self.set_toast("Destination folder does not exist.", true);
            return;
        }
        let dest = unique_copy_path(dest_dir, &src);
        if let Err(err) = copy_file_with_sidecars(&src, &dest) {
            self.set_toast(err, true);
            return;
        }
        self.dir_tree_cache.remove(dest_dir);
        if self.tab().folder.as_deref() == Some(dest_dir) {
            let idx = self.active_tab_idx;
            self.flush_tab_session(idx);
            self.start_scan_in_tab(idx, dest_dir.to_path_buf(), ctx.clone());
        }
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        self.set_toast(format!("Pasted file: {name}"), false);
    }

    pub(super) fn duplicate_file_action(&mut self, src: &Path, ctx: &egui::Context) {
        let Some(parent) = src.parent() else {
            return;
        };
        if !src.is_file() {
            self.set_toast("The file no longer exists.", true);
            return;
        }
        let dest = unique_copy_path(parent, src);
        if let Err(err) = copy_file_with_sidecars(src, &dest) {
            self.set_toast(err, true);
            return;
        }
        self.dir_tree_cache.remove(parent);
        if self.tab().folder.as_deref() == Some(parent) {
            let idx = self.active_tab_idx;
            self.flush_tab_session(idx);
            self.start_scan_in_tab(idx, parent.to_path_buf(), ctx.clone());
        }
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        self.set_toast(format!("Duplicated file: {name}"), false);
    }

    pub(super) fn move_file_to_folder(
        &mut self,
        src: &Path,
        dest_dir: &Path,
        ctx: &egui::Context,
    ) {
        if !src.is_file() || !dest_dir.is_dir() {
            return;
        }
        let src_parent = src.parent().map(Path::to_path_buf);
        if src_parent.as_deref() == Some(dest_dir) {
            return;
        }
        let dest = unique_move_path(dest_dir, src);
        if let Err(err) = move_file_with_sidecars(src, &dest) {
            self.set_toast(err, true);
            return;
        }
        if let Some(parent) = &src_parent {
            self.dir_tree_cache.remove(parent);
        }
        self.dir_tree_cache.remove(dest_dir);

        if let Some(cur) = self.tab().folder.clone()
            && (src_parent.as_deref() == Some(cur.as_path()) || cur.as_path() == dest_dir) {
                let idx = self.active_tab_idx;
                self.flush_tab_session(idx);
                self.start_scan_in_tab(idx, cur, ctx.clone());
            }
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let folder_name = dest_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("folder");
        self.set_toast(format!("Moved {name} to {folder_name}"), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_{name}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unique_copy_path_increments_suffix_when_collisions_exist() {
        let dir = make_temp_dir("unique_copy");
        let src = dir.join("DSC001.ARW");
        std::fs::write(&src, b"raw").unwrap();

        let first = unique_copy_path(&dir, &src);
        assert_eq!(first.file_name().unwrap(), "DSC001 (copy).ARW");
        std::fs::write(&first, b"copy1").unwrap();

        let second = unique_copy_path(&dir, &src);
        assert_eq!(second.file_name().unwrap(), "DSC001 (copy 2).ARW");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_and_move_preserve_sidecars() {
        let dir = make_temp_dir("sidecar_ops");
        let dest_dir = dir.join("sub");
        std::fs::create_dir_all(&dest_dir).unwrap();

        let src = dir.join("IMG_10.ARW");
        std::fs::write(&src, b"raw").unwrap();
        std::fs::write(xmp_sidecar_path(&src), b"<xmp/>").unwrap();
        std::fs::write(sidecar_path_with_suffix(&src, ".rawsuite-develop.json"), b"{}").unwrap();

        let dup = unique_copy_path(&dir, &src);
        copy_file_with_sidecars(&src, &dup).unwrap();
        assert!(dup.is_file());
        assert!(xmp_sidecar_path(&dup).is_file());
        assert!(sidecar_path_with_suffix(&dup, ".rawsuite-develop.json").is_file());

        let moved = unique_move_path(&dest_dir, &dup);
        move_file_with_sidecars(&dup, &moved).unwrap();
        assert!(!dup.exists());
        assert!(moved.is_file());
        assert!(xmp_sidecar_path(&moved).is_file());
        assert!(sidecar_path_with_suffix(&moved, ".rawsuite-develop.json").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
