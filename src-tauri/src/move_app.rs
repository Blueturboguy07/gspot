//! macOS: "Move to Applications" (GSpot 0.2.9; the owner approved this prompt for cue on Dec 12 2026).
//!
//! A Mac copy that is not in an Applications folder cannot always update itself. Seen on a clean
//! cloud Mac, 0.2.7 to 0.2.8 (Dec 12 2026):
//! - run from the opened disk image: "Read-only file system (os error 30)";
//! - run from a copy that Finder did not make (from a zip, a script): macOS runs it from a
//!   read-only App Translocation folder, the same error;
//! - a copy that Finder made in Downloads updates in place.
//!
//! So when GSpot runs from any folder other than Applications, it offers to move itself there,
//! once per start, with "Not now". The move copies the app to /Applications (or ~/Applications
//! when this user cannot write /Applications), removes the copy's download flag (the person
//! already answered macOS's "Open" question for this app), puts the old copy in the Trash when it
//! can (a disk image is ejected instead), and starts GSpot again from Applications.
//! The sign-in stays: the publik key and the settings are in ~/Library/Application Support, not in
//! the app. The Accessibility permission stays: macOS keeps it for the same signed app, not for a
//! folder (checked on a cloud Mac: trusted after the move, no new question).
//!
//! `GSPOT_NO_MOVE_PROMPT=1` turns the prompt off (CI and tests that run the app from a build folder).

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::AppHandle;

pub const NO_PROMPT_ENV: &str = "GSPOT_NO_MOVE_PROMPT";
const APP_DIR_NAME: &str = "GSpot.app";

pub const TITLE: &str = "Move GSpot to Applications?";
pub const MOVE: &str = "Move to Applications";
pub const NOT_NOW: &str = "Not now";

/// The prompt was shown at this start (the automatic update check then does not ask again).
static OFFERED: AtomicBool = AtomicBool::new(false);
/// A move question is on screen.
static ASKING: AtomicBool = AtomicBool::new(false);

/// Where this copy of GSpot runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// The bundle that runs (with App Translocation: the read-only copy that macOS made).
    pub bundle: PathBuf,
    /// The bundle the person opened (the same path unless macOS translocated it).
    pub original: PathBuf,
    pub translocated: bool,
    /// Writes next to the bundle fail with "Read-only file system" (a disk image, App Translocation).
    pub read_only: bool,
}

/// True for a path in /Applications or ~/Applications (also in a subfolder of them).
pub fn in_applications(p: &Path, home: &Path) -> bool {
    p.starts_with("/Applications") || p.starts_with(home.join("Applications"))
}

pub fn is_translocated(p: &Path) -> bool {
    p.components().any(|c| c.as_os_str() == "AppTranslocation")
}

/// The disk image volume of a path: /Volumes/<name>/... gives /Volumes/<name>.
pub fn volume_of(p: &Path) -> Option<PathBuf> {
    let mut c = p.components();
    match (c.next(), c.next(), c.next()) {
        (Some(Component::RootDir), Some(v), Some(Component::Normal(name))) if v.as_os_str() == "Volumes" => {
            Some(Path::new("/Volumes").join(name))
        }
        _ => None,
    }
}

/// True when the prompt is offered at this start.
pub fn should_offer(place: Option<&Place>, home: &Path, prompt_off: bool) -> bool {
    !prompt_off && place.is_some_and(|p| p.translocated || !in_applications(&p.original, home))
}

/// Where the move puts the app. A copy that macOS translocated out of an Applications folder
/// stays where the person put it (only its download flag goes).
pub fn destination(place: &Place, home: &Path, system_applications_writable: bool) -> PathBuf {
    if in_applications(&place.original, home) {
        return place.original.clone();
    }
    let dir = if system_applications_writable { PathBuf::from("/Applications") } else { home.join("Applications") };
    dir.join(APP_DIR_NAME)
}

/// "0.2.9" gives (0, 2, 9).
pub fn version_tuple(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.trim().split(['.', '-', '+']).map(|s| s.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// True when the copy already in Applications is this version or newer: keep it, do not copy.
pub fn keep_existing(existing: Option<&str>, ours: &str) -> bool {
    match (existing.and_then(version_tuple), version_tuple(ours)) {
        (Some(e), Some(o)) => e >= o,
        _ => false,
    }
}

pub fn prompt_text(place: &Place) -> String {
    let why = if place.read_only {
        "GSpot runs from the disk image or from a temporary copy that macOS made. From there, GSpot cannot update itself."
    } else {
        "GSpot runs from a folder that is not Applications."
    };
    format!(
        "{why}\n\nMove GSpot to your Applications folder? GSpot then starts again from there. \
         Your sign-in stays, and macOS keeps GSpot's Accessibility permission."
    )
}

/// The update message for a copy that cannot update where it runs.
pub fn update_blocked_text(version: &str) -> String {
    format!(
        "GSpot {version} is ready, but GSpot cannot update itself from the disk image or from a \
         temporary copy that macOS made.\n\nMove GSpot to your Applications folder. Then GSpot \
         updates itself."
    )
}

/// An install error that means "this place cannot be written".
pub fn is_read_only_error(e: &str) -> bool {
    e.contains("os error 30") || e.contains("Read-only file system")
}

pub fn prompt_off() -> bool {
    std::env::var(NO_PROMPT_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

pub fn offered_this_start() -> bool {
    OFFERED.load(Ordering::SeqCst)
}

/// The place of this copy, or None when it does not run from an .app bundle (a dev build).
#[cfg(target_os = "macos")]
pub fn current() -> Option<Place> {
    let exe = std::env::current_exe().ok()?;
    // .../GSpot.app/Contents/MacOS/<binary>
    let bundle = exe.ancestors().nth(3)?.to_path_buf();
    if !bundle.extension().is_some_and(|e| e == "app") {
        return None;
    }
    let translocated = is_translocated(&bundle);
    let original = if translocated { mac::original_path(&bundle).unwrap_or_else(|| bundle.clone()) } else { bundle.clone() };
    let read_only = translocated || bundle.parent().is_some_and(mac::read_only);
    Some(Place { bundle, original, translocated, read_only })
}

#[cfg(not(target_os = "macos"))]
pub fn current() -> Option<Place> {
    None
}

/// At start: offer the move once, when this copy does not run from Applications.
pub fn offer_at_start(app: &AppHandle) {
    let place = current();
    let home = dirs::home_dir().unwrap_or_default();
    if !should_offer(place.as_ref(), &home, prompt_off()) {
        return;
    }
    let Some(place) = place else { return };
    log::info!("move to Applications: GSpot runs from {} (read-only: {})", place.original.display(), place.read_only);
    OFFERED.store(true, Ordering::SeqCst);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // After the sign-in window, so the question is in front of it.
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        ask(&app, place.clone(), prompt_text(&place), TITLE, NOT_NOW);
    });
}

/// The update question of a copy that cannot update where it runs: move, or later.
pub fn ask_for_update(app: &AppHandle, version: &str) {
    match current() {
        Some(place) => ask(app, place, update_blocked_text(version), "GSpot update", "Later"),
        None => log::warn!("move to Applications: GSpot does not run from an app bundle"),
    }
}

fn ask(app: &AppHandle, place: Place, text: String, title: &str, no: &str) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = app.clone();
    app.dialog()
        .message(text)
        .title(title)
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(MOVE.into(), no.into()))
        .show(move |yes| {
            ASKING.store(false, Ordering::SeqCst);
            if !yes {
                log::info!("move to Applications: not now");
                return;
            }
            if let Err(e) = move_and_restart(&handle, &place) {
                log::error!("move to Applications failed: {e}");
                handle
                    .dialog()
                    .message(format!(
                        "GSpot could not move itself to Applications.\n\n{e}\n\nYou can drag GSpot into the Applications folder in Finder."
                    ))
                    .title(TITLE)
                    .kind(MessageDialogKind::Error)
                    .show(|_| {});
            }
        });
}

#[cfg(target_os = "macos")]
fn move_and_restart(app: &AppHandle, place: &Place) -> Result<(), String> {
    use std::process::Command;
    let home = dirs::home_dir().ok_or("no home folder")?;
    let dest = destination(place, &home, mac::writable(Path::new("/Applications")));
    let ours = app.package_info().version.to_string();
    if dest != place.original {
        let dir = dest.parent().ok_or("no Applications folder")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let existing = mac::bundle_version(&dest);
        if keep_existing(existing.as_deref(), &ours) {
            log::info!("move to Applications: {} is {} already; GSpot opens it", dest.display(), existing.unwrap_or_default());
        } else {
            // An older copy in Applications is replaced; it comes back if the copy fails.
            let old = dir.join(format!(".GSpot-replaced-{}.app", std::process::id()));
            let had_old = dest.exists();
            if had_old {
                std::fs::rename(&dest, &old).map_err(|e| format!("{}: {e}", dest.display()))?;
            }
            // ditto keeps the code signature, links and attributes of the bundle.
            let copied = Command::new("/usr/bin/ditto").arg(&place.bundle).arg(&dest).status();
            if !copied.as_ref().is_ok_and(|s| s.success()) {
                let _ = std::fs::remove_dir_all(&dest);
                if had_old {
                    let _ = std::fs::rename(&old, &dest);
                }
                return Err(format!("the copy to {} failed ({copied:?})", dest.display()));
            }
            if had_old {
                let _ = std::fs::remove_dir_all(&old);
            }
        }
    }
    // The person answered macOS's "Open" question for this app already. Without the download flag
    // macOS opens the copy in place (no App Translocation), so the updater can replace it.
    let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&dest).status();
    // The old copy goes to the Trash when it is not on a disk image and not the destination.
    if place.original != dest
        && !is_translocated(&place.original)
        && volume_of(&place.original).is_none()
        && place.original.parent().is_some_and(mac::writable)
    {
        match mac::trash(&place.original) {
            Ok(()) => log::info!("move to Applications: {} is in the Trash", place.original.display()),
            Err(e) => log::warn!("move to Applications: the old copy stays at {}: {e}", place.original.display()),
        }
    }
    let volume = volume_of(&place.original).or_else(|| volume_of(&place.bundle)).map(|v| v.display().to_string()).unwrap_or_default();
    // Waits until this process is gone, ejects the disk image, then opens GSpot from Applications.
    let script = r#"i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done
[ -n "$3" ] && /usr/bin/hdiutil detach "$3" -quiet
/usr/bin/open "$2""#;
    Command::new("/bin/sh")
        .args(["-c", script, "gspot-move"])
        .arg(std::process::id().to_string())
        .arg(&dest)
        .arg(&volume)
        .spawn()
        .map_err(|e| format!("could not start GSpot again: {e}"))?;
    log::info!("move to Applications: done, GSpot starts again from {}", dest.display());
    app.exit(0);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn move_and_restart(_app: &AppHandle, _place: &Place) -> Result<(), String> {
    Err("only on macOS".into())
}

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation::base::TCFType;
    use core_foundation::url::{CFURLRef, CFURL};
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    extern "C" {
        fn access(path: *const c_char, mode: c_int) -> c_int;
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    const W_OK: c_int = 2;
    const RTLD_LAZY: c_int = 1;
    const EROFS: i32 = 30;

    fn access_w(p: &Path) -> Result<(), i32> {
        let c = CString::new(p.as_os_str().as_bytes()).map_err(|_| 0)?;
        if unsafe { access(c.as_ptr(), W_OK) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
        }
    }

    pub fn writable(p: &Path) -> bool {
        access_w(p).is_ok()
    }

    /// The folder is on a read-only volume (a disk image, App Translocation).
    pub fn read_only(p: &Path) -> bool {
        access_w(p) == Err(EROFS)
    }

    /// The path the person opened, for a bundle that macOS translocated (Security framework,
    /// SecTranslocateCreateOriginalPathForURL, the call that LetsMove and Electron use).
    pub fn original_path(bundle: &Path) -> Option<PathBuf> {
        type Original = unsafe extern "C" fn(CFURLRef, *mut *const c_void) -> CFURLRef;
        let lib = CString::new("/System/Library/Frameworks/Security.framework/Security").ok()?;
        let sym = CString::new("SecTranslocateCreateOriginalPathForURL").ok()?;
        let handle = unsafe { dlopen(lib.as_ptr(), RTLD_LAZY) };
        if handle.is_null() {
            return None;
        }
        let f = unsafe { dlsym(handle, sym.as_ptr()) };
        if f.is_null() {
            return None;
        }
        let f: Original = unsafe { std::mem::transmute(f) };
        let url = CFURL::from_path(bundle, true)?;
        let out = unsafe { f(url.as_concrete_TypeRef(), std::ptr::null_mut()) };
        if out.is_null() {
            return None;
        }
        unsafe { CFURL::wrap_under_create_rule(out) }.to_path()
    }

    /// CFBundleShortVersionString of an app bundle.
    pub fn bundle_version(app: &Path) -> Option<String> {
        let out = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist"))
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Into the Trash (NSFileManager; no Finder automation question).
    pub fn trash(p: &Path) -> Result<(), String> {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|e| e.localizedDescription().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(bundle: &str, original: &str, read_only: bool) -> Place {
        Place {
            bundle: bundle.into(),
            original: original.into(),
            translocated: is_translocated(Path::new(bundle)),
            read_only,
        }
    }
    const HOME: &str = "/Users/ann";
    const TRANSLOCATED: &str = "/private/var/folders/x/T/AppTranslocation/1397F3C7/d/GSpot.app";

    #[test]
    fn the_prompt_is_offered_outside_applications_and_for_a_translocated_copy() {
        let home = Path::new(HOME);
        // The opened disk image, a Finder copy in Downloads, a zip copy that macOS translocated.
        assert!(should_offer(Some(&place("/Volumes/GSpot/GSpot.app", "/Volumes/GSpot/GSpot.app", true)), home, false));
        assert!(should_offer(Some(&place("/Users/ann/Downloads/GSpot.app", "/Users/ann/Downloads/GSpot.app", false)), home, false));
        assert!(should_offer(Some(&place(TRANSLOCATED, "/Users/ann/Downloads/GSpot.app", true)), home, false));
        // Copied into /Applications by a script: translocated, so it cannot update either.
        assert!(should_offer(Some(&place(TRANSLOCATED, "/Applications/GSpot.app", true)), home, false));
        // Not offered: in Applications, in ~/Applications, a dev build, or turned off.
        assert!(!should_offer(Some(&place("/Applications/GSpot.app", "/Applications/GSpot.app", false)), home, false));
        assert!(!should_offer(Some(&place("/Users/ann/Applications/GSpot.app", "/Users/ann/Applications/GSpot.app", false)), home, false));
        assert!(!should_offer(None, home, false));
        assert!(!should_offer(Some(&place("/Volumes/GSpot/GSpot.app", "/Volumes/GSpot/GSpot.app", true)), home, true));
        assert!(!in_applications(Path::new("/ApplicationsOld/GSpot.app"), home));
    }

    #[test]
    fn the_move_goes_to_applications_or_to_the_home_applications_folder() {
        let home = Path::new(HOME);
        let dmg = place("/Volumes/GSpot/GSpot.app", "/Volumes/GSpot/GSpot.app", true);
        assert_eq!(destination(&dmg, home, true), PathBuf::from("/Applications/GSpot.app"));
        assert_eq!(destination(&dmg, home, false), PathBuf::from("/Users/ann/Applications/GSpot.app"));
        // A renamed copy still becomes GSpot.app.
        let renamed = place("/Users/ann/Downloads/GSpot 2.app", "/Users/ann/Downloads/GSpot 2.app", false);
        assert_eq!(destination(&renamed, home, true), PathBuf::from("/Applications/GSpot.app"));
        // Translocated out of /Applications: it stays there.
        let script_copy = place(TRANSLOCATED, "/Applications/GSpot.app", true);
        assert_eq!(destination(&script_copy, home, true), PathBuf::from("/Applications/GSpot.app"));
    }

    #[test]
    fn a_newer_or_equal_copy_in_applications_is_kept() {
        assert!(keep_existing(Some("0.2.9"), "0.2.9"));
        assert!(keep_existing(Some("0.2.10"), "0.2.9"));
        assert!(!keep_existing(Some("0.2.8"), "0.2.9"));
        assert!(!keep_existing(None, "0.2.9"));
        assert!(!keep_existing(Some("junk"), "0.2.9"));
        assert_eq!(version_tuple("1.2.3-beta"), Some((1, 2, 3)));
    }

    #[test]
    fn disk_image_volumes_and_translocation_are_found() {
        assert_eq!(volume_of(Path::new("/Volumes/GSpot/GSpot.app")), Some(PathBuf::from("/Volumes/GSpot")));
        assert_eq!(volume_of(Path::new("/Volumes/GSpot 1/GSpot.app")), Some(PathBuf::from("/Volumes/GSpot 1")));
        assert_eq!(volume_of(Path::new("/Applications/GSpot.app")), None);
        assert!(is_translocated(Path::new(TRANSLOCATED)));
        assert!(!is_translocated(Path::new("/Applications/GSpot.app")));
    }

    #[test]
    fn the_texts_name_applications_and_the_read_only_error_is_recognized() {
        let ro = prompt_text(&place("/Volumes/GSpot/GSpot.app", "/Volumes/GSpot/GSpot.app", true));
        assert!(ro.contains("cannot update itself") && ro.contains("Applications folder") && ro.contains("sign-in stays"));
        let rw = prompt_text(&place("/Users/ann/Downloads/GSpot.app", "/Users/ann/Downloads/GSpot.app", false));
        assert!(!rw.contains("cannot update itself") && rw.contains("Applications folder"));
        assert!(update_blocked_text("0.2.10").contains("Move GSpot to your Applications folder"));
        assert!(is_read_only_error(r#"Read-only file system (os error 30) at path "/Volumes/GSpot/tauri_current_appGhrZTP""#));
        assert!(!is_read_only_error("Permission denied (os error 13)"));
    }
}
