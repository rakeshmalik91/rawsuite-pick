use eframe::egui;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) fn windows_clean_path(path: &Path) -> Option<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let s = abs.to_string_lossy();
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.into_owned()
    };
    let normalized = stripped.replace('/', "\\");
    Path::new(&normalized).is_absolute().then_some(normalized)
}

#[cfg(windows)]
pub(super) fn open_folder_in_explorer(dir: &Path) {
    let win_path = windows_clean_path(dir).unwrap_or_else(|| dir.to_string_lossy().replace('/', "\\"));
    let _ = std::process::Command::new("explorer")
        .arg(&win_path)
        .spawn();
}

#[cfg(not(windows))]
pub(super) fn open_folder_in_explorer(dir: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

#[cfg(windows)]
pub(super) fn reveal_file_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    use windows::core::HSTRING;

    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let win_path =
        windows_clean_path(&canonical).unwrap_or_else(|| canonical.to_string_lossy().replace('/', "\\"));

    let mut selected = false;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wide = HSTRING::from(&win_path);
        let pidl = ILCreateFromPathW(&wide);
        if !pidl.is_null() {
            if SHOpenFolderAndSelectItems(pidl, None, 0).is_ok() {
                selected = true;
            }
            ILFree(Some(pidl));
        }
    }

    if !selected {
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{win_path}\""))
            .spawn();
    }
}

#[cfg(not(windows))]
pub(super) fn reveal_file_in_explorer(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(parent) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}

pub(super) fn set_window_handle(frame: &eframe::Frame) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::HasWindowHandle;
        if let Ok(handle) = frame.window_handle()
            && let raw_window_handle::RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            macos_dnd::NATIVE_NS_VIEW.store(
                appkit.ns_view.as_ptr() as usize,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use raw_window_handle::HasWindowHandle;
        if let Ok(handle) = frame.window_handle() {
            let xid = match handle.as_raw() {
                raw_window_handle::RawWindowHandle::Xlib(x) => x.window as u32,
                raw_window_handle::RawWindowHandle::Xcb(x) => x.window.get(),
                _ => 0,
            };
            linux_dnd::NATIVE_X11_WINDOW.store(xid, std::sync::atomic::Ordering::Relaxed);
        }
    }
    #[cfg(windows)]
    let _ = frame;
}

#[cfg(windows)]
pub(super) fn maybe_start_external_file_drag(ctx: &egui::Context, paths: &[PathBuf]) -> bool {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::PtInRect;
    use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, OleInitialize};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetCursorPos, GetWindowRect, WindowFromPoint,
    };

    if paths.is_empty() || egui::DragAndDrop::payload::<PathBuf>(ctx).is_none() {
        return false;
    }

    let left_down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
    if !left_down {
        return false;
    }

    let outside_window = unsafe {
        let hwnd = GetActiveWindow();
        if hwnd.is_invalid() {
            false
        } else {
            let mut rect = RECT::default();
            let mut pt = POINT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok() && GetCursorPos(&mut pt).is_ok() {
                let outside_rect = !PtInRect(&rect, pt).as_bool();
                let under_pt = WindowFromPoint(pt);
                let over_other_window =
                    !under_pt.is_invalid() && GetAncestor(under_pt, GA_ROOT) != hwnd;
                outside_rect || over_other_window
            } else {
                false
            }
        }
    };
    if !outside_window {
        return false;
    }

    let clean_paths: Vec<String> = paths
        .iter()
        .filter(|p| p.is_file())
        .filter_map(|p| windows_clean_path(p))
        .collect();
    if clean_paths.is_empty() {
        return false;
    }

    egui::DragAndDrop::clear_payload(ctx);

    unsafe {
        let _ = OleInitialize(None);
        let data_object: windows::Win32::System::Com::IDataObject =
            ole_dnd::FileDropDataObject::new(clean_paths).into();
        let drop_source: windows::Win32::System::Ole::IDropSource =
            ole_dnd::FileDropSource.into();
        let mut effect = DROPEFFECT(0);
        let _ = DoDragDrop(&data_object, &drop_source, DROPEFFECT_COPY, &mut effect);
    }

    ctx.request_repaint();
    true
}

#[cfg(target_os = "macos")]
pub(super) fn maybe_start_external_file_drag(ctx: &egui::Context, paths: &[PathBuf]) -> bool {
    macos_dnd::maybe_start_external_file_drag(ctx, paths)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn maybe_start_external_file_drag(ctx: &egui::Context, paths: &[PathBuf]) -> bool {
    linux_dnd::maybe_start_external_file_drag(ctx, paths)
}

#[cfg(target_os = "macos")]
mod macos_dnd {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use eframe::egui;
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class};
    use objc2_app_kit::{
        NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
        NSDraggingSource, NSEvent, NSPasteboardWriting, NSView, NSWorkspace,
    };
    use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};

    pub(super) static NATIVE_NS_VIEW: AtomicUsize = AtomicUsize::new(0);

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "RawSuitePickFileDragSource"]
        struct FileDragSource;

        unsafe impl NSObjectProtocol for FileDragSource {}

        unsafe impl NSDraggingSource for FileDragSource {
            #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
            fn source_operation_mask(
                &self,
                _session: &NSDraggingSession,
                _context: NSDraggingContext,
            ) -> NSDragOperation {
                NSDragOperation::Copy
            }
        }
    );

    impl FileDragSource {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            unsafe { objc2::msg_send![Self::alloc(mtm), init] }
        }
    }

    pub(super) fn maybe_start_external_file_drag(ctx: &egui::Context, paths: &[PathBuf]) -> bool {
        if paths.is_empty() || egui::DragAndDrop::payload::<PathBuf>(ctx).is_none() {
            return false;
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            return false;
        }
        let view_ptr = NATIVE_NS_VIEW.load(Ordering::Relaxed);
        if view_ptr == 0 {
            return false;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let view: &NSView = unsafe { &*(view_ptr as *const NSView) };
        let Some(window) = view.window() else {
            return false;
        };
        let win_frame = window.frame();
        let mouse_loc = NSEvent::mouseLocation();
        let outside_rect = mouse_loc.x < win_frame.origin.x
            || mouse_loc.x > win_frame.origin.x + win_frame.size.width
            || mouse_loc.y < win_frame.origin.y
            || mouse_loc.y > win_frame.origin.y + win_frame.size.height;
        let pointer_outside = ctx.input(|i| i.pointer.latest_pos().is_none());
        if !outside_rect && !pointer_outside {
            return false;
        }

        let app = NSApplication::sharedApplication(mtm);
        let Some(event) = app.currentEvent() else {
            return false;
        };

        let pt_in_win = window.convertPointFromScreen(mouse_loc);
        let pt_in_view = view.convertPoint_fromView(pt_in_win, None);
        let workspace = NSWorkspace::sharedWorkspace();

        let mut dragging_items: Vec<Retained<NSDraggingItem>> = Vec::new();
        for path in paths.iter().filter(|p| p.is_file()) {
            let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
            let ns_path = NSString::from_str(&abs.to_string_lossy());
            let url = NSURL::fileURLWithPath(&ns_path);
            let writer: &ProtocolObject<dyn NSPasteboardWriting> = ProtocolObject::from_ref(&*url);
            let item =
                NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
            let icon = workspace.iconForFile(&ns_path);
            let frame_rect = NSRect::new(
                NSPoint::new(pt_in_view.x - 24.0, pt_in_view.y - 24.0),
                NSSize::new(48.0, 48.0),
            );
            unsafe {
                item.setDraggingFrame_contents(frame_rect, Some(&icon));
            }
            dragging_items.push(item);
        }
        if dragging_items.is_empty() {
            return false;
        }

        let items = NSArray::from_retained_slice(&dragging_items);
        let source = FileDragSource::new(mtm);
        let _session = view.beginDraggingSessionWithItems_event_source(
            &items,
            &event,
            ProtocolObject::from_ref(&*source),
        );
        egui::DragAndDrop::clear_payload(ctx);
        ctx.request_repaint();
        true
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux_dnd {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use eframe::egui;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, GrabMode,
        KeyButMask, PropMode, SelectionNotifyEvent, Window, WindowClass,
    };
    use x11rb::wrapper::ConnectionExt as _;

    pub(super) static NATIVE_X11_WINDOW: AtomicU32 = AtomicU32::new(0);

    fn intern(conn: &impl Connection, name: &[u8]) -> Option<Atom> {
        conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom)
    }

    fn file_uri(path: &Path) -> Option<String> {
        let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let bytes = abs.to_string_lossy();
        let mut out = String::from("file://");
        for b in bytes.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
                out.push(*b as char);
            } else {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
        Some(out)
    }

    fn build_payloads(paths: &[PathBuf]) -> Option<(Vec<u8>, Vec<u8>)> {
        let uris: Vec<String> = paths
            .iter()
            .filter(|p| p.is_file())
            .filter_map(|p| file_uri(p))
            .collect();
        if uris.is_empty() {
            return None;
        }
        let uri_list = format!("{}\r\n", uris.join("\r\n")).into_bytes();
        let gnome_copied = format!("copy\n{}", uris.join("\n")).into_bytes();
        Some((uri_list, gnome_copied))
    }

    fn send_xdnd_message(
        conn: &impl Connection,
        target: Window,
        msg_type: Atom,
        data: [u32; 5],
    ) {
        let ev = ClientMessageEvent::new(32, target, msg_type, data);
        let _ = conn.send_event(false, target, EventMask::NO_EVENT, ev);
        let _ = conn.flush();
    }

    fn xdnd_aware_version(conn: &impl Connection, win: Window, xdnd_aware: Atom) -> Option<u32> {
        let reply = conn
            .get_property(false, win, xdnd_aware, AtomEnum::ATOM, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        reply.value32()?.next()
    }

    fn find_xdnd_target(
        conn: &impl Connection,
        root: Window,
        xdnd_aware: Atom,
        ignore_win: Window,
    ) -> Window {
        let mut parent = root;
        for _ in 0..16 {
            let Ok(cookie) = conn.query_pointer(parent) else {
                break;
            };
            let Ok(reply) = cookie.reply() else {
                break;
            };
            let child = reply.child;
            if child == x11rb::NONE || child == ignore_win {
                break;
            }
            if xdnd_aware_version(conn, child, xdnd_aware).is_some() {
                return child;
            }
            parent = child;
        }
        0
    }

    pub(super) fn maybe_start_external_file_drag(ctx: &egui::Context, paths: &[PathBuf]) -> bool {
        if paths.is_empty() || egui::DragAndDrop::payload::<PathBuf>(ctx).is_none() {
            return false;
        }
        let x11_win = NATIVE_X11_WINDOW.load(Ordering::Relaxed);
        if x11_win == 0 {
            return false;
        }
        let Some((uri_list, gnome_copied)) = build_payloads(paths) else {
            return false;
        };
        let Ok((conn, screen_num)) = x11rb::connect(None) else {
            return false;
        };
        let root = conn.setup().roots[screen_num].root;

        let Some(qp) = conn.query_pointer(root).ok().and_then(|c| c.reply().ok()) else {
            return false;
        };
        if (qp.mask & KeyButMask::BUTTON1) == KeyButMask::from(0u16) {
            return false;
        }
        let outside = (|| -> Option<bool> {
            let geom = conn.get_geometry(x11_win).ok()?.reply().ok()?;
            let tr = conn
                .translate_coordinates(x11_win, root, 0, 0)
                .ok()?
                .reply()
                .ok()?;
            let outside_rect = qp.root_x < tr.dst_x
                || qp.root_y < tr.dst_y
                || qp.root_x >= tr.dst_x + geom.width as i16
                || qp.root_y >= tr.dst_y + geom.height as i16;
            Some(outside_rect || (qp.child != x11rb::NONE && qp.child != x11_win))
        })()
        .unwrap_or(false);
        if !outside {
            return false;
        }

        let (
            Some(xdnd_selection),
            Some(xdnd_aware),
            Some(xdnd_enter),
            Some(xdnd_position),
            Some(xdnd_status),
            Some(xdnd_leave),
            Some(xdnd_drop),
            Some(xdnd_finished),
            Some(xdnd_action_copy),
            Some(atom_uri_list),
            Some(atom_gnome_copied),
            Some(atom_utf8),
        ) = (
            intern(&conn, b"XdndSelection"),
            intern(&conn, b"XdndAware"),
            intern(&conn, b"XdndEnter"),
            intern(&conn, b"XdndPosition"),
            intern(&conn, b"XdndStatus"),
            intern(&conn, b"XdndLeave"),
            intern(&conn, b"XdndDrop"),
            intern(&conn, b"XdndFinished"),
            intern(&conn, b"XdndActionCopy"),
            intern(&conn, b"text/uri-list"),
            intern(&conn, b"x-special/gnome-copied-files"),
            intern(&conn, b"UTF8_STRING"),
        )
        else {
            return false;
        };

        let Ok(helper_win) = conn.generate_id() else {
            return false;
        };
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .event_mask(EventMask::PROPERTY_CHANGE);
        if conn
            .create_window(0, helper_win, root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &aux)
            .is_err()
        {
            return false;
        }
        let Some(grab) = conn
            .grab_pointer(
                true,
                root,
                EventMask::BUTTON_MOTION | EventMask::BUTTON_RELEASE,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                x11rb::NONE,
                x11rb::NONE,
                x11rb::CURRENT_TIME,
            )
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            let _ = conn.destroy_window(helper_win);
            return false;
        };
        if grab.status != x11rb::protocol::xproto::GrabStatus::SUCCESS {
            let _ = conn.destroy_window(helper_win);
            return false;
        }
        let _ = conn.set_selection_owner(helper_win, xdnd_selection, x11rb::CURRENT_TIME);
        let _ = conn.flush();

        let mut current_target: Window = 0;
        let mut target_accepts = false;
        let mut dropped = false;
        let mut drop_deadline: Option<Instant> = None;

        loop {
            if let Some(deadline) = drop_deadline
                && Instant::now() >= deadline
            {
                break;
            }
            let event = if drop_deadline.is_some() {
                match conn.poll_for_event() {
                    Ok(Some(ev)) => ev,
                    Ok(None) => {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(_) => break,
                }
            } else {
                match conn.wait_for_event() {
                    Ok(ev) => ev,
                    Err(_) => break,
                }
            };

            match event {
                Event::MotionNotify(ev) if !dropped => {
                    let target = find_xdnd_target(&conn, root, xdnd_aware, helper_win);
                    if target != current_target {
                        if current_target != 0 {
                            send_xdnd_message(
                                &conn,
                                current_target,
                                xdnd_leave,
                                [helper_win, 0, 0, 0, 0],
                            );
                        }
                        current_target = target;
                        target_accepts = false;
                        if current_target != 0 {
                            send_xdnd_message(
                                &conn,
                                current_target,
                                xdnd_enter,
                                [
                                    helper_win,
                                    5 << 24,
                                    atom_uri_list,
                                    atom_gnome_copied,
                                    atom_utf8,
                                ],
                            );
                        }
                    }
                    if current_target != 0 {
                        let packed_xy =
                            ((ev.root_x as u16 as u32) << 16) | (ev.root_y as u16 as u32);
                        send_xdnd_message(
                            &conn,
                            current_target,
                            xdnd_position,
                            [helper_win, 0, packed_xy, ev.time, xdnd_action_copy],
                        );
                    }
                }
                Event::ClientMessage(cm) => {
                    let d = cm.data.as_data32();
                    if cm.type_ == xdnd_status && d[0] == current_target {
                        target_accepts = (d[1] & 1) != 0;
                    } else if cm.type_ == xdnd_finished && dropped {
                        break;
                    }
                }
                Event::SelectionRequest(req) => {
                    let prop = if req.property == x11rb::NONE {
                        req.target
                    } else {
                        req.property
                    };
                    let bytes = if req.target == atom_gnome_copied {
                        Some(gnome_copied.as_slice())
                    } else if req.target == atom_uri_list || req.target == atom_utf8 {
                        Some(uri_list.as_slice())
                    } else {
                        None
                    };
                    let notify_prop = if let Some(data) = bytes {
                        let _ = conn.change_property8(
                            PropMode::REPLACE,
                            req.requestor,
                            prop,
                            req.target,
                            data,
                        );
                        prop
                    } else {
                        x11rb::NONE
                    };
                    let notify = SelectionNotifyEvent {
                        response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: req.time,
                        requestor: req.requestor,
                        selection: req.selection,
                        target: req.target,
                        property: notify_prop,
                    };
                    let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
                    let _ = conn.flush();
                }
                Event::ButtonRelease(ev) if !dropped => {
                    let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
                    let _ = conn.flush();
                    dropped = true;
                    if current_target != 0 && target_accepts {
                        send_xdnd_message(
                            &conn,
                            current_target,
                            xdnd_drop,
                            [helper_win, 0, ev.time, 0, 0],
                        );
                        drop_deadline = Some(Instant::now() + Duration::from_millis(500));
                    } else {
                        if current_target != 0 {
                            send_xdnd_message(
                                &conn,
                                current_target,
                                xdnd_leave,
                                [helper_win, 0, 0, 0, 0],
                            );
                        }
                        break;
                    }
                }
                _ => {}
            }
        }

        let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
        let _ = conn.destroy_window(helper_win);
        let _ = conn.flush();
        egui::DragAndDrop::clear_payload(ctx);
        ctx.request_repaint();
        true
    }
}

#[cfg(windows)]
pub(super) fn is_folder_context_menu_registered() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW};
    use windows::core::HSTRING;

    let subkey = HSTRING::from(r"Software\Classes\Directory\shell\RawSuitePick\command");
    let mut hkey = Default::default();
    let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, Some(0), KEY_READ, &mut hkey) }.is_ok();
    if ok {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
    }
    ok
}

#[cfg(not(windows))]
pub(super) fn is_folder_context_menu_registered() -> bool {
    false
}

#[cfg(windows)]
pub(super) fn set_folder_context_menu_registered(enable: bool) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW,
    };
    use windows::core::{HSTRING, PCWSTR};

    fn write_sz(subkey: &str, name: Option<&str>, val: &str) -> Result<(), String> {
        let key_w = HSTRING::from(subkey);
        let mut hkey = Default::default();
        let res = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &key_w,
                Some(0),
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        if res.is_err() {
            return Err(format!("Failed to create registry key '{subkey}': {res:?}"));
        }
        let wide: Vec<u16> = OsStr::new(val).encode_wide().chain(Some(0)).collect();
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
        let name_h = name.map(HSTRING::from);
        let name_pcwstr = name_h
            .as_ref()
            .map(|h| PCWSTR(h.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let set_res = unsafe { RegSetValueExW(hkey, name_pcwstr, Some(0), REG_SZ, Some(bytes)) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if set_res.is_err() {
            return Err(format!("Failed to write registry value in '{subkey}': {set_res:?}"));
        }
        Ok(())
    }

    let dir_key = r"Software\Classes\Directory\shell\RawSuitePick";
    let bg_key = r"Software\Classes\Directory\Background\shell\RawSuitePick";

    if enable {
        let exe = std::env::current_exe().map_err(|e| format!("Failed to locate executable: {e}"))?;
        let exe_str = windows_clean_path(&exe).unwrap_or_else(|| exe.to_string_lossy().replace('/', "\\"));
        let icon = format!("{exe_str},0");
        write_sz(dir_key, None, "Open with RawSuite Pick")?;
        write_sz(dir_key, Some("Icon"), &icon)?;
        write_sz(&format!(r"{dir_key}\command"), None, &format!("\"{exe_str}\" \"%1\""))?;
        write_sz(bg_key, None, "Open with RawSuite Pick")?;
        write_sz(bg_key, Some("Icon"), &icon)?;
        write_sz(&format!(r"{bg_key}\command"), None, &format!("\"{exe_str}\" \"%V\""))?;
    } else {
        for k in [dir_key, bg_key] {
            let kw = HSTRING::from(k);
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &kw);
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn set_folder_context_menu_registered(_enable: bool) -> Result<(), String> {
    Err("Windows Explorer context menu is only supported on Windows.".to_string())
}

/// File types offered for association with RawSuite: Pick, grouped by
/// category for the Settings file-type list and the MSI feature tree.
/// Mirrors the scanner's standard, RAW, and video extension lists in
/// `rawsuite-pick-io`. A selected extension both opens in RawSuite: Pick by
/// default and gets the "View in RawSuite: Pick" Explorer context menu.
pub(super) const STANDARD_IMAGE_EXTS: &[&str] = &[
    ".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".gif", ".webp", ".avif", ".heic", ".heif", ".bmp",
    ".dib", ".tif", ".tiff", ".jp2", ".j2k", ".jpf", ".jxl", ".tga", ".icb", ".vda", ".pcx",
    ".ppm", ".pgm", ".pbm", ".pnm", ".svg", ".svgz", ".ai", ".eps", ".pdf", ".cdr", ".wmf",
    ".emf", ".cgm", ".dxf", ".exr", ".hdr", ".rgbe", ".pfm", ".dpx", ".cin", ".dds", ".ktx",
    ".ktx2", ".psd", ".psb", ".xcf", ".afphoto", ".kra", ".clip", ".pdn", ".ora", ".cpt", ".ico",
    ".cur", ".icns", ".qoi", ".fits", ".fit", ".dcm", ".dicom",
];
pub(super) const RAW_IMAGE_EXTS: &[&str] = &[
    ".arw", ".cr2", ".cr3", ".crw", ".nef", ".nrw", ".raf", ".orf", ".ori", ".rw2", ".dng",
    ".gpr", ".pef", ".srw", ".erf", ".rwl", ".raw", ".sr2", ".srf", ".3fr", ".fff", ".iiq",
    ".kdc", ".dcr", ".k25", ".mef", ".mos", ".mrw", ".x3f",
];
pub(super) const VIDEO_EXTS: &[&str] = &[
    ".mp4", ".m4v", ".mov", ".mkv", ".avi", ".wmv", ".asf", ".webm", ".flv", ".f4v", ".mpg",
    ".mpeg", ".m2v", ".ts", ".m2ts", ".mts", ".vob", ".3gp", ".3g2", ".ogv", ".ogg", ".rm",
    ".rmvb", ".mxf", ".ari", ".r3d", ".braw", ".crm", ".nev",
];
pub(super) const FILE_TYPE_GROUPS: &[(&str, &[&str])] = &[
    ("Standard images", STANDARD_IMAGE_EXTS),
    ("RAW images", RAW_IMAGE_EXTS),
    ("Video", VIDEO_EXTS),
];

pub(super) fn all_supported_exts() -> Vec<&'static str> {
    FILE_TYPE_GROUPS
        .iter()
        .flat_map(|(_, exts)| exts.iter().copied())
        .collect()
}

#[cfg(windows)]
const PICK_PROG_ID: &str = "RawSuitePick";

#[cfg(windows)]
fn reg_write_sz(subkey: &str, name: Option<&str>, val: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    use windows::core::{HSTRING, PCWSTR};

    let key_w = HSTRING::from(subkey);
    let mut hkey = Default::default();
    let res = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &key_w,
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if res.is_err() {
        return Err(format!("Failed to create registry key '{subkey}': {res:?}"));
    }
    let wide: Vec<u16> = OsStr::new(val).encode_wide().chain(Some(0)).collect();
    let bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    let name_h = name.map(HSTRING::from);
    let name_pcwstr = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    let set_res = unsafe { RegSetValueExW(hkey, name_pcwstr, Some(0), REG_SZ, Some(bytes)) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if set_res.is_err() {
        return Err(format!(
            "Failed to write registry value in '{subkey}': {set_res:?}"
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn reg_read_sz(subkey: &str, name: Option<&str>) -> Option<String> {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::{HSTRING, PCWSTR};

    let key_w = HSTRING::from(subkey);
    let mut hkey = Default::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key_w, Some(0), KEY_READ, &mut hkey) }.is_err() {
        return None;
    }
    let name_h = name.map(HSTRING::from);
    let name_pcwstr = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    let mut value_type = REG_SZ;
    let mut byte_count: u32 = 0;
    let size_res = unsafe {
        RegQueryValueExW(
            hkey,
            name_pcwstr,
            None,
            Some(&mut value_type),
            None,
            Some(&mut byte_count),
        )
    };
    let result = if size_res.is_ok() && byte_count >= 2 && value_type == REG_SZ {
        let mut bytes = vec![0u8; byte_count as usize];
        let query_res = unsafe {
            RegQueryValueExW(
                hkey,
                name_pcwstr,
                None,
                Some(&mut value_type),
                Some(bytes.as_mut_ptr()),
                Some(&mut byte_count),
            )
        };
        if query_res.is_ok() {
            let mut units: Vec<u16> = Vec::new();
            let mut index = 0;
            while index + 1 < bytes.len() {
                let unit = u16::from_le_bytes([bytes[index], bytes[index + 1]]);
                if unit == 0 {
                    break;
                }
                units.push(unit);
                index += 2;
            }
            Some(String::from_utf16_lossy(&units))
        } else {
            None
        }
    } else {
        None
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    result
}

#[cfg(windows)]
fn reg_delete_tree(subkey: &str) {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    use windows::core::HSTRING;

    let kw = HSTRING::from(subkey);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &kw);
    }
}

#[cfg(windows)]
fn reg_delete_value(subkey: &str, name: &str) {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_WRITE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    };
    use windows::core::HSTRING;

    let key_w = HSTRING::from(subkey);
    let mut hkey = Default::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key_w, Some(0), KEY_WRITE, &mut hkey) }.is_ok() {
        let name_h = HSTRING::from(name);
        unsafe {
            let _ = RegDeleteValueW(hkey, &name_h);
            let _ = RegCloseKey(hkey);
        }
    }
}

#[cfg(windows)]
fn notify_shell_assoc_changed() {
    use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

#[cfg(windows)]
fn current_exe_string() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Failed to locate executable: {e}"))?;
    Ok(windows_clean_path(&exe).unwrap_or_else(|| exe.to_string_lossy().replace('/', "\\")))
}

/// Applies the user's file-type selection for the current user (no admin
/// needed): selected extensions open in RawSuite: Pick by default and get
/// the "View in RawSuite: Pick" context-menu entry; unselected ones have
/// both removed (extension defaults are only removed when still pointing
/// at RawSuite: Pick).
#[cfg(windows)]
pub(super) fn apply_file_type_selection(selected: &[String]) -> Result<(), String> {
    let selected_set: std::collections::HashSet<&str> =
        selected.iter().map(|ext| ext.as_str()).collect();
    let exe_str = current_exe_string()?;
    let icon = format!("{exe_str},0");
    let cmd = format!("\"{exe_str}\" \"%1\"");
    let prog_key = format!(r"Software\Classes\{PICK_PROG_ID}");
    let capabilities = format!(r"Software\{PICK_PROG_ID}\Capabilities");
    let app_key = r"Software\Classes\Applications\rawsuite-pick.exe";

    if selected.is_empty() {
        for ext in all_supported_exts() {
            set_ext_integration(ext, false, &icon, &cmd)?;
        }
        reg_delete_tree(&prog_key);
        reg_delete_tree(app_key);
        reg_delete_tree(&format!(r"Software\{PICK_PROG_ID}"));
        reg_delete_value(r"Software\RegisteredApplications", PICK_PROG_ID);
    } else {
        reg_write_sz(&prog_key, None, "RawSuite: Pick")?;
        reg_write_sz(&prog_key, Some("FriendlyTypeName"), "RawSuite: Pick Image")?;
        reg_write_sz(&format!(r"{prog_key}\DefaultIcon"), None, &icon)?;
        reg_write_sz(
            &format!(r"{prog_key}\shell\open"),
            Some("FriendlyAppName"),
            "RawSuite: Pick",
        )?;
        reg_write_sz(&format!(r"{prog_key}\shell\open\command"), None, &cmd)?;

        reg_write_sz(app_key, Some("FriendlyAppName"), "RawSuite: Pick")?;
        reg_write_sz(&format!(r"{app_key}\DefaultIcon"), None, &icon)?;
        reg_write_sz(&format!(r"{app_key}\shell\open\command"), None, &cmd)?;

        reg_write_sz(&capabilities, Some("ApplicationName"), "RawSuite: Pick")?;
        reg_write_sz(
            &capabilities,
            Some("ApplicationDescription"),
            "Ultra-fast GPU-accelerated RAW & image culling",
        )?;
        reg_write_sz(
            r"Software\RegisteredApplications",
            Some(PICK_PROG_ID),
            &capabilities,
        )?;
        for ext in all_supported_exts() {
            set_ext_integration(ext, selected_set.contains(ext), &icon, &cmd)?;
        }
    }
    notify_shell_assoc_changed();
    Ok(())
}

pub(super) fn open_windows_default_apps() -> Result<(), String> {
    #[cfg(windows)]
    {
        open::that("ms-settings:defaultapps")
            .map_err(|error| format!("Could not open Windows Default Apps: {error}"))
    }
    #[cfg(not(windows))]
    {
        Err("Windows Default Apps is only supported on Windows.".to_string())
    }
}

#[cfg(not(windows))]
pub(super) fn apply_file_type_selection(_selected: &[String]) -> Result<(), String> {
    Err("File associations are only supported on Windows.".to_string())
}

#[cfg(windows)]
fn set_ext_integration(
    ext: &str,
    enable: bool,
    icon: &str,
    cmd: &str,
) -> Result<(), String> {
    let capabilities = format!(r"Software\{PICK_PROG_ID}\Capabilities\FileAssociations");
    let supported_types = r"Software\Classes\Applications\rawsuite-pick.exe\SupportedTypes";
    let ctx_base =
        format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\RawSuitePickView");
    if enable {
        reg_write_sz(&capabilities, Some(ext), PICK_PROG_ID)?;
        reg_write_sz(supported_types, Some(ext), "")?;
        reg_write_sz(&format!(r"Software\Classes\{ext}"), None, PICK_PROG_ID)?;
        reg_write_sz(
            &format!(r"Software\Classes\{ext}\OpenWithProgids"),
            Some(PICK_PROG_ID),
            "",
        )?;
        reg_write_sz(&ctx_base, None, "View in RawSuite: Pick")?;
        reg_write_sz(&ctx_base, Some("Icon"), icon)?;
        reg_write_sz(&format!(r"{ctx_base}\command"), None, cmd)?;
    } else {
        if reg_read_sz(&format!(r"Software\Classes\{ext}"), None).as_deref() == Some(PICK_PROG_ID)
        {
            reg_delete_value(&format!(r"Software\Classes\{ext}"), "");
        }
        reg_delete_value(
            &format!(r"Software\Classes\{ext}\OpenWithProgids"),
            PICK_PROG_ID,
        );
        reg_delete_value(supported_types, ext);
        reg_delete_value(&capabilities, ext);
        reg_delete_tree(&ctx_base);
    }
    Ok(())
}

#[cfg(windows)]
mod ole_dnd {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
        E_NOTIMPL, GlobalFree, HGLOBAL, S_FALSE, S_OK,
    };
    use windows::Win32::System::Com::{
        DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
        IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Memory::{
        GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT, IDropSource, IDropSource_Impl};
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Shell::DROPFILES;
    use windows_core::{BOOL, HRESULT, Result, implement};

    fn hdrop_format() -> FORMATETC {
        FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        }
    }

    fn matches_hdrop(fmt: &FORMATETC) -> bool {
        fmt.cfFormat == CF_HDROP.0
            && (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) != 0
            && (fmt.dwAspect == DVASPECT_CONTENT.0 || fmt.dwAspect == 0)
    }

    unsafe fn build_hdrop_global(paths: &[String]) -> Result<HGLOBAL> {
        let mut wide_chars: Vec<u16> = Vec::new();
        for p in paths {
            wide_chars.extend(OsStr::new(p).encode_wide());
            wide_chars.push(0);
        }
        wide_chars.push(0);

        let header_bytes = std::mem::size_of::<DROPFILES>();
        let total_bytes = header_bytes + wide_chars.len() * std::mem::size_of::<u16>();
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)? };
        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            let _ = unsafe { GlobalFree(Some(hglobal)) };
            return Err(windows::core::Error::from_thread());
        }

        unsafe {
            let df = ptr as *mut DROPFILES;
            (*df).pFiles = header_bytes as u32;
            (*df).fWide = BOOL(1);
            let data_ptr = (ptr as *mut u8).add(header_bytes) as *mut u16;
            std::ptr::copy_nonoverlapping(wide_chars.as_ptr(), data_ptr, wide_chars.len());
            let _ = GlobalUnlock(hglobal);
        }

        Ok(hglobal)
    }

    #[implement(IDataObject)]
    pub struct FileDropDataObject {
        paths: Vec<String>,
    }

    impl FileDropDataObject {
        pub fn new(paths: Vec<String>) -> Self {
            Self { paths }
        }
    }

    impl IDataObject_Impl for FileDropDataObject_Impl {
        fn GetData(&self, pformatetcin: *const FORMATETC) -> Result<STGMEDIUM> {
            let Some(fmt) = (unsafe { pformatetcin.as_ref() }) else {
                return Err(DV_E_FORMATETC.into());
            };
            if !matches_hdrop(fmt) {
                return Err(DV_E_FORMATETC.into());
            }
            let hglobal = unsafe { build_hdrop_global(&self.paths)? };
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: hglobal },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            })
        }

        fn GetDataHere(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *mut STGMEDIUM,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
            let Some(fmt) = (unsafe { pformatetc.as_ref() }) else {
                return DV_E_FORMATETC;
            };
            if matches_hdrop(fmt) {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }

        fn GetCanonicalFormatEtc(
            &self,
            _pformatectin: *const FORMATETC,
            pformatetcout: *mut FORMATETC,
        ) -> HRESULT {
            if let Some(out) = unsafe { pformatetcout.as_mut() } {
                *out = FORMATETC::default();
            }
            E_NOTIMPL
        }

        fn SetData(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *const STGMEDIUM,
            _frelease: BOOL,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumFormatEtc(&self, dwdirection: u32) -> Result<IEnumFORMATETC> {
            if dwdirection != DATADIR_GET.0 as u32 {
                return Err(E_NOTIMPL.into());
            }
            Ok(FormatEtcEnum::new(0).into())
        }

        fn DAdvise(
            &self,
            _pformatetc: *const FORMATETC,
            _advf: u32,
            _padvsink: windows::core::Ref<'_, IAdviseSink>,
        ) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }

        fn DUnadvise(&self, _dwconnection: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    #[implement(IEnumFORMATETC)]
    struct FormatEtcEnum {
        index: AtomicU32,
    }

    impl FormatEtcEnum {
        fn new(index: u32) -> Self {
            Self {
                index: AtomicU32::new(index),
            }
        }
    }

    impl IEnumFORMATETC_Impl for FormatEtcEnum_Impl {
        fn Next(
            &self,
            celt: u32,
            rgelt: *mut FORMATETC,
            pceltfetched: *mut u32,
        ) -> HRESULT {
            if rgelt.is_null() {
                return windows::Win32::Foundation::E_POINTER;
            }
            let idx = self.index.load(Ordering::Relaxed);
            if idx == 0 && celt >= 1 {
                unsafe {
                    *rgelt = hdrop_format();
                    if !pceltfetched.is_null() {
                        *pceltfetched = 1;
                    }
                }
                self.index.store(1, Ordering::Relaxed);
                if celt == 1 { S_OK } else { S_FALSE }
            } else {
                if !pceltfetched.is_null() {
                    unsafe {
                        *pceltfetched = 0;
                    }
                }
                S_FALSE
            }
        }

        fn Skip(&self, celt: u32) -> Result<()> {
            let cur = self.index.load(Ordering::Relaxed);
            let next = cur.saturating_add(celt).min(1);
            self.index.store(next, Ordering::Relaxed);
            if next == 1 && cur.saturating_add(celt) > 1 {
                Err(S_FALSE.into())
            } else {
                Ok(())
            }
        }

        fn Reset(&self) -> Result<()> {
            self.index.store(0, Ordering::Relaxed);
            Ok(())
        }

        fn Clone(&self) -> Result<IEnumFORMATETC> {
            Ok(FormatEtcEnum::new(self.index.load(Ordering::Relaxed)).into())
        }
    }

    #[implement(IDropSource)]
    pub struct FileDropSource;

    impl IDropSource_Impl for FileDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
                return DRAGDROP_S_DROP;
            }
            S_OK
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn registry_sz_roundtrip_and_cleanup() {
        let root = format!(r"Software\RawSuitePickTest_{}", std::process::id());
        let child = format!(r"{root}\Capabilities\FileAssociations");
        reg_delete_tree(&root);

        reg_write_sz(&root, None, "RawSuite: Pick").expect("write default value");
        reg_write_sz(&child, Some(".arw"), PICK_PROG_ID).expect("write named value");

        assert_eq!(reg_read_sz(&root, None).as_deref(), Some("RawSuite: Pick"));
        assert_eq!(reg_read_sz(&child, Some(".arw")).as_deref(), Some(PICK_PROG_ID));

        reg_delete_value(&child, ".arw");
        assert_eq!(reg_read_sz(&child, Some(".arw")), None);

        reg_delete_tree(&root);
        assert_eq!(reg_read_sz(&root, None), None);
    }
}
