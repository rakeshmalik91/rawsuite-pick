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

pub(super) fn unique_transfer_path(dest_dir: &Path, src: &Path) -> PathBuf {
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

/// Whether a "selected to folder" transfer moves or copies the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectedTransferMode {
    Move,
    Copy,
}

/// Outcome of [`transfer_files_to_folder`]: files actually transferred
/// (moved or copied), files skipped (missing source or already in the
/// destination), and per-file failures.
pub(super) struct TransferFilesOutcome {
    pub transferred: usize,
    pub skipped: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

/// Creates `dest_dir` if needed (e.g. `PICKED`/`REJECTED` for a move) and
/// transfers every existing source file into it with its sidecars. Name
/// collisions in the destination get a `" (copy)"` suffix instead of
/// overwriting; a source already in `dest_dir` is skipped (never duplicated
/// into its own folder).
pub(super) fn transfer_files_to_folder(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: SelectedTransferMode,
) -> TransferFilesOutcome {
    let mut outcome = TransferFilesOutcome {
        transferred: 0,
        skipped: 0,
        failed: 0,
        first_error: None,
    };
    if dest_dir.exists() && !dest_dir.is_dir() {
        outcome.failed = sources.len();
        outcome.first_error = Some(format!(
            "Destination {} exists and is not a folder.",
            dest_dir.display()
        ));
        return outcome;
    }
    if let Err(err) = std::fs::create_dir_all(dest_dir) {
        outcome.failed = sources.len();
        outcome.first_error = Some(format!(
            "Could not create folder {}: {err}",
            dest_dir.display()
        ));
        return outcome;
    }
    for src in sources {
        if !src.is_file() || src.parent() == Some(dest_dir) {
            outcome.skipped += 1;
            continue;
        }
        let dest = unique_transfer_path(dest_dir, src);
        let result = match mode {
            SelectedTransferMode::Move => move_file_with_sidecars(src, &dest),
            SelectedTransferMode::Copy => copy_file_with_sidecars(src, &dest),
        };
        match result {
            Ok(()) => outcome.transferred += 1,
            Err(err) => {
                outcome.failed += 1;
                outcome.first_error.get_or_insert(err);
            }
        }
    }
    outcome
}

/// Resolves the files a "Move/Copy selected to folder" action should
/// transfer: the whole multi-selection when the right-clicked thumbnail is
/// part of it, otherwise just the right-clicked file (same rule as
/// thumbnail drag-and-drop).
pub(super) fn resolve_selected_sources(tab: &FolderTab, clicked: &Path) -> Vec<PathBuf> {
    if !tab.selected_paths.is_empty() && tab.selected_paths.contains(clicked) {
        let mut sources: Vec<PathBuf> = tab.selected_paths.iter().cloned().collect();
        sources.sort();
        sources.dedup();
        sources
    } else {
        vec![clicked.to_path_buf()]
    }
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
        let dest = unique_transfer_path(dest_dir, src);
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

    /// Moves the multi-selection (or the single right-clicked file) to `dest_dir`,
    /// creating the folder first when it does not exist yet. `record_recent`
    /// is set only when the destination was picked via **Browse…** — sibling,
    /// `PICKED`/`REJECTED`, and Recent picks are already listed in the menu
    /// and never enter the Recent list.
    pub(super) fn move_selected_to_folder(
        &mut self,
        clicked: &Path,
        dest_dir: &Path,
        ctx: &egui::Context,
        record_recent: bool,
    ) {
        self.transfer_selected_to_folder(
            clicked,
            dest_dir,
            ctx,
            SelectedTransferMode::Move,
            record_recent,
        );
    }

    /// Copies the multi-selection (or the single right-clicked file) to
    /// `dest_dir`, creating the folder first when it does not exist yet.
    /// Sources stay in place; their sidecars are copied alongside.
    /// `record_recent` follows the same Browse-only rule as the move action.
    pub(super) fn copy_selected_to_folder(
        &mut self,
        clicked: &Path,
        dest_dir: &Path,
        ctx: &egui::Context,
        record_recent: bool,
    ) {
        self.transfer_selected_to_folder(
            clicked,
            dest_dir,
            ctx,
            SelectedTransferMode::Copy,
            record_recent,
        );
    }

    fn transfer_selected_to_folder(
        &mut self,
        clicked: &Path,
        dest_dir: &Path,
        ctx: &egui::Context,
        mode: SelectedTransferMode,
        record_recent: bool,
    ) {
        let sources = resolve_selected_sources(self.tab(), clicked);
        if sources.is_empty() {
            return;
        }
        let total = sources.len();
        let outcome = transfer_files_to_folder(&sources, dest_dir, mode);
        let verb = match mode {
            SelectedTransferMode::Move => "Moved",
            SelectedTransferMode::Copy => "Copied",
        };

        // Remember Browse-picked destinations this feature actually
        // transferred images into (last 5, most-recent-first) for the Recent
        // section of the matching submenu. Sibling/`PICKED`/`REJECTED`/Recent
        // picks and no-op transfers (already there / missing / all failed)
        // are not recorded.
        // Persisted via the profile: `sync_user_profile` clones `profile` and
        // saves it on the dirty timer / on exit, so no app-side mirror is needed.
        if record_recent && outcome.transferred > 0 {
            match mode {
                SelectedTransferMode::Move => {
                    push_recent_folder(&mut self.profile.recent_move_folders, dest_dir)
                }
                SelectedTransferMode::Copy => {
                    push_recent_folder(&mut self.profile.recent_copy_folders, dest_dir)
                }
            }
            self.profile_dirty = true;
        }

        self.dir_tree_cache.remove(dest_dir);
        if let Some(parent) = dest_dir.parent() {
            self.dir_tree_cache.remove(parent);
        }
        if mode == SelectedTransferMode::Move {
            for src in &sources {
                if let Some(parent) = src.parent() {
                    self.dir_tree_cache.remove(parent);
                }
            }
        }

        // Rescan the current tab when transferred files can be visible in it:
        // for a move that includes files leaving a folder under the tab, for
        // a copy only files landing under the tab (sources are untouched).
        if outcome.transferred > 0
            && let Some(cur) = self.tab().folder.clone()
            && (dest_dir.starts_with(&cur)
                || (mode == SelectedTransferMode::Move
                    && sources
                        .iter()
                        .any(|s| s.parent().is_some_and(|p| p.starts_with(cur.as_path())))))
        {
            let idx = self.active_tab_idx;
            self.flush_tab_session(idx);
            self.start_scan_in_tab(idx, cur, ctx.clone());
        }

        let dest_name = dest_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_else(|| dest_dir.to_str().unwrap_or("folder"));
        let transferred = outcome.transferred;
        if outcome.failed > 0 && transferred == 0 {
            self.set_toast(
                outcome.first_error.unwrap_or_else(|| {
                    format!(
                        "Could not {} the selected file(s).",
                        verb.to_ascii_lowercase()
                    )
                }),
                true,
            );
        } else if outcome.failed > 0 {
            self.set_toast(
                format!(
                    "{verb} {transferred} of {total} file(s) to {dest_name}; {} failed: {}",
                    outcome.failed,
                    outcome.first_error.as_deref().unwrap_or("unknown error")
                ),
                true,
            );
        } else if transferred > 0 && outcome.skipped > 0 {
            self.set_toast(
                format!(
                    "{verb} {transferred} file(s) to {dest_name} ({} skipped)",
                    outcome.skipped
                ),
                false,
            );
        } else if transferred > 0 {
            self.set_toast(
                format!("{verb} {transferred} file(s) to {dest_name}"),
                false,
            );
        } else {
            self.set_toast(
                format!(
                    "No files {} — the selected file(s) are already in {dest_name} or missing.",
                    verb.to_ascii_lowercase()
                ),
                false,
            );
        }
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

        let moved = unique_transfer_path(&dest_dir, &dup);
        move_file_with_sidecars(&dup, &moved).unwrap();
        assert!(!dup.exists());
        assert!(moved.is_file());
        assert!(xmp_sidecar_path(&moved).is_file());
        assert!(sidecar_path_with_suffix(&moved, ".rawsuite-develop.json").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_files_creates_dest_skips_present_and_preserves_collisions() {
        let dir = make_temp_dir("move_selected");
        let src_dir = dir.join("Shoot");
        std::fs::create_dir_all(&src_dir).unwrap();
        let img1 = src_dir.join("IMG1.ARW");
        let img2 = src_dir.join("IMG2.ARW");
        std::fs::write(&img1, b"one").unwrap();
        std::fs::write(xmp_sidecar_path(&img1), b"<xmp/>").unwrap();
        std::fs::write(&img2, b"two").unwrap();

        // PICKED does not exist yet: it is created by the move, sidecars follow.
        let picked = src_dir.join("PICKED");
        assert!(!picked.exists());
        let outcome = transfer_files_to_folder(
            &[img1.clone(), img2.clone()],
            &picked,
            SelectedTransferMode::Move,
        );
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (2, 0, 0)
        );
        assert!(picked.join("IMG1.ARW").is_file());
        assert!(picked.join("IMG2.ARW").is_file());
        assert!(xmp_sidecar_path(&picked.join("IMG1.ARW")).is_file());
        assert!(!img1.exists());
        assert!(!xmp_sidecar_path(&img1).exists());

        // Already in the destination: skipped, not moved or duplicated.
        let outcome = transfer_files_to_folder(
            &[picked.join("IMG1.ARW")],
            &picked,
            SelectedTransferMode::Move,
        );
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (0, 1, 0)
        );
        assert!(picked.join("IMG1.ARW").is_file());

        // Missing source: skipped.
        let outcome = transfer_files_to_folder(
            &[src_dir.join("NOPE.ARW")],
            &picked,
            SelectedTransferMode::Move,
        );
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (0, 1, 0)
        );

        // Name collision in the destination: existing file kept, moved file suffixed.
        let other = dir.join("Other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("IMG1.ARW"), b"old").unwrap();
        let incoming = src_dir.join("IMG1.ARW");
        std::fs::write(&incoming, b"new").unwrap();
        let outcome = transfer_files_to_folder(&[incoming], &other, SelectedTransferMode::Move);
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (1, 0, 0)
        );
        assert_eq!(std::fs::read(other.join("IMG1.ARW")).unwrap(), b"old");
        assert_eq!(
            std::fs::read(other.join("IMG1 (copy).ARW")).unwrap(),
            b"new"
        );

        // Destination exists as a file: everything fails with an error.
        let dest_file = dir.join("not-a-dir");
        std::fs::write(&dest_file, b"x").unwrap();
        let outcome = transfer_files_to_folder(
            &[picked.join("IMG2.ARW")],
            &dest_file,
            SelectedTransferMode::Move,
        );
        assert_eq!((outcome.transferred, outcome.failed), (0, 1));
        assert!(outcome.first_error.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_files_keeps_sources_skips_present_and_preserves_collisions() {
        let dir = make_temp_dir("copy_selected");
        let src_dir = dir.join("Shoot");
        std::fs::create_dir_all(&src_dir).unwrap();
        let img1 = src_dir.join("IMG1.ARW");
        let img2 = src_dir.join("IMG2.ARW");
        std::fs::write(&img1, b"one").unwrap();
        std::fs::write(xmp_sidecar_path(&img1), b"<xmp/>").unwrap();
        std::fs::write(&img2, b"two").unwrap();

        // Destination does not exist yet: it is created, sources stay put,
        // names are kept as-is when free, and sidecars follow.
        let dest_dir = dir.join("Export");
        assert!(!dest_dir.exists());
        let outcome = transfer_files_to_folder(
            &[img1.clone(), img2.clone()],
            &dest_dir,
            SelectedTransferMode::Copy,
        );
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (2, 0, 0)
        );
        assert!(dest_dir.join("IMG1.ARW").is_file());
        assert!(dest_dir.join("IMG2.ARW").is_file());
        assert!(xmp_sidecar_path(&dest_dir.join("IMG1.ARW")).is_file());
        assert!(img1.is_file(), "copy leaves the source in place");
        assert!(img2.is_file(), "copy leaves the source in place");
        assert!(xmp_sidecar_path(&img1).is_file());

        // Already in the destination: skipped, not duplicated as "(copy)".
        let outcome = transfer_files_to_folder(
            &[dest_dir.join("IMG1.ARW")],
            &dest_dir,
            SelectedTransferMode::Copy,
        );
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (0, 1, 0)
        );
        assert!(!dest_dir.join("IMG1 (copy).ARW").exists());

        // Name collision in the destination: existing file kept, copied
        // file suffixed, source still kept.
        let other = dir.join("Other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("IMG1.ARW"), b"old").unwrap();
        let outcome = transfer_files_to_folder(
            std::slice::from_ref(&img1),
            &other,
            SelectedTransferMode::Copy,
        );
        assert_eq!(
            (outcome.transferred, outcome.skipped, outcome.failed),
            (1, 0, 0)
        );
        assert_eq!(std::fs::read(other.join("IMG1.ARW")).unwrap(), b"old");
        assert_eq!(std::fs::read(other.join("IMG1 (copy).ARW")).unwrap(), b"one");
        assert!(img1.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_selected_sources_uses_selection_only_for_participating_click() {
        let mut tab = FolderTab::new(1, None);
        let a = PathBuf::from("C:/photos/A.ARW");
        let b = PathBuf::from("C:/photos/B.ARW");
        let c = PathBuf::from("C:/photos/C.ARW");

        // No selection yet: only the clicked file is transferred.
        assert_eq!(resolve_selected_sources(&tab, &a), vec![a.clone()]);

        tab.selected_paths.insert(b.clone());
        tab.selected_paths.insert(a.clone());
        // Clicked file is in the selection: the whole (sorted) selection goes.
        assert_eq!(resolve_selected_sources(&tab, &a), vec![a.clone(), b.clone()]);
        // Clicked file outside the selection: only it is transferred.
        assert_eq!(resolve_selected_sources(&tab, &c), vec![c.clone()]);
    }
}
