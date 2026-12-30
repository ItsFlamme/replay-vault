//! The clips folder: listing, opening, recycling, free space, and thumbnails made in the background.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::kept::Kept;
use crate::media;

#[derive(Clone)]
pub struct Clip {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub modified: SystemTime,
    /// Since when it's been here as it is: the later of created and modified. An old video copied
    /// into the clips folder keeps its old modified date, but Windows creates it now. What
    /// auto-cleanup and the archive go by.
    pub since: SystemTime,
    /// The subfolder it's in (a game, "Recordings"), or None for the clips folder itself.
    pub group: Option<String>,
    pub is_picture: bool,
}

/// Videos, screenshots and GIFs in `folder` and its subfolders (one level), newest first.
pub fn list(folder: &str, max: usize) -> Vec<Clip> {
    list_read(folder, max).0
}

/// `list`, and the folders it read in full (the clips folder and its game folders, `tidy`). One
/// that couldn't be read, or only partly (a NAS asleep, a drive unplugged, no access), isn't among
/// them: a clip of it missing from the list may still be there.
pub fn list_read(folder: &str, max: usize) -> (Vec<Clip>, Vec<PathBuf>) {
    // In one form (see `tidy`), so the paths match the keys stars, tags and notes are filed under.
    let folder = tidy(folder);
    let root = Path::new(&folder);
    // A folder's entries, and whether every one of them could be read.
    let entries = |dir: &Path| match std::fs::read_dir(dir) {
        Ok(read) => {
            let all: Vec<std::io::Result<std::fs::DirEntry>> = read.collect();
            let whole = all.iter().all(Result::is_ok);
            (all.into_iter().flatten().collect::<Vec<_>>(), whole)
        }
        Err(_) => (Vec::new(), false),
    };
    let mut read = Vec::new();
    let (top, whole) = entries(root);
    if whole {
        read.push(root.to_path_buf());
    }
    let mut found: Vec<(std::fs::DirEntry, Option<String>)> = Vec::new();
    for e in &top {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            let dir = e.path();
            let (inner, whole) = entries(&dir);
            let group = Some(e.file_name().to_string_lossy().into_owned());
            found.extend(inner.into_iter().map(|i| (i, group.clone())));
            if whole {
                read.push(dir);
            }
        }
    }
    let mut clips: Vec<Clip> = top
        .into_iter()
        .map(|e| (e, None))
        .chain(found)
        .filter_map(|(e, group)| {
            let path = e.path();
            if !is_clip(&path) || e.file_name().to_str().is_some_and(is_app_temp) {
                return None;
            }
            let is_picture = is_picture(&path);
            let m = e.metadata().ok()?;
            let modified = m.modified().ok()?;
            // A recording OBS is still writing can't be played or moved yet. OBS's writers let
            // others write too, so only asking to be the one writer tells (only recent files are asked).
            if modified.elapsed().is_ok_and(|age| age.as_secs() < 15) && crate::recorder::held_for_writing(&path) {
                return None;
            }
            Some(Clip { name: path.file_name()?.to_string_lossy().into_owned(), bytes: m.len(), modified, since: m.created().map_or(modified, |c| c.max(modified)), path, group, is_picture })
        })
        .collect();
    clips.sort_by_key(|c| std::cmp::Reverse(c.modified));
    clips.truncate(max);
    (clips, read)
}

/// A screenshot or GIF, not a video.
pub fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("gif"))
}

/// The kinds of file `list` shows: videos, screenshots and GIFs.
pub(crate) fn is_clip(path: &Path) -> bool {
    is_picture(path) || path.extension().is_some_and(|e| ["mp4", "mkv", "mov"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// What `copy_checked` puts after a copy's name until it's whole (`<name>.mp4.part`).
pub(crate) const COPY_PART: &str = ".part";

/// What an export (trim, share copy, GIF, montage) has before its extension until it's whole
/// (`<stem>.rv-export.mp4`, see `make_export`), so one cut short never looks like a clip.
pub(crate) const EXPORT_TEMP: &str = "rv-export";

/// What `obs::center_clip` writes a clip's centered copy as, beside it, before it takes the
/// clip's place (`<stem>.rv-centering.mp4`, see `centering_temp`).
pub(crate) const CENTERING_TEMP: &str = "rv-centering";

/// Where `out` is made before it gets its name: `<stem>.rv-export.<ext>` beside it. The extension
/// stays last, as Windows picks the container by it. Fixed, so the name pickers can see it's taken.
pub(crate) fn export_temp(out: &Path) -> PathBuf {
    app_temp(out, EXPORT_TEMP, &out.extension().unwrap_or_default().to_string_lossy())
}

/// Where a clip's centered copy is made: `<stem>.rv-centering.mp4` beside it (an MP4 whatever
/// the clip's extension's case, as Windows picks the container by it).
pub(crate) fn centering_temp(clip: &Path) -> PathBuf {
    app_temp(clip, CENTERING_TEMP, "mp4")
}

fn app_temp(path: &Path, tag: &str, ext: &str) -> PathBuf {
    path.with_file_name(format!("{}.{tag}.{ext}", path.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Which of the app's own files in the making (`EXPORT_TEMP`, `CENTERING_TEMP`) `name` is:
/// `<stem>.<tag>.<ext>` with a stem.
pub(crate) fn app_temp_of(name: &str) -> Option<&'static str> {
    let p = Path::new(name);
    p.extension()?;
    let rest = p.file_stem()?.to_str()?;
    [EXPORT_TEMP, CENTERING_TEMP].into_iter().find(|tag| rest.strip_suffix(tag).and_then(|s| s.strip_suffix('.')).is_some_and(|s| !s.is_empty()))
}

/// Whether `name` is one of the app's own files in the making (or cut short), never a clip: `list`
/// never shows one, so it's never starred, tagged, shared, counted, cleaned up or archived.
pub(crate) fn is_app_temp(name: &str) -> bool {
    app_temp_of(name).is_some()
}

/// Whether `path`'s name is an app temp's (`is_app_temp`) in any case. Every name the app gives a
/// clip or lets the user give one (`rename`, `move_into`, `copy_name`, `montage_name`) is checked
/// against it, so a clip is never hidden from the list or taken for a leftover, and never has a
/// name Windows takes for an export's or centering's own (it doesn't tell names apart by case).
/// `list` and the tidy-up still go by the exact name: a clip renamed so before stays a clip.
fn temp_named(path: &Path) -> bool {
    // Upper case first, as Windows compares names, then lower, as the tags are written.
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| is_app_temp(&n.to_uppercase().to_lowercase()))
}

/// Whether `dest` is a new app temp's name (`temp_named`) for the file now at `old`. A clip named
/// so before such names were refused keeps its own name, in any case, as long as the list still
/// shows it under that name: nothing new is made with it.
fn new_temp_name(dest: &Path, old: &Path) -> bool {
    let folded = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_uppercase().to_lowercase());
    let shown = !dest.file_name().and_then(|n| n.to_str()).is_some_and(is_app_temp);
    temp_named(dest) && !(shown && folded(dest) == folded(old))
}

/// Makes an empty file at `path` for a job to write in, failing if anything is there already
/// (under its name in any case), so a file the job didn't make is never written over or removed.
pub(crate) fn claim(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop)
}

/// The folder name for whatever is in front (by its window title only; the game's process is
/// never opened, so anti-cheats have nothing to see), or "Desktop".
pub fn game_folder_name() -> String {
    folder_name_from_title(&title_in_front())
}

/// The folder name a clip or screenshot being saved goes into. Also remembers when it was named
/// after a browser tab or a document, so that folder is never looked up on Steam.
pub fn saving_folder_name() -> String {
    let title = title_in_front();
    let name = folder_name_from_title(&title);
    crate::covers::note_title(&name, &title);
    name
}

fn title_in_front() -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let window = crate::overlay::window_in_front();
    let mut buf = [0u16; 256];
    let n = if window.is_invalid() { 0 } else { unsafe { GetWindowTextW(window, &mut buf) } };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// "VALORANT  " -> "VALORANT", "Elden Ring - v1.2" -> "Elden Ring"; nothing usable, or Windows' own
/// (the desktop, the firewall's prompt) -> "Desktop".
pub(crate) fn folder_name_from_title(title: &str) -> String {
    let title = [" - ", " | ", " \u{2014} ", ": "].iter().fold(title, |t, sep| t.split(sep).next().unwrap_or(t));
    let clean = windows_safe(title);
    let clean = clean.as_str();
    // Only dots ("..") would name a folder outside the clips folder.
    if clean.chars().all(|c| c == '.' || c.is_whitespace()) || ["Program Manager", "Windows Security", "Windows Security Alert"].contains(&clean) {
        return "Desktop".into();
    }
    clean.chars().take(60).collect::<String>().trim().to_string()
}

/// `name` without characters Windows doesn't allow in file names, and without the spaces and
/// dots Windows drops from the end.
fn windows_safe(name: &str) -> String {
    let clean: String = name.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control()).collect();
    clean.trim().trim_end_matches('.').trim().to_string()
}

/// Renames a clip within its folder to `name` (the extension stays; typing it too is fine),
/// never over another file. Returns the new path.
pub fn rename(path: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut stem = windows_safe(name);
    let typed_ext = stem.len().checked_sub(ext.len()).filter(|&c| !ext.is_empty() && stem.is_char_boundary(c) && stem[c..].eq_ignore_ascii_case(&ext));
    if let Some(cut) = typed_ext {
        stem.truncate(cut);
        stem = windows_safe(&stem);
    }
    anyhow::ensure!(!stem.is_empty(), "the name can't be empty");
    let dest = path.with_file_name(format!("{stem}{ext}"));
    anyhow::ensure!(!new_temp_name(&dest, path), "that name is kept for the app's own files. Pick another.");
    // Only the case changing is the same file to Windows.
    let same = dest.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if dest == path {
        return Ok(dest);
    }
    anyhow::ensure!(same || !dest.exists(), "there's already a file called {stem}{ext}");
    std::fs::rename(path, &dest).map_err(|e| anyhow::anyhow!("Windows wouldn't rename it (open somewhere else?): {e}"))?;
    Ok(dest)
}

/// The name (without extension) a file called `stem` gets with `prefix` (a game) put in front:
/// "VALORANT 11-21-2026 05-53-32 PM" for OBS's "Replay 11-21-2026 05-53-32 PM" (the game takes
/// the place of OBS's word) or for a date alone, "VALORANT Ace" for any other name, and `stem`
/// unchanged for no prefix. A game called Replay keeps OBS's word after it ("Replay Replay
/// 11-21-2026 05-53-32 PM", the older style), so a placed clip never looks like one OBS just wrote.
pub fn placed_stem(stem: &str, prefix: &str) -> String {
    use crate::recorder::{REPLAY_PREFIX, is_stamp};
    if prefix.is_empty() {
        return stem.to_string();
    }
    let date = stem.strip_prefix(REPLAY_PREFIX).unwrap_or(stem);
    match is_stamp(date) {
        true if REPLAY_PREFIX.trim_end() == prefix => format!("{prefix} {REPLAY_PREFIX}{date}"),
        true => format!("{prefix} {date}"),
        false => format!("{prefix} {stem}"),
    }
}

/// Moves a file into `dir` (made if needed), named by `placed_stem` with `prefix`, never over an
/// existing file; returns where it went.
/// Retries for a few seconds (`move_retry_wait`) in case OBS hasn't let go of it yet, and logs
/// how long that took. To another drive or a NAS, which Windows can't move to, it's copied,
/// checked and then removed.
pub fn move_into(path: &Path, dir: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    move_into_by(path, dir, prefix, move_new)
}

/// `move_into`, with the file renamed by `shift` (`move_new`).
fn move_into_by(path: &Path, dir: &Path, prefix: &str, shift: impl Fn(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<PathBuf> {
    if path.parent() == Some(dir) && prefix.is_empty() {
        return Ok(path.to_path_buf());
    }
    std::fs::create_dir_all(dir)?;
    let stem = placed_stem(&path.file_stem().unwrap_or_default().to_string_lossy(), prefix);
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let named = |n: u32| dir.join(if n == 1 { format!("{stem}{ext}") } else { format!("{stem} ({n}){ext}") });
    let free = |from: u32| (from..).find(|&n| !named(n).exists() && !new_temp_name(&named(n), path)).unwrap();
    let (mut n, mut taken) = (free(1), 0);
    let (started, mut tries) = (std::time::Instant::now(), 0);
    loop {
        let dest = named(n);
        let moved = match shift(path, &dest) {
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => match copy_then_remove(path, &dest) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
                copied => copied,
            },
            moved => moved,
        };
        match moved {
            Ok(()) => {
                if tries > 0 {
                    crate::log::write(&format!("Moved a clip after {tries} retries ({} ms): {}", started.elapsed().as_millis(), dest.display()));
                }
                return Ok(dest);
            }
            // Taken meanwhile: the next free name. A few times at most, should names keep being taken.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && taken < 10 => {
                taken += 1;
                n = free(n + 1);
            }
            Err(e) => match move_retry_wait(tries) {
                Some(wait) => {
                    tries += 1;
                    std::thread::sleep(wait);
                }
                None => return Err(e),
            },
        }
    }
}

/// Renames `from` to `to`, but unlike std's never over a file that's there by now: that's an
/// `AlreadyExists` error, and both stay.
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::HSTRING;
    // Past 260 characters Windows only takes a path written its long way, as std does by itself.
    let long = |p: &Path| -> std::io::Result<HSTRING> {
        let text = std::path::absolute(p)?.display().to_string();
        Ok(HSTRING::from(match text.strip_prefix(r"\\") {
            _ if text.encode_utf16().count() < 248 => text,
            Some(rest) if rest.starts_with(r"?\") || rest.starts_with(r".\") => text,
            Some(rest) => format!(r"\\?\UNC\{rest}"),
            None => format!(r"\\?\{text}"),
        }))
    };
    // No MOVEFILE_REPLACE_EXISTING. The code Windows gave is in the low half of the HRESULT.
    unsafe { MoveFileExW(&long(from)?, &long(to)?, MOVE_FILE_FLAGS(0)) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

/// Marks `file` read-only, or takes that off.
fn set_read_only(file: &Path, on: bool) -> std::io::Result<()> {
    let mut p = std::fs::metadata(file)?.permissions();
    p.set_readonly(on);
    std::fs::set_permissions(file, p)
}

/// How long `move_into` waits before its retry after `tries` retries: 50, 100, 200 ms, then 500 ms
/// each, so a clip OBS lets go of quickly moves at once; None once about 5 s are used up.
fn move_retry_wait(tries: u32) -> Option<std::time::Duration> {
    const STEPS: [u64; 4] = [50, 100, 200, 500];
    let wait = |n: u32| STEPS[(n as usize).min(STEPS.len() - 1)];
    let waited: u64 = (0..tries).map(wait).sum();
    (waited + wait(tries) <= 5_000).then(|| std::time::Duration::from_millis(wait(tries)))
}

/// Has Windows write all of `file` to its disk, past every cache, so a power cut can't take it back.
/// An error if that can't be done or told: then whatever it replaces must stay.
pub(crate) fn flush(file: &Path) -> std::io::Result<()> {
    std::fs::File::options().write(true).open(file)?.sync_all()
}

/// Copies `path` to `dest` through a ".part" file, so a copy cut short never looks like the clip.
/// It gets its name only once `flush` says it's on the disk and it reads back as the clip: the same
/// size, start and end (`fingerprint`). A drive that can't flush (some NAS) is an error like any
/// other, as the caller removes the original next. A file that got the name `dest` meanwhile stays
/// (`move_new`). A read-only clip's copy is read-only too, but only once it's done, as it couldn't be
/// flushed before.
fn copy_checked(path: &Path, dest: &Path, flush: impl Fn(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
    // Told before a big clip is copied for nothing.
    let clip = std::fs::metadata(path)?;
    let (size, read_only) = (clip.len(), clip.permissions().readonly());
    if dest.parent().and_then(|d| free_space(&d.to_string_lossy())).is_some_and(|free| free < size) {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    let part = PathBuf::from(format!("{}{COPY_PART}", dest.display()));
    let copied = (|| {
        std::fs::copy(path, &part)?;
        if read_only {
            set_read_only(&part, false)?;
        }
        // "Incorrect function", "not supported" and "not implemented": this drive never can.
        flush(&part).map_err(|e| if matches!(e.raw_os_error(), Some(1 | 50 | 120)) { std::io::ErrorKind::Unsupported.into() } else { e })?;
        let print = fingerprint(path);
        if print.is_none() || fingerprint(&part) != print {
            return Err(std::io::Error::other("the copy came out different"));
        }
        move_new(&part, dest)?;
        if read_only {
            // The clip is safe either way.
            let _ = set_read_only(dest, true);
        }
        Ok(())
    })();
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied
}

/// `copy_checked`, then removes `path`. If `path` can't be removed, the copy goes instead.
fn copy_then_remove(path: &Path, dest: &Path) -> std::io::Result<()> {
    let read_only = std::fs::metadata(path)?.permissions().readonly();
    copy_checked(path, dest, flush)?;
    // Windows may not remove a read-only file.
    let _ = read_only.then(|| set_read_only(path, false));
    if let Err(e) = std::fs::remove_file(path)
        && path.exists()
    {
        if read_only {
            let _ = set_read_only(dest, false);
            let _ = set_read_only(path, true);
        }
        let _ = std::fs::remove_file(dest);
        return Err(e);
    }
    Ok(())
}

/// Carries a clip's star, tags, note, fingerprint and share link to where it went (renamed or
/// archived), or with `new` None (recycled) drops its star, tags, note and fingerprint; the share
/// link stays, to be deleted. `renamed`: the user just renamed it to `new`, a name no file had (see
/// `carry`). `quick` doesn't wait for a held file: for the window, and for the archive and cleanup
/// threads, as the window would wait for them meanwhile. It's saved again later (`save_waiting`).
/// Its picture on disk goes. False if the stars, tags or notes couldn't be saved yet.
pub fn moved(old: &Path, new: Option<&Path>, renamed: bool, quick: bool) -> bool {
    let saved = book().moved(old, new, renamed, quick);
    crate::thumbs::forget(old);
    if let Some(new) = new {
        crate::upload::renamed(old, new, quick);
    }
    saved
}

/// What `moved` does to the stars, tags, notes and fingerprints, in memory: what's filed under
/// `old` goes under `new`, or is dropped (`new` None). Anything already filed under the new path
/// is dropped first: it was a clip deleted outside the app, and the clip that has that name now
/// isn't the same one. With nothing filed under `old` nothing changes, so a move reported twice
/// (the archive thread, and a scan that found the clip there) keeps what the first report carried. A
/// rename by the user (`renamed`) is reported once, to a name no file had, so what's under the new
/// path goes even then. Says which of the four changed.
fn carry(favs: &mut std::collections::BTreeSet<String>, tags: &mut Tags, notes: &mut Notes, prints: &mut Prints, old: &Path, new: Option<&Path>, renamed: bool) -> [bool; 4] {
    let filed = stored_key(favs.iter(), old).is_some() || stored_key(tags.keys(), old).is_some() || stored_key(notes.keys(), old).is_some() || stored_key(prints.keys(), old).is_some();
    if new == Some(old) || !(filed || renamed) {
        return [false; 4];
    }
    let to = new.map(|n| tidy(&n.display().to_string()));
    // Only renamed in case or slashes: what's under the new path is this clip's own.
    let leftover = to.as_ref().filter(|k| fold(k) != fold(&old.display().to_string()));
    let mut f = leftover.is_some_and(|k| favs.remove(k));
    if let Some(k) = stored_key(favs.iter(), old).cloned() {
        favs.remove(&k);
        favs.extend(to.clone());
        f = true;
    }
    let t = leftover.is_some_and(|k| tags.remove(k).is_some()) | move_tags(tags, old, new);
    let n = leftover.is_some_and(|k| notes.remove(k).is_some()) | move_note(notes, old, new);
    let mut p = leftover.is_some_and(|k| prints.remove(k).is_some());
    if let Some(print) = stored_key(prints.keys(), old).cloned().and_then(|k| prints.remove(&k)) {
        prints.extend(to.map(|k| (k, print)));
        p = true;
    }
    [f, t, n, p]
}

/// Local "2026-11-06 20-58-10", for screenshot names.
pub fn stamp(t: SystemTime) -> String {
    let (y, m, d, h, mi, s) = local_full(t).unwrap_or_default();
    format!("{y}-{m:02}-{d:02} {h:02}-{mi:02}-{s:02}")
}

/// Moves a file to the Recycle Bin, so it can be restored. If it's too big for the Recycle Bin,
/// Windows asks before deleting it for good instead of doing that silently.
pub fn recycle(path: &Path) -> anyhow::Result<()> {
    shell_recycle(path, true)
}

/// `recycle` for auto-cleanup, which runs unseen (maybe mid-game), so nothing is ever asked: a file
/// is only moved when its drive surely has a Recycle Bin that takes it. Anything else (no bin, too
/// small, or it couldn't be told) is left alone, saying why, as Windows might delete it for good.
/// The bin is judged where the file really is (`final_path`), and only when that's on the drive
/// its path shows (see `follow_refuses`). A bin that's only too full for it now is a `BinFull` error.
pub fn recycle_unasked(path: &Path) -> anyhow::Result<()> {
    let size = std::fs::metadata(path)?.len();
    let typed = path.display().to_string();
    let real = final_path(&typed);
    let roots = (volume_root(path), real.as_deref().and_then(|r| volume_root(Path::new(r))));
    let why = follow_refuses(&typed, real.as_deref(), roots.0.as_deref(), roots.1.as_deref()).or_else(|| match real.as_deref() {
        Some(real) => bin_refuses(bin_on(Path::new(real)), size),
        None => Some(UNRESOLVED.into()),
    });
    if let Some(why) = why {
        anyhow::bail!("{why}, so Windows might delete it for good");
    }
    anyhow::ensure!(real.is_some_and(|real| size <= bin_room(bin_on(Path::new(&real)), 0)), BinFull);
    shell_recycle(path, false)
}

/// The Recycle Bin on a clip's drive takes clips like it, but has no room for it now.
#[derive(Debug)]
struct BinFull;

impl std::fmt::Display for BinFull {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the Recycle Bin on its drive is too full for it, so Windows might delete older things in it for good")
    }
}

impl std::error::Error for BinFull {}

/// The Recycle Bin a clip at `path` would go to, by its drive's top folder, for `bin_room`. None if
/// it can't be told (`recycle_unasked` then says why).
fn bin_of(path: &Path) -> Option<(String, Bin)> {
    let real = final_path(&path.display().to_string())?;
    Some((fold(&volume_root(Path::new(&real))?), bin_on(Path::new(&real))))
}

/// How much more the Recycle Bin on `folder`'s drive takes before Windows would drop older things
/// from it for good, for auto-cleanup's preview. None if it can't be told. Not for the UI thread:
/// Windows counts what's in it.
pub fn room_in_bin(folder: &str) -> Option<u64> {
    let (_, bin) = bin_of(Path::new(folder))?;
    bin_refuses(bin, 0).is_none().then(|| bin_room(bin, 0))
}

/// How much more the Recycle Bin takes before Windows would drop the oldest things in it for good.
/// `at_least`: what it holds by the caller's own count, as Windows' may lag behind. A hundredth of
/// it stays free, as Windows counts whole disk blocks; an empty one has nothing to drop.
fn bin_room(bin: Bin, at_least: u64) -> u64 {
    let (max, used) = (bin.max.or(bin.share).unwrap_or(0), bin.used.max(at_least));
    if used == 0 { max } else { (max - max / 100).saturating_sub(used) }
}

/// Why auto-cleanup can't trust the Recycle Bin of the drive `typed` shows, given where the file
/// really is (`real`, from `final_path`) and the top folders of both volumes (`volume_root`), or
/// None if it's on that drive. Through a link, junction or SUBST drive the bin that counts is the
/// real one's, and Windows may delete for good when the two differ; anything not known counts as no.
pub(crate) fn follow_refuses(typed: &str, real: Option<&str>, typed_root: Option<&str>, real_root: Option<&str>) -> Option<String> {
    let Some(real) = real else { return Some(UNRESOLVED.into()) };
    let real = tidy(real);
    if real.starts_with(r"\\") {
        return Some("it's really in a network folder (through a link), which has no Recycle Bin".into());
    }
    // Only a full path on a drive letter ("C:\...") is judged; a volume path or anything odd isn't.
    if !matches!(real.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic()) {
        return Some("Windows didn't give a full drive path for where it really is".into());
    }
    let (Some(typed_root), Some(real_root)) = (typed_root, real_root) else { return Some("Windows couldn't tell which drive it's on".into()) };
    // A SUBST drive's path can name the drive it stands for: then the root isn't the path's own.
    if fold(typed_root) != fold(real_root) || relative(typed, typed_root).is_none() {
        return Some("it's really on another drive than its path shows (through a link, junction or SUBST drive)".into());
    }
    None
}

/// Why a clip whose real place (`final_path`) couldn't be told is left alone.
const UNRESOLVED: &str = "Windows couldn't tell where it really is (a link to a drive that's off?)";

/// The top folder of the volume `path` is on ("C:\", or a folder a drive is mounted in), as
/// Windows has it (GetVolumePathNameW). None if Windows can't tell.
fn volume_root(path: &Path) -> Option<String> {
    use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
    let mut root = [0u16; 300];
    unsafe { GetVolumePathNameW(&windows::core::HSTRING::from(path.as_os_str()), &mut root) }.ok()?;
    // The buffer is NUL-ended.
    let len = root.iter().position(|&c| c == 0).unwrap_or(root.len());
    Some(String::from_utf16_lossy(&root[..len]))
}

/// Moves `path` to the Recycle Bin without asking; with `nuke_warning`, Windows asks before
/// deleting it for good when the bin can't take it (without, it does that silently).
fn shell_recycle(path: &Path, nuke_warning: bool) -> anyhow::Result<()> {
    anyhow::ensure!(!cfg!(test) || path.starts_with(std::env::temp_dir()), "tests only recycle their own files");
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW};
    // The list of paths ends with an extra NUL.
    let from: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let warn = if nuke_warning { FOF_WANTNUKEWARNING.0 } else { 0 };
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0 | warn) as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    anyhow::ensure!(code == 0 && !path.exists(), "Windows couldn't move it to the Recycle Bin (code {code})");
    Ok(())
}

/// The kind of drive a file is on, as far as the Recycle Bin goes: Windows only has one on fixed
/// drives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Drive {
    Fixed,
    Network,
    Removable,
    Other,
}

/// What's known of the Recycle Bin on a file's drive (see `bin_on`), for `bin_refuses`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Bin {
    pub drive: Drive,
    /// Windows named the drive's volume ({guid}). A SUBST or other virtual drive has none, and
    /// Windows may delete for good there.
    pub volume: bool,
    /// Windows answered when asked about the bin on the drive (SHQueryRecycleBinW).
    pub answers: bool,
    /// The Recycle Bin is turned off on this PC by policy (NoRecycleFiles).
    pub policy_off: bool,
    /// The bin on the drive is set to delete files right away (NukeOnDelete).
    pub nuke: bool,
    /// The size set in the bin's properties, in bytes.
    pub max: Option<u64>,
    /// 5% of the drive, for when no size was ever set (Windows' own default is at least that).
    pub share: Option<u64>,
    /// What's in the bin now, in bytes.
    pub used: u64,
}

/// Why auto-cleanup can't be sure a file of `size` bytes would go to the Recycle Bin, or None if
/// it surely would. Anything not known counts as no: then Windows might delete it for good.
pub(crate) fn bin_refuses(bin: Bin, size: u64) -> Option<String> {
    match bin.drive {
        Drive::Fixed => {}
        Drive::Network => return Some("it's on a network drive, which has no Recycle Bin".into()),
        Drive::Removable => return Some("it's on a removable drive, which has no Recycle Bin".into()),
        Drive::Other => return Some("its drive has no Recycle Bin".into()),
    }
    if bin.policy_off {
        return Some("the Recycle Bin is turned off on this PC".into());
    }
    if !bin.volume {
        return Some("Windows didn't name its drive's volume (a SUBST or other virtual drive?), so it can't be told if there's a Recycle Bin".into());
    }
    if !bin.answers {
        return Some("Windows didn't answer when asked about the Recycle Bin on its drive".into());
    }
    if bin.nuke {
        return Some("the Recycle Bin on its drive is set to delete files right away".into());
    }
    match bin.max.or(bin.share).filter(|&m| m > 0) {
        None => Some("the size of the Recycle Bin on its drive couldn't be read".into()),
        Some(max) if size > max => Some(format!("it's bigger ({}) than the Recycle Bin on its drive holds ({})", self::size(size), self::size(max))),
        Some(_) => None,
    }
}

/// What's known of the Recycle Bin on `path`'s drive (see `Bin`).
fn bin_on(path: &Path) -> Bin {
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    use windows::core::HSTRING;
    let mut bin = Bin { drive: Drive::Other, volume: false, answers: false, policy_off: false, nuke: false, max: None, share: None, used: 0 };
    let Some(root) = volume_root(path) else { return bin };
    let root = &HSTRING::from(root);
    bin.drive = match unsafe { GetDriveTypeW(root) } {
        3 => Drive::Fixed,
        4 => Drive::Network,
        2 => Drive::Removable,
        _ => Drive::Other,
    };
    if bin.drive != Drive::Fixed {
        return bin;
    }
    let policy = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    bin.policy_off = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().any(|r| reg_dword(r, policy, "NoRecycleFiles") == Some(1));
    let mut volume = [0u16; 64];
    let name = unsafe { GetVolumeNameForVolumeMountPointW(root, &mut volume) }.ok().map(|()| String::from_utf16_lossy(&volume));
    // "\\?\Volume{guid}\": the bin's settings are filed under the {guid}.
    let guid = name.and_then(|v| v.get(v.find('{')?..=v.find('}')?).map(str::to_string));
    bin.volume = guid.is_some();
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    bin.answers = unsafe { SHQueryRecycleBinW(root, &mut info) }.is_ok();
    bin.used = info.i64Size.max(0) as u64;
    let key = guid.map(|g| format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{g}"));
    let setting = |value: &str| key.as_deref().and_then(|k| reg_dword(HKEY_CURRENT_USER, k, value));
    bin.nuke = setting("NukeOnDelete") == Some(1);
    bin.max = setting("MaxCapacity").map(|mb| u64::from(mb) << 20);
    let mut total = 0u64;
    bin.share = unsafe { GetDiskFreeSpaceExW(root, None, Some(&mut total), None) }.ok().map(|()| total / 20);
    bin
}

/// A DWORD from the registry, if it's there.
fn reg_dword(root: windows::Win32::System::Registry::HKEY, key: &str, value: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::HSTRING;
    let (mut data, mut len) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(root, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_DWORD, None, Some((&mut data as *mut u32).cast()), Some(&mut len)) };
    r.is_ok().then_some(data)
}

/// Why a store in the settings folder (the stars, tags, notes, share links...) couldn't be read
/// though it's there. Nothing is saved over it, and nothing is taken for unstarred, meanwhile.
#[derive(Clone, PartialEq, Debug)]
pub struct Unread {
    file: String,
    why: String,
    /// It reads, but isn't what the app saves in it, and there's no backup to go by. Otherwise
    /// another program holds it, and it may read again any moment.
    damaged: bool,
}

impl Unread {
    /// It stays unread until the user does something about it.
    pub fn is_damaged(&self) -> bool {
        self.damaged
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Self { file, why, damaged } = self;
        if *damaged {
            write!(f, "{file} in the settings folder is damaged and has no backup ({why}). Put a good copy of it back, or delete it to start over")
        } else {
            write!(f, "{file} in the settings folder can't be read ({why}). The app keeps trying")
        }
    }
}

/// How often a read is tried before the file counts as held: antivirus or a backup tool can hold
/// it for a moment.
const READ_TRIES: u32 = 6;

/// The stores last read from their backup (`read_tries`), until they're saved or read whole again:
/// what changed in the last day may be missing from them. Auto-cleanup goes by `held`, which lasts.
static FROM_BACKUP: Mutex<std::collections::BTreeSet<PathBuf>> = Mutex::new(std::collections::BTreeSet::new());

fn from_backup(file: &Path) -> bool {
    FROM_BACKUP.lock().unwrap().contains(file)
}

/// `from_backup`, and forgets it: for a file read in place of another (`Kept::late`).
pub(crate) fn was_backup(file: &Path) -> bool {
    FROM_BACKUP.lock().unwrap().remove(file)
}

/// What's in `store` misses the newest changes, as what a close kept beside it was damaged: the same
/// as if it came from its backup, so the window says so and the stars and lost clips are `held`.
pub(crate) fn newest_missing(store: &Path) {
    FROM_BACKUP.lock().unwrap().insert(store.to_path_buf());
    if store.file_name().is_some_and(|n| n == "favorites.json" || n == "lost.json") {
        hold_from_backup(store);
    }
}

/// Holds auto-cleanup as `store` (the stars or the lost clips) came from a backup.
fn hold_from_backup(store: &Path) {
    if with_held(|held| held.insert(store.to_path_buf())) {
        // If it can't be saved now, `HELD` has it, and the next cleanup pass tries again.
        let _ = held(store);
    }
}

/// The stores last read from their backup, by file name, for the window to tell at start.
pub fn backups_used() -> Vec<String> {
    FROM_BACKUP.lock().unwrap().iter().filter(|f| **f != holds_file()).filter_map(|f| Some(f.file_name()?.to_string_lossy().into_owned())).collect()
}

/// Stars, tags, notes and the other stores: read from the file, or from its backup when the file
/// is missing or damaged. Only no file (and no backup) is empty: one that's there but can't be
/// read is an error, so it's never taken for empty and saved over.
pub(crate) fn read_store<T: serde::de::DeserializeOwned + Default>(file: &Path) -> Result<T, Unread> {
    read_tries(file, READ_TRIES)
}

/// `read_store`, trying a held file `tries` times, 0.2 s apart.
pub(crate) fn read_tries<T: serde::de::DeserializeOwned + Default>(file: &Path, tries: u32) -> Result<T, Unread> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let read = |f: &Path| {
        for left in (0..tries).rev() {
            match std::fs::read(f) {
                Ok(b) => return Ok(Some(b)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) if left > 0 => std::thread::sleep(std::time::Duration::from_millis(200)),
                Err(e) => return Err(Unread { file: name.to_string(), why: e.to_string(), damaged: false }),
            }
        }
        Ok(None)
    };
    // Editors may add a UTF-8 byte-order mark when the file is hand-edited.
    let parse = |b: &[u8]| serde_json::from_slice::<T>(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b));
    let damage = match read(file)?.map(|b| parse(&b)) {
        Some(Ok(value)) => {
            FROM_BACKUP.lock().unwrap().remove(file);
            return Ok(value);
        }
        Some(Err(e)) => Some(e.to_string()),
        None => None,
    };
    match (read(&file.with_extension("json.bak"))?.and_then(|b| parse(&b).ok()), damage) {
        (Some(value), damage) => {
            if FROM_BACKUP.lock().unwrap().insert(file.to_path_buf()) {
                // Kept to be put back by hand: the next save replaces it.
                let kept = if damage.is_some() && let Some(bad) = crate::config::keep_bad(file) { format!("; the damaged one is kept as {}", bad.file_name().unwrap_or_default().to_string_lossy()) } else { String::new() };
                crate::log::write(&format!("{name} {}, so its backup is used{kept}. What changed since the backup may be missing.", damage.map_or("is missing".into(), |e| format!("is damaged ({e})"))));
            }
            Ok(value)
        }
        (None, None) => Ok(T::default()),
        (None, Some(why)) => Err(Unread { file: name.to_string(), why, damaged: true }),
    }
}

/// `read_tries` for what the app can work out again (the fingerprints, the folder last filed
/// against): damaged with no backup, it starts empty instead of staying unread for good.
fn read_or_new<T: serde::de::DeserializeOwned + Default>(file: &Path, tries: u32) -> Result<T, Unread> {
    read_tries(file, tries).or_else(|e| {
        if !e.damaged {
            return Err(e);
        }
        crate::log::write(&format!("{} is damaged ({}) and has no backup, so it starts empty.", e.file, e.why));
        Ok(T::default())
    })
}


/// Held across a read, change and save of a store that isn't kept in memory (`edit_store`; the
/// fingerprints also in `Book::moved`), so one never lands in the middle of another's edit.
/// write_json's own lock only covers one write.
static STORES: Mutex<()> = Mutex::new(());

/// `write_json`, logging a failure, under the stores' lock. False if it failed.
pub(crate) fn save_json<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, value: &T) -> bool {
    let _guard = STORES.lock();
    save_unlocked(file, value, false)
}

/// Reads the store in `file` with `read`, lets `change` edit it and saves it if `change` says it
/// changed, all under the stores' lock: the window and the archive, cleanup and scan threads can
/// edit one at once without losing each other's changes. `change` must not save a store itself.
/// False if the save failed, or if the store couldn't be read: then it's left as it is.
pub(crate) fn edit_store<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, read: impl FnOnce(&Path) -> Result<T, Unread>, change: impl FnOnce(&mut T) -> bool) -> bool {
    let _guard = STORES.lock();
    let mut value = match read(file) {
        Ok(v) => v,
        Err(e) => {
            crate::log::write(&format!("Not changed: {e}."));
            return false;
        }
    };
    !change(&mut value) || save_unlocked(file, &value, false)
}

/// `save_json` for a caller already holding the stores' lock, or the store's own (`Kept`, the holds).
/// `quick` as for `write_by`.
pub(crate) fn save_unlocked<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, value: &T, quick: bool) -> bool {
    let saved = write_by(file, value, quick);
    if let Err(e) = &saved {
        crate::log::write(&format!("Couldn't save {}: {e}", file.display()));
    } else {
        FROM_BACKUP.lock().unwrap().remove(file);
    }
    saved.is_ok()
}

/// Every file in the settings folder saved through `write_json` (config.rs, the stores here and
/// upload.rs), so `tidy` knows which `.json.tmp` files a save cut short left (`tmp_of`). A new one
/// saved that way must be added here, or its leftover is never tidied. The `.late.json` ones are what
/// a close keeps beside a held file (`Kept::close`).
pub(crate) const STORE_FILES: [&str; 16] = [
    "config.json", "favorites.json", "tags.json", "notes.json", "fingerprints.json", "lost.json", "filed.json", "uploads.json", "uploads-moved.json", "recycled.json", "holds.json",
    "favorites.late.json", "tags.late.json", "notes.late.json", "lost.late.json", "uploads.late.json",
];

/// The new file `write_json` writes before it takes `file`'s place.
pub(crate) fn tmp_of(file: &Path) -> PathBuf {
    file.with_extension("json.tmp")
}

/// Written to a new file, flushed to the disk, that then replaces the old one, so a crash, power
/// cut or full disk mid-write never leaves half a file. The old one is kept as `.json.bak` once a
/// day, so a bad day can be undone (and a damaged file has something to come back from).
/// Only an old file that reads back as a `T` is kept: one that doesn't (`[]` for the settings, say)
/// is what the backup is there to come back from, so it never takes its place.
/// A new file in the settings folder saved through here goes in `STORE_FILES`.
pub(crate) fn write_json<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, value: &T) -> std::io::Result<()> {
    write_by(file, value, false)
}

/// `write_json`. When something holds the file it waits up to a second for it, or with `quick` (the
/// window, which would stand still) a few hundredths of one.
fn write_by<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, value: &T, quick: bool) -> std::io::Result<()> {
    use std::io::Write;
    // The window, the archive and the cleanup threads can save at once: one at a time.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock();
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
    let (tmp, bak) = (tmp_of(file), file.with_extension("json.bak"));
    let text = serde_json::to_string_pretty(value)?;
    // Without the flush, a power cut soon after can leave the renamed file empty.
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let bak_age = std::fs::metadata(&bak).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    // Only a file that reads back as what's saved in it is worth keeping as the backup.
    let readable = || std::fs::read_to_string(file).ok().is_some_and(|s| serde_json::from_str::<T>(&s).is_ok());
    if bak_age.is_none_or(|a| a > std::time::Duration::from_secs(86_400)) && readable() && std::fs::copy(file, &bak).is_ok() {
        // copy keeps the old file's time; the backup's age is from now.
        let _ = std::fs::File::options().write(true).open(&bak).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    }
    // Antivirus or a reader can hold the file for a moment.
    let (tries, wait) = if quick { (2, 20) } else { (5, 200) };
    for tried in 0.. {
        match std::fs::rename(&tmp, file) {
            Ok(()) => break,
            Err(_) if tried < tries => std::thread::sleep(std::time::Duration::from_millis(wait)),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
    Ok(())
}

fn favorites_file() -> PathBuf {
    crate::config::dir().join("favorites.json")
}

/// The stars, tags, notes and lost clips.
pub type Marks = (std::collections::BTreeSet<String>, Tags, Notes, std::collections::BTreeSet<String>);

/// `Marks` as they were read, each or why it couldn't be.
pub type MarksRead = (Result<std::collections::BTreeSet<String>, Unread>, Result<Tags, Unread>, Result<Notes, Unread>, Result<std::collections::BTreeSet<String>, Unread>);

/// The marks for a change to make (`Book::change`).
pub struct Edit<'a> {
    pub favs: &'a mut std::collections::BTreeSet<String>,
    pub tags: &'a mut Tags,
    pub notes: &'a mut Notes,
    pub lost: &'a mut std::collections::BTreeSet<String>,
}

/// The one owner of the stars, tags, notes and lost clips, from when they're read until the app has
/// closed. The window shows a copy; it and the archive and cleanup threads change them only here, and
/// only here are they saved.
pub struct Book {
    favs: Kept<std::collections::BTreeSet<String>>,
    tags: Kept<Tags>,
    notes: Kept<Notes>,
    lost: Kept<std::collections::BTreeSet<String>>,
    /// The fingerprints' file: they follow a clip too, but can be worked out again.
    prints: PathBuf,
}

/// This PC's marks.
#[cfg(not(test))]
pub fn book() -> &'static Book {
    static BOOK: std::sync::LazyLock<Book> = std::sync::LazyLock::new(|| Book::new([favorites_file(), tags_file(), notes_file(), lost_file(), prints_file()]));
    &BOOK
}

/// Each test's own, read with nothing in it.
#[cfg(test)]
pub fn book() -> &'static Book {
    thread_local!(static BOOK: &'static Book = {
        let book = Book::new([favorites_file(), tags_file(), notes_file(), lost_file(), prints_file()]);
        book.made_up(Default::default());
        Box::leak(Box::new(book))
    });
    BOOK.with(|book| *book)
}

impl Book {
    fn new([favs, tags, notes, lost, prints]: [PathBuf; 5]) -> Book {
        Book { favs: Kept::new(favs, read_favorites), tags: Kept::new(tags, read_tags), notes: Kept::new(notes, read_notes), lost: Kept::new(lost, read_favorites), prints }
    }

    /// The marks, reading the ones that weren't yet, side by side, so held files take a second in
    /// all, not each.
    pub fn load(&self) -> MarksRead {
        std::thread::scope(|s| {
            let (favs, tags, notes) = (s.spawn(|| self.favs.load()), s.spawn(|| self.tags.load()), s.spawn(|| self.notes.load()));
            let lost = self.lost.load();
            (favs.join().unwrap(), tags.join().unwrap(), notes.join().unwrap(), lost)
        })
    }

    /// The marks now; None while any was never read.
    pub fn marks(&self) -> Option<Marks> {
        Some((self.favs.get()?, self.tags.get()?, self.notes.get()?, self.lost.get()?))
    }

    /// Makes `change` in memory. None, with nothing changed, while any was never read.
    fn edit<R>(&self, change: impl FnOnce(Edit) -> R) -> Option<R> {
        self.favs.change(|favs| self.tags.change(|tags| self.notes.change(|notes| self.lost.change(|lost| change(Edit { favs, tags, notes, lost }))))).flatten().flatten().flatten()
    }

    /// Makes `change` and saves what it changed. `quick` for the window, which doesn't wait for a held
    /// file. False if some couldn't be saved yet, or were never read, and so weren't changed.
    pub fn change(&self, quick: bool, change: impl FnOnce(Edit)) -> bool {
        self.edit(change).is_some() & self.save(quick)
    }

    /// Saves what isn't saved yet, `quick` as for `write_by`. False if some couldn't be.
    pub fn save(&self, quick: bool) -> bool {
        ![self.favs.save(quick), self.tags.save(quick), self.notes.save(quick), self.lost.save(quick)].contains(&false)
    }

    /// Writes the stars and lost clips again, changed or not: they came from a backup, or there's no
    /// file yet.
    pub fn save_stars_again(&self, quick: bool) -> bool {
        self.favs.save_again();
        self.lost.save_again();
        self.save(quick)
    }

    pub fn unsaved(&self) -> bool {
        self.favs.unsaved() || self.tags.unsaved() || self.notes.unsaved() || self.lost.unsaved()
    }

    /// `moved`, but for the share link. While the marks were never read only a recycled clip comes
    /// here (nothing is renamed or archived), and what it had stays filed under its path: it's its own
    /// again when it's restored from the Recycle Bin. Fingerprints that are held aren't waited for with `quick`: a marked clip gets a new one
    /// at the next scan (`refind`).
    fn moved(&self, old: &Path, new: Option<&Path>, renamed: bool, quick: bool) -> bool {
        {
            let _guard = STORES.lock();
            let prints = read_or_new::<Prints>(&self.prints, if quick { 1 } else { READ_TRIES });
            let read = prints.is_ok();
            let mut prints = tidy_keys(prints.unwrap_or_default(), |_, _| {});
            if self.edit(|m| carry(m.favs, m.tags, m.notes, &mut prints, old, new, renamed)).is_some_and(|[.., p]| p) && read {
                save_unlocked(&self.prints, &prints, quick);
            }
        }
        self.save(quick)
    }

    /// The clips folder changed: carries the marks and fingerprints `moves` says (old key, new key),
    /// and saves them all. False if any couldn't be read or saved.
    fn rekey(&self, moves: &[(String, String)]) -> bool {
        let saved = self.change(false, |m| {
            let mut f: std::collections::BTreeMap<String, ()> = std::mem::take(m.favs).into_iter().map(|k| (k, ())).collect();
            rekey_map(&mut f, moves, |_, ()| {});
            *m.favs = f.into_keys().collect();
            rekey_map(m.tags, moves, |a, b| a.extend(b));
            rekey_map(m.notes, moves, |_, _| {});
        });
        edit_store(&self.prints, read_prints, |p| rekey_map(p, moves, |_, _| {})) && saved
    }

    /// The stars for auto-cleanup, or why it can't go by them: they can't be read, or they're from a
    /// backup (`held`).
    fn sure_stars(&self) -> Result<std::collections::BTreeSet<String>, String> {
        let favs = self.favs.load().map_err(|e| e.to_string())?;
        if held(&self.favs.file).map_err(|e| e.to_string())? {
            return Err("the stars were put back from a backup, so the newest may be missing; it goes on once you star or unstar a clip, or say so in General > Storage".into());
        }
        Ok(favs)
    }

    /// The last save, as the app closes (`Kept::close`).
    fn close(&self) {
        self.favs.close();
        self.lost.close();
        self.tags.close();
        self.notes.close();
    }

    /// As if read from their files.
    #[cfg(test)]
    pub fn made_up(&self, (favs, tags, notes, lost): Marks) {
        self.favs.made_up(favs);
        self.tags.made_up(tags);
        self.notes.made_up(notes);
        self.lost.made_up(lost);
    }
}

/// As the app closes: the marks and share links that couldn't be saved yet are tried a last time, and
/// kept beside their files if those are held.
pub fn last_save() {
    book().close();
    crate::upload::close();
}

/// What keeps auto-cleanup and the archive waiting, also after a restart, kept in holds.json.
#[derive(Clone, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Holds {
    /// The stores (the stars, the lost clips) that came back from a backup, by file name, until the
    /// user has seen to it: what's in them may miss the newest.
    backups: std::collections::BTreeSet<String>,
    /// The PC's clock when it was last looked at and how long it still has to go on steadily
    /// (`Clock`), both in seconds.
    clock: Option<(u64, u64)>,
}

fn holds_file() -> PathBuf {
    crate::config::dir().join("holds.json")
}

/// The stores held (`Holds::backups`), as last read or changed: the window goes by this, as it can't
/// read a file each time it draws. One from a backup that couldn't be put in the file yet is in here
/// all the same (`read_favorites`).
/// Used through `with_held`.
#[cfg(not(test))]
static HELD: Mutex<std::collections::BTreeSet<PathBuf>> = Mutex::new(std::collections::BTreeSet::new());
// Each test's own: they share the stars' file, and a hold shows on every Storage page.
#[cfg(test)]
thread_local!(static HELD: Mutex<std::collections::BTreeSet<PathBuf>> = const { Mutex::new(std::collections::BTreeSet::new()) });

fn with_held<R>(look: impl FnOnce(&mut std::collections::BTreeSet<PathBuf>) -> R) -> R {
    #[cfg(not(test))]
    return look(&mut HELD.lock().unwrap());
    #[cfg(test)]
    HELD.with(|held| look(&mut held.lock().unwrap()))
}

/// Reads the holds in `file`, lets `change` edit them and saves them if they changed; one at a time.
/// `quick` as for `write_by`. A damaged file may have held anything in it, so then all of it holds: the
/// stars, the lost clips, and the clock for its whole hour.
fn edit_holds<R>(file: &Path, quick: bool, change: impl FnOnce(&mut Holds) -> R) -> Result<R, Unread> {
    // Taken after STORES by whoever holds both.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock();
    let (before, damaged) = match read_tries::<Holds>(file, if quick { 1 } else { READ_TRIES }) {
        Ok(holds) => (holds, from_backup(file)),
        Err(e) if e.damaged => (Holds::default(), true),
        Err(e) => return Err(e),
    };
    let mut holds = before.clone();
    if damaged {
        holds.backups.extend(["favorites.json", "lost.json"].map(String::from));
        holds.clock = Some((since_epoch(SystemTime::now()), Clock::STEADY.as_secs()));
    }
    let out = change(&mut holds);
    if (damaged || holds != before) && !save_unlocked(file, &holds, quick) {
        return Err(Unread { file: "holds.json".into(), why: "it couldn't be saved".into(), damaged: false });
    }
    Ok(out)
}

/// Lets `change` edit whether `store` is held, in its folder's holds file and then, once that's saved,
/// in `HELD`. Whether it is.
fn edit_hold(store: &Path, quick: bool, change: impl FnOnce(bool) -> bool) -> Result<bool, Unread> {
    let file = store.with_file_name(holds_file().file_name().unwrap_or_default());
    let name = store.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let on = edit_holds(&file, quick, |holds| {
        let on = change(with_held(|held| held.contains(store)) || holds.backups.contains(&name));
        if on { holds.backups.insert(name) } else { holds.backups.remove(&name) };
        on
    })?;
    with_held(|held| if on { held.insert(store.to_path_buf()) } else { held.remove(store) });
    Ok(on)
}

/// Whether `store` came back from a backup and the user hasn't seen to it yet, this run or before.
fn held(store: &Path) -> Result<bool, Unread> {
    edit_hold(store, false, |on| on)
}

/// Reads what's held since before, for the window.
pub fn read_holds() {
    for store in [favorites_file(), lost_file()] {
        let _ = held(&store);
    }
}

/// Whether auto-cleanup is held as the stars (true) or the lost clips came back from a backup.
pub fn backup_hold(stars: bool) -> bool {
    with_held(|held| held.contains(&if stars { favorites_file() } else { lost_file() }))
}

/// Holds auto-cleanup as if the stars (true) or the lost clips came back from a backup.
#[cfg(test)]
pub fn made_up_hold(stars: bool) {
    with_held(|held| held.insert(if stars { favorites_file() } else { lost_file() }));
}

/// The user starred or unstarred a clip, or with `all` said the stars are right: `backup_hold` ends.
/// Only for something the user did: any other save (an archived clip, an import) leaves it. The stars
/// (and lost clips) must be saved first, or they're still the backup's. False if it couldn't be saved.
pub fn backup_seen(all: bool) -> bool {
    [(favorites_file(), true), (lost_file(), all)].iter().filter(|(_, end)| *end).all(|(store, _)| end_hold(store))
}

fn end_hold(store: &Path) -> bool {
    // Nearly always there's none, and no file to read for it.
    !with_held(|held| held.contains(store)) || edit_hold(store, true, |_| false).is_ok()
}

/// Read with the paths in one form (see `tidy_keys`); the next save writes them that way. Stars (or
/// lost clips, kept the same way) from a backup are `held` from then on.
fn read_favorites(file: &Path) -> Result<std::collections::BTreeSet<String>, Unread> {
    let favs: std::collections::BTreeSet<String> = read_store(file)?;
    if from_backup(file) {
        hold_from_backup(file);
    }
    Ok(tidy_keys(favs.into_iter().map(|k| (k, ())).collect(), |_, ()| {}).into_keys().collect())
}

/// Tags ("Aces", "Funny") by clip path.
pub type Tags = std::collections::BTreeMap<String, std::collections::BTreeSet<String>>;

fn tags_file() -> PathBuf {
    crate::config::dir().join("tags.json")
}

fn read_tags(file: &Path) -> Result<Tags, Unread> {
    Ok(tidy_keys(read_store(file)?, |a, b| a.extend(b)))
}

/// Puts `tag` on a clip or takes it off. A new tag that matches one in use but for case takes
/// that one's spelling.
pub fn set_tag(tags: &mut Tags, path: &Path, tag: &str, on: bool) {
    let tag = tag.trim();
    if tag.is_empty() {
        return;
    }
    let tag = tags.values().flatten().find(|t| t.eq_ignore_ascii_case(tag)).cloned().unwrap_or_else(|| tag.chars().take(30).collect());
    let key = path.display().to_string();
    let set = tags.entry(key.clone()).or_default();
    if on {
        set.insert(tag);
    } else {
        set.remove(&tag);
    }
    if set.is_empty() {
        tags.remove(&key);
    }
}

/// Carries a clip's tags to its new path after a rename, or drops them (`new` None, recycled).
/// True if anything changed.
pub fn move_tags(tags: &mut Tags, old: &Path, new: Option<&Path>) -> bool {
    let Some(set) = stored_key(tags.keys(), old).cloned().and_then(|k| tags.remove(&k)) else { return false };
    if let Some(new) = new {
        tags.insert(tidy(&new.display().to_string()), set);
    }
    true
}

/// A one-line note per clip ("Clutch 1v4 on B site"), by clip path, kept in notes.json like the tags.
pub type Notes = std::collections::BTreeMap<String, String>;

/// The longest a note can be, in characters.
pub const NOTE_MAX: usize = 120;

fn notes_file() -> PathBuf {
    crate::config::dir().join("notes.json")
}

fn read_notes(file: &Path) -> Result<Notes, Unread> {
    // The same clip written two ways keeps the first note; both are rarely set.
    Ok(tidy_keys(read_store(file)?, |_, _| {}))
}

/// Sets a clip's note: one line (line breaks become spaces), trimmed, at most NOTE_MAX characters.
/// An empty note takes it off.
pub fn set_note(notes: &mut Notes, path: &Path, text: &str) {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NOTE_MAX).collect();
    let key = path.display().to_string();
    if line.trim().is_empty() {
        notes.remove(&key);
    } else {
        notes.insert(key, line.trim_end().to_string());
    }
}

/// Carries a clip's note to its new path, or drops it (`new` None, recycled). True if it had one.
pub fn move_note(notes: &mut Notes, old: &Path, new: Option<&Path>) -> bool {
    let Some(note) = stored_key(notes.keys(), old).cloned().and_then(|k| notes.remove(&k)) else { return false };
    if let Some(new) = new {
        notes.insert(tidy(&new.display().to_string()), note);
    }
    true
}

/// Fingerprints (`fingerprint`) of starred, tagged and noted clips by path, so they can be found
/// again after a rename or move outside the app. Kept in a file of their own: tags.json and
/// favorites.json stay as they were, and entries from before fingerprints get one once their clip
/// is next listed.
pub type Prints = std::collections::BTreeMap<String, String>;

fn prints_file() -> PathBuf {
    crate::config::dir().join("fingerprints.json")
}

pub fn prints() -> Result<Prints, Unread> {
    read_prints(&prints_file())
}

fn read_prints(file: &Path) -> Result<Prints, Unread> {
    Ok(tidy_keys(read_or_new(file, READ_TRIES)?, |_, _| {}))
}

/// A file's size and a hash of its first and last 64 KB, as "size:hash": quick to work out even
/// for a GB clip on a NAS, and enough to tell clips apart.
pub fn fingerprint(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut part = vec![0; size.min(64 << 10) as usize];
    let mut hash = Sha256::new();
    f.read_exact(&mut part).ok()?;
    hash.update(&part);
    f.seek(SeekFrom::Start(size - part.len() as u64)).ok()?;
    f.read_exact(&mut part).ok()?;
    hash.update(&part);
    Some(format!("{size}:{}", hash.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()))
}

/// Finds starred, tagged and noted clips (`marked`) again after a rename or move outside the app.
/// First fingerprints the marked clips in `scanned` that have none yet. A marked path that's listed
/// written another way (case, slashes) is that clip. Then each marked path with a fingerprint that's
/// gone from under `roots`, or is one of the `lost` ones (from an old clips folder), is looked for in
/// `scanned` (only clips of the same size are read). Returns the moves (old, new), for `moved` to
/// carry the star, tags, note, fingerprint and share link, and whether `prints` changed (it gets the
/// new fingerprints; the found ones stay under their old path until `moved` carries them).
pub fn refind(marked: &std::collections::BTreeSet<String>, prints: &mut Prints, scanned: &[&Clip], roots: &[&Path], lost: &std::collections::BTreeSet<String>) -> (Vec<(PathBuf, PathBuf)>, bool) {
    let mut changed = false;
    for c in scanned {
        let key = c.path.display().to_string();
        if marked.contains(&key)
            && !prints.contains_key(&key)
            && let Some(print) = fingerprint(&c.path)
        {
            prints.insert(key, print);
            changed = true;
        }
    }
    let listed: std::collections::HashSet<&Path> = scanned.iter().map(|c| c.path.as_path()).collect();
    let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    // Windows finds these at their old key too, so they'd never look gone.
    let unlisted: Vec<&String> = marked.iter().filter(|k| !listed.contains(Path::new(k))).collect();
    if !unlisted.is_empty() {
        let by_fold: HashMap<String, &Clip> = scanned.iter().map(|c| (fold(&c.path.display().to_string()), *c)).collect();
        for k in &unlisted {
            if let Some(c) = by_fold.get(&fold(k))
                && !marked.contains(&c.path.display().to_string())
            {
                moves.push((PathBuf::from(k.as_str()), c.path.clone()));
            }
        }
    }
    let gone: Vec<(String, String)> = prints
        .iter()
        .filter(|(k, _)| marked.contains(*k) && !listed.contains(Path::new(k)) && !moves.iter().any(|(o, _)| o == Path::new(k)))
        .filter(|(k, _)| lost.contains(*k) || (roots.iter().any(|r| inside(k, &r.display().to_string())) && !Path::new(k).exists()))
        .map(|(k, p)| (k.clone(), p.clone()))
        .collect();
    for (old, print) in gone {
        let size = print.split(':').next().and_then(|s| s.parse::<u64>().ok());
        let found = scanned.iter().find(|c| {
            Some(c.bytes) == size && !marked.contains(&c.path.display().to_string()) && !moves.iter().any(|(_, n)| *n == c.path) && fingerprint(&c.path).as_ref() == Some(&print)
        });
        if let Some(c) = found {
            moves.push((PathBuf::from(old), c.path.clone()));
        }
    }
    (moves, changed)
}

/// `refind` with the fingerprints file, for the clips folder's scan thread. The new fingerprints
/// are worked out without holding the stores' lock (reading clips on a NAS can take a while), then
/// added under it, each only where there's none yet. Returns the moves; none while the
/// fingerprints can't be read.
pub fn refind_saved(marked: &std::collections::BTreeSet<String>, scanned: &[&Clip], roots: &[&Path], lost: &std::collections::BTreeSet<String>) -> Vec<(PathBuf, PathBuf)> {
    let Ok(mut prints) = prints() else { return Vec::new() };
    let had: std::collections::HashSet<String> = prints.keys().cloned().collect();
    let (moves, changed) = refind(marked, &mut prints, scanned, roots, lost);
    if changed {
        edit_store(&prints_file(), read_prints, |p| {
            let before = p.len();
            for (k, print) in prints.into_iter().filter(|(k, _)| !had.contains(k)) {
                p.entry(k).or_insert(print);
            }
            p.len() != before
        });
    }
    moves
}

/// A clip path (or folder) the way stars, tags, notes, fingerprints and share links are filed
/// under it: backslashes, no `\\?\` in front, no doubled or trailing separators. The case is kept,
/// for showing; `fold` is the form to compare.
pub fn tidy(path: &str) -> String {
    let path = path.replace('/', "\\");
    let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") { format!(r"\\{rest}") } else { path.strip_prefix(r"\\?\").map_or(path.clone(), str::to_string) };
    // A network path keeps its two backslashes in front.
    let unc = path.starts_with(r"\\");
    let mut out = String::with_capacity(path.len());
    if unc {
        out.push_str(r"\\");
    } else if path.starts_with('\\') {
        out.push('\\');
    }
    for part in path.split('\\').filter(|p| !p.is_empty()) {
        if !out.is_empty() && !out.ends_with('\\') {
            out.push('\\');
        }
        out.push_str(part);
    }
    // A drive's top folder keeps its backslash ("D:\"), as "D:" alone means something else.
    if out.len() == 2 && out.ends_with(':') && path.len() > 2 {
        out.push('\\');
    }
    out
}

/// `tidy` without case: two paths Windows takes for the same file fold to the same text.
pub fn fold(path: &str) -> String {
    tidy(path).to_lowercase()
}

/// The key `path` is filed under among `keys`: written exactly like it, or else the same but for
/// case or slashes (a clips folder setting retyped, or keys from before they were tidied).
pub fn stored_key<'a>(keys: impl Iterator<Item = &'a String> + Clone, path: &Path) -> Option<&'a String> {
    let key = path.display().to_string();
    keys.clone().find(|k| **k == key).or_else(|| {
        let key = fold(&key);
        keys.into_iter().find(|k| fold(k) == key)
    })
}

/// `map` with its keys tidied (`tidy`). Entries for one clip written two ways (case, slashes, a
/// `\\?\` in front) become one, the later put into the first with `merge`.
pub(crate) fn tidy_keys<V>(map: std::collections::BTreeMap<String, V>, merge: impl Fn(&mut V, V)) -> std::collections::BTreeMap<String, V> {
    let mut out: std::collections::BTreeMap<String, V> = std::collections::BTreeMap::new();
    let mut by_fold: HashMap<String, String> = HashMap::new();
    for (key, value) in map {
        let key = tidy(&key);
        match by_fold.get(&key.to_lowercase()).and_then(|k| out.get_mut(k)) {
            Some(first) => merge(first, value),
            None => {
                by_fold.insert(key.to_lowercase(), key.clone());
                out.insert(key, value);
            }
        }
    }
    out
}

/// `key` relative to the folder `root` (compared without case), if it's inside it.
pub(crate) fn relative(key: &str, root: &str) -> Option<PathBuf> {
    let (key, root) = (tidy(key), tidy(root));
    let mut parts = Path::new(&key).components();
    for r in Path::new(&root).components() {
        let k = parts.next()?;
        if k.as_os_str().to_string_lossy().to_lowercase() != r.as_os_str().to_string_lossy().to_lowercase() {
            return None;
        }
    }
    let rest = parts.as_path();
    (!rest.as_os_str().is_empty()).then(|| rest.to_path_buf())
}

/// What a change of the clips folder from `old` to `new` does to the clips filed under `keys`:
/// each key inside `old` moves to the same place inside `new` when the file is there (or always,
/// when only the folder's case or slashes changed). Ones whose file is still at the old place stay.
/// The rest are lost: neither here nor there (moved by hand, renamed, on a drive that's gone).
/// Returns (moves as (old key, new key), lost keys). `exists` looks at the disk.
pub fn refolder_plan<'a>(keys: impl IntoIterator<Item = &'a String>, old: &str, new: &str, exists: impl Fn(&Path) -> bool) -> (Vec<(String, String)>, Vec<String>) {
    let same = fold(old) == fold(new);
    let (mut moves, mut lost) = (Vec::new(), Vec::new());
    for key in keys {
        let Some(rel) = relative(key, old) else { continue };
        let to = tidy(&Path::new(&tidy(new)).join(&rel).display().to_string());
        if same || exists(Path::new(&to)) {
            if to != *key {
                moves.push((key.clone(), to));
            }
        } else if !exists(Path::new(key)) {
            lost.push(key.clone());
        }
    }
    (moves, lost)
}

/// Files the entries under each old key of `moves` under its new key instead. What's already
/// under a new key stays (it's that file's); the carried entry only fills in. True if anything changed.
fn rekey_map<V>(map: &mut std::collections::BTreeMap<String, V>, moves: &[(String, String)], merge: impl Fn(&mut V, V)) -> bool {
    let mut changed = false;
    for (old, new) in moves {
        if let Some(v) = map.remove(old) {
            match map.get_mut(new) {
                Some(have) => merge(have, v),
                None => _ = map.insert(new.clone(), v),
            }
            changed = true;
        }
    }
    changed
}

/// The clips folder changed: files the marks, fingerprints and share links under each old key of
/// `moves` under its new key, and saves them, waiting for held files. False if any couldn't be.
pub fn rekey(moves: &[(String, String)]) -> bool {
    moves.is_empty() || crate::upload::refiled(moves) & book().rekey(moves)
}

/// Starred, tagged and noted clips that a change of the clips folder couldn't carry over (see
/// `refolder_plan`), by their old key, until they're found again or the user lets them go. While
/// any of them is starred, auto-cleanup holds off: it can't tell those clips from the rest.
fn lost_file() -> PathBuf {
    crate::config::dir().join("lost.json")
}

/// The clips folder the stars, tags, notes, fingerprints and share links were last filed against,
/// recorded by `refolder` once they're saved under it. A folder changed outside Save (settings
/// edited by hand or restored from the backup, or a crash before they followed) shows at the next
/// start as a different one (`refile_at_start`).
fn filed_file() -> PathBuf {
    #[cfg(test)]
    return crate::testing::own_file("filed.json");
    #[cfg(not(test))]
    crate::config::dir().join("filed.json")
}

pub fn filed() -> Result<Option<String>, Unread> {
    read_filed(&filed_file())
}

fn read_filed(file: &Path) -> Result<Option<String>, Unread> {
    Ok(read_or_new::<Option<String>>(file, READ_TRIES)?.filter(|f| !f.trim().is_empty()))
}

pub fn save_filed(folder: &str) {
    save_filed_in(&filed_file(), folder, true);
}

/// `save_filed` after a change of folder, only when `saved`: every store saved under `folder`.
/// Otherwise the old record stays, so the next start re-keys from there again (`refile_at_start`),
/// and auto-cleanup holds off meanwhile (`unfiled`). True if `folder` was recorded.
pub fn save_filed_if(folder: &str, saved: bool) -> bool {
    save_filed_in(&filed_file(), folder, saved)
}

fn save_filed_in(file: &Path, folder: &str, saved: bool) -> bool {
    if saved {
        save_json(file, &folder.to_string())
    } else {
        crate::log::write(&format!("Some stars, tags, notes or share links couldn't be saved under the clips folder {folder}; that's tried again at the next start."));
        false
    }
}

/// Whether the stores aren't filed against the clips folder `folder` (`filed`, compared as the keys
/// are): a change of folder they couldn't all be saved under yet. Auto-cleanup holds off meanwhile,
/// as the stars it reads from disk are still under the old folder's keys. None recorded isn't.
pub fn unfiled(filed: Option<&str>, folder: &str) -> bool {
    filed.is_some_and(|f| fold(f) != fold(folder))
}

/// What to do at start about where the stores were filed (`filed`).
#[derive(PartialEq, Debug)]
pub enum Refile {
    Nothing,
    /// None recorded yet (the first start of a version that records it): record the clips folder
    /// as it is, nothing is re-keyed.
    Record,
    /// The clips folder changed from this one outside Save: `refolder` from it.
    From(String),
}

/// `Refile` for the folder `recorded` (`filed`) and the clips folder setting `current`, compared
/// without case or slashes, as the keys are.
pub fn refile_at_start(recorded: Option<&str>, current: &str) -> Refile {
    match recorded {
        _ if current.trim().is_empty() => Refile::Nothing,
        None => Refile::Record,
        Some(r) if fold(r) == fold(current) => Refile::Nothing,
        Some(r) => Refile::From(r.to_string()),
    }
}

/// Stars an earlier clips folder left behind, from versions before stars followed a change of
/// folder (`refolder`): starred keys outside `folder` and the archive folder `archive` (empty:
/// none), judged from the text alone, so a drive or NAS that's off is never contacted. Returns
/// those with a fingerprint in `prints`, for `lost` (`refind` looks for them, cleanup holds
/// meanwhile), and those without, which can't be found again: holding cleanup for them would be
/// for good, so they're only logged.
pub fn stray_stars(favs: &std::collections::BTreeSet<String>, prints: &Prints, folder: &str, archive: &str) -> (std::collections::BTreeSet<String>, Vec<String>) {
    let printed: std::collections::HashSet<String> = prints.keys().map(|k| fold(k)).collect();
    let outside = |k: &&String| [folder, archive].iter().all(|r| r.trim().is_empty() || relative(k, r).is_none());
    let (lost, unknown): (Vec<String>, Vec<String>) = favs.iter().filter(outside).cloned().partition(|k| printed.contains(&fold(k)));
    (lost.into_iter().collect(), unknown)
}

/// Once, the first start of a version with lost.json (it's written even when empty, so it marks
/// the pass done; it also outlives a settings reset, unlike a setting): adds `stray_stars` to
/// the lost clips and saves them, logging the ones that can't be found again.
pub fn adopt_stray_stars(favs: &std::collections::BTreeSet<String>, folder: &str, archive: &str) {
    if lost_file().exists() {
        return;
    }
    // Can't be read now: the next start does it.
    let Ok(prints) = prints() else { return };
    let (strays, unknown) = stray_stars(favs, &prints, folder, archive);
    if !strays.is_empty() {
        crate::log::write(&format!("{} starred clips from an earlier clips folder are looked for; auto-cleanup waits until they're found or let go (General > Storage).", strays.len()));
    }
    if !unknown.is_empty() {
        let some: Vec<&str> = unknown.iter().take(10).map(String::as_str).collect();
        crate::log::write(&format!("{} starred clips from an earlier clips folder can't be looked for (never fingerprinted), so they stay as they are: {}{}", unknown.len(), some.join(", "), if unknown.len() > some.len() { ", ..." } else { "" }));
    }
    book().edit(|m| m.lost.extend(strays));
    book().save_stars_again(false);
}

/// How many of the `lost` clips are starred: auto-cleanup holds off while there are any.
pub fn lost_stars(lost: &std::collections::BTreeSet<String>, favs: &std::collections::BTreeSet<String>) -> usize {
    lost.iter().filter(|k| favs.contains(*k)).count()
}

/// The folders of the user's own files (Videos, Pictures, Desktop, Documents, Downloads and the
/// user folder itself), where Windows has them on this PC (moved or redirected ones too). Looked up
/// once.
pub fn known_folders() -> &'static [(&'static str, PathBuf)] {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    static KNOWN: std::sync::OnceLock<Vec<(&'static str, PathBuf)>> = std::sync::OnceLock::new();
    KNOWN.get_or_init(|| {
        let ids = [("Videos", FOLDERID_Videos), ("Pictures", FOLDERID_Pictures), ("Desktop", FOLDERID_Desktop), ("Documents", FOLDERID_Documents), ("Downloads", FOLDERID_Downloads), ("user", FOLDERID_Profile)];
        ids.into_iter()
            .filter_map(|(name, id)| unsafe {
                let p = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
                let path = p.to_string().ok();
                CoTaskMemFree(Some(p.0 as *const _));
                Some((name, PathBuf::from(path?)))
            })
            .collect()
    })
}

/// Why auto-cleanup and the archive must leave `folder` alone, or None if they can work in it.
/// They act on every video and picture in it and in the folders right inside it, so a drive's top
/// folder, one of the `known` folders (`known_folders`) or a folder holding one would take the
/// user's own files too. A folder of its own inside one (Videos\Replay Vault Clips) is fine.
pub fn shared_folder(folder: &str, known: &[(&str, PathBuf)]) -> Option<String> {
    let tidy = tidy(folder.trim());
    if tidy.is_empty() {
        return None;
    }
    let parts = Path::new(&tidy).components().count();
    // "D:\" is a prefix and a root; "\\nas\share" is one prefix, with its root.
    if parts <= 2 && Path::new(&tidy).has_root() {
        let top = tidy.trim_end_matches('\\');
        return Some(if tidy.starts_with(r"\\") { format!("the top of {top}") } else { format!("the top of drive {top}") });
    }
    let f = tidy.to_lowercase();
    if let Some((name, _)) = known.iter().find(|(_, k)| fold(&k.display().to_string()) == f) {
        return Some(format!("your {name} folder"));
    }
    let holds = known.iter().find(|(_, k)| k.parent().is_some_and(|p| fold(&p.display().to_string()) == f));
    holds.map(|(name, _)| format!("the folder that holds your {name} folder"))
}

/// `shared_folder`, unless the user said to use `folder` anyway: `ok` is the folder they
/// confirmed (Config::shared_folder_ok), which counts only while it's this same folder (compared
/// folded), so changing the clips folder asks again. `real` is `folder` and `ok` is the confirmed
/// one in their final forms (`final_path`), or as typed when those couldn't be worked out: so a
/// link to a shared folder is caught, and a confirm holds for the same folder written another way
/// but for no other. `folder` is judged both as typed and as `real`.
pub fn rules_off(folder: &str, real: &str, ok: &str, known: &[(&str, PathBuf)]) -> Option<String> {
    let confirmed = !ok.trim().is_empty() && fold(real.trim()) == fold(ok.trim());
    if confirmed { None } else { shared_folder(real, known).or_else(|| shared_folder(folder, known)) }
}

/// `path` the way Windows finally has it, `tidy`: links and junctions, SUBST and mapped drives,
/// short names and `.` or `..` followed. None when it can't be (not there, or the NAS is off).
/// File I/O that can wait on a NAS, so never on the UI thread.
pub fn final_path(path: &str) -> Option<String> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    std::fs::canonicalize(path).ok().map(|p| tidy(&p.display().to_string()))
}

/// `known`, with each folder also in its final form (`final_path`) when that's written another
/// way, so the clips folder's final form is compared with theirs.
fn with_final(known: &[(&'static str, PathBuf)]) -> Vec<(&'static str, PathBuf)> {
    let mut out = known.to_vec();
    for (name, path) in known {
        let text = path.display().to_string();
        if let Some(real) = final_path(&text).filter(|r| fold(r) != fold(&text)) {
            out.push((name, PathBuf::from(real)));
        }
    }
    out
}

/// `rules_off` with `folder` and `ok` followed to their final forms (`final_path`) where they can
/// be, among `known` (already `with_final`).
fn folder_risk_in(folder: &str, ok: &str, known: &[(&str, PathBuf)]) -> Option<String> {
    let real = |p: &str| final_path(p).unwrap_or_else(|| p.trim().to_string());
    rules_off(folder, &real(folder), &real(ok), known)
}

/// `rules_off` for this PC, with the folders followed to where they really are. File I/O, so for
/// the cleanup and archive threads, or off the UI thread.
pub fn folder_risk(folder: &str, ok: &str) -> Option<String> {
    static KNOWN: std::sync::OnceLock<Vec<(&'static str, PathBuf)>> = std::sync::OnceLock::new();
    folder_risk_in(folder, ok, KNOWN.get_or_init(|| with_final(known_folders())))
}

/// Auto-cleanup limits; None is no limit.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Cleanup {
    pub max_bytes: Option<u64>,
    pub max_age: Option<std::time::Duration>,
}

/// Clips this new are never cleaned up, so there's time to star them.
const GRACE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// What auto-cleanup would move to the Recycle Bin, oldest first: clips older than the age limit,
/// then the oldest until the rest fit under the size limit. Favorites are never picked and don't
/// count toward the size, nor do clips the user took back out of the Recycle Bin (`before`: what
/// cleanup recycled before, see `recycled_before`). The preview and the real pass both go by this.
pub fn cleanup_plan(clips: &[Clip], favs: &std::collections::BTreeSet<String>, before: &Recycled, rule: Cleanup, now: SystemTime) -> Vec<PathBuf> {
    let age = |c: &Clip| now.duration_since(c.since).unwrap_or_default();
    // Compared without case or slashes: a star filed under the folder typed another way still counts.
    let favs: std::collections::HashSet<String> = favs.iter().map(|k| fold(k)).collect();
    let mut others: Vec<&Clip> = clips.iter().filter(|c| !favs.contains(&fold(&c.path.display().to_string())) && !before.contains(&recycled_mark(c))).collect();
    let mut total: u64 = others.iter().map(|c| c.bytes).sum();
    // Clips copied in together are as old as each other here: then by their own date.
    others.sort_by_key(|c| (c.since, c.modified));
    let mut out = Vec::new();
    for c in others.into_iter().filter(|c| age(c) >= GRACE) {
        let too_old = rule.max_age.is_some_and(|max| age(c) > max);
        let too_big = rule.max_bytes.is_some_and(|max| total > max);
        if too_old || too_big {
            total -= c.bytes;
            out.push(c.path.clone());
        }
    }
    out
}

/// The clips auto-cleanup moved to the Recycle Bin (`recycled_mark`), kept in recycled.json. One of
/// them in the clips folder again was put back by the user, so it's never taken a second time.
pub type Recycled = std::collections::BTreeSet<String>;

/// At most this many are remembered; past that the ones with the oldest clips go.
const RECYCLED_MAX: usize = 10_000;

/// How a clip is known again after a trip through the Recycle Bin, whatever it's called by then: its
/// date to the nanosecond, then its size. In order of date.
fn recycled_mark(c: &Clip) -> String {
    format!("{:020}:{}", c.modified.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos(), c.bytes)
}

fn recycled_file() -> PathBuf {
    crate::config::dir().join("recycled.json")
}

/// What's in recycled.json, with any that couldn't be saved there yet.
static RECYCLED: Mutex<Recycled> = Mutex::new(Recycled::new());

/// What auto-cleanup recycled before, as last read or added to, for its preview.
pub fn recycled_before() -> Recycled {
    RECYCLED.lock().unwrap().clone()
}

/// Puts what's in `file` and in `known` together, in both. An error if the file can't be read; if it
/// can't be saved, `known` still has them all, for the next time.
fn sync_recycled(file: &Path, known: &Mutex<Recycled>) -> Result<Recycled, Unread> {
    let _guard = STORES.lock();
    let saved: Recycled = read_or_new(file, READ_TRIES)?;
    let mut all = known.lock().unwrap();
    all.extend(saved.iter().cloned());
    while all.len() > RECYCLED_MAX {
        all.pop_first();
    }
    if *all != saved {
        save_unlocked(file, &*all, false);
    }
    Ok(all.clone())
}

/// Tells when the PC's clock was changed, by how far it moved against the time gone by (which counts
/// sleep too): then every clip looks older or newer than it is. Across a restart (`resume`) there's
/// only how it stood the last time.
struct Clock {
    seen: (SystemTime, std::time::Instant),
    /// How much longer it has to go on steadily.
    wait: std::time::Duration,
    /// When it was last saved (`clock_steady_in`).
    saved: Option<std::time::Instant>,
}

impl Clock {
    /// The clock has to go on steadily this long after a jump, so there's time to set it right.
    const STEADY: std::time::Duration = std::time::Duration::from_secs(3600);
    /// Windows sets it right by seconds now and then; that's no jump.
    const SLACK: std::time::Duration = std::time::Duration::from_secs(5 * 60);
    /// Longer than this since the app last ran, and the clock may well be wrong. A PC that was only
    /// off that long waits an hour for nothing; one used once a week doesn't.
    const AWAY: std::time::Duration = std::time::Duration::from_secs(8 * 86_400);

    /// The clock at start, given what was `saved` of it (`Holds::clock`): one that went back, or on by
    /// more than `AWAY`, counts as changed, and a wait that was running goes on.
    fn resume(saved: Option<(u64, u64)>, now: SystemTime, at: std::time::Instant) -> Clock {
        let secs = std::time::Duration::from_secs;
        let wait = saved.map_or(secs(0), |(seen, left)| {
            let gap = SystemTime::UNIX_EPOCH.checked_add(secs(seen)).map(|seen| now.duration_since(seen).map_err(|e| e.duration()));
            match gap {
                Some(Ok(on)) if on <= Self::AWAY => secs(left).min(Self::STEADY),
                Some(Err(back)) if back <= Self::SLACK => secs(left).min(Self::STEADY),
                _ => {
                    crate::log::write("The PC's clock went back, or on by more than a week, since the app last ran, so auto-cleanup and the archive wait an hour before they go by it.");
                    Self::STEADY
                }
            }
        });
        Clock { seen: (now, at), wait, saved: None }
    }

    /// Whether the clock, `now` at the moment `at`, can be gone by. Asked at every pass.
    fn steady(&mut self, now: SystemTime, at: std::time::Instant) -> bool {
        let gone = at.duration_since(self.seen.1);
        let expected = self.seen.0 + gone;
        let off = now.duration_since(expected).unwrap_or_else(|e| e.duration());
        self.seen = (now, at);
        if off > Self::SLACK {
            self.wait = Self::STEADY;
            crate::log::write("The PC's clock was changed, so auto-cleanup and the archive wait an hour before they go by it.");
        } else {
            self.wait = self.wait.saturating_sub(gone);
        }
        self.wait.is_zero()
    }
}

/// `t` as `Holds::clock` keeps it, in seconds.
fn since_epoch(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// The clock as auto-cleanup and the archive watch it; None until the first look.
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
/// How much longer they wait for it, in seconds, for the window.
static CLOCK_WAIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many minutes auto-cleanup and the archive still wait as the PC's clock was changed, if they do.
pub fn clock_wait() -> Option<u64> {
    let secs = CLOCK_WAIT.load(std::sync::atomic::Ordering::Relaxed);
    (secs > 0).then(|| secs.div_ceil(60))
}

/// Why auto-cleanup and the archive can't tell whether anything holds them, for the window.
pub static HOLDS_UNREAD: Mutex<Option<String>> = Mutex::new(None);

/// Whether auto-cleanup and the archive may run as far as the holds' file and the PC's clock go: it can
/// be read (if not, `HOLDS_UNREAD` says why, and the log once), and the clock can be gone by (`Clock`).
fn clock_steady() -> bool {
    let why = edit_holds(&holds_file(), false, |_| ()).err().map(|e| e.to_string());
    let before = std::mem::replace(&mut *HOLDS_UNREAD.lock().unwrap(), why.clone());
    if let Some(why) = why {
        if before.is_none() {
            crate::log::write(&format!("Auto-cleanup and the archive are holding off: {why}."));
        }
        return false;
    }
    let mut clock = CLOCK.lock().unwrap();
    let steady = clock_steady_in(&holds_file(), &mut clock, SystemTime::now(), std::time::Instant::now());
    CLOCK_WAIT.store(clock.as_ref().map_or(0, |c| c.wait.as_secs_f64().ceil() as u64), std::sync::atomic::Ordering::Relaxed);
    steady
}

/// `clock_steady` with the clock kept in `file` across restarts: at each look while it waits, so
/// short runs of the app add up to the hour, and else every few minutes.
fn clock_steady_in(file: &Path, clock: &mut Option<Clock>, now: SystemTime, at: std::time::Instant) -> bool {
    if clock.is_none() {
        // Can't be read now: it isn't known whether a wait was running.
        let Ok(saved) = edit_holds(file, false, |h| h.clock) else { return false };
        *clock = Some(Clock::resume(saved, now, at));
    }
    let Some(c) = clock else { return false };
    let steady = c.steady(now, at);
    if !steady || c.saved.is_none_or(|s| at.duration_since(s) >= Clock::SLACK) {
        let seen = since_epoch(now);
        let left = c.wait.as_secs_f64().ceil() as u64;
        // Not saved: the next look tries again.
        if edit_holds(file, false, |h| h.clock = Some((seen, left))).is_ok() {
            c.saved = Some(at);
        }
    }
    steady
}

static CLEANUP: Mutex<Option<(String, Cleanup, String)>> = Mutex::new(None);

/// Held (shared) by each auto-cleanup and archive pass while it works, so `tidy` can tell one is
/// running (`passes_idle`) and keep out of the clips folder meanwhile. Taken first, never while
/// holding upload.rs's LOCK, STORES or write_json's LOCK.
static PASSES: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// One pass's hold on `PASSES`.
fn pass_running() -> std::sync::RwLockReadGuard<'static, ()> {
    PASSES.read().unwrap_or_else(|e| e.into_inner())
}

/// A hold that keeps auto-cleanup and archive passes from starting, if none is running now;
/// None while one is. The holder must not take upload.rs's LOCK, STORES or write_json's LOCK.
pub(crate) fn passes_idle() -> Option<std::sync::RwLockWriteGuard<'static, ()>> {
    match PASSES.try_write() {
        Ok(g) => Some(g),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// The folder and limits auto-cleanup works with, and the folder it may work in anyway (`ok`, see
/// `rules_off`), from the saved settings.
pub fn set_cleanup(folder: &str, ok: &str, rule: Cleanup) {
    *CLEANUP.lock().unwrap() = Some((folder.to_string(), rule, ok.to_string()));
}

/// The stars auto-cleanup goes by in the clips folder `folder`, from `book` and the folder they were
/// `filed` against, or why it holds off: any of them can't be read, or some starred clip would look
/// like any other.
fn cleanup_stars(book: &Book, filed: &Path, folder: &str) -> Result<std::collections::BTreeSet<String>, String> {
    // The stars here couldn't all be saved under this folder: some would look unstarred.
    if unfiled(read_filed(filed).map_err(|e| e.to_string())?.as_deref(), folder) {
        return Err(format!("the stars, tags, notes or share links aren't all saved for the clips folder {folder} yet (see General > Storage)"));
    }
    let favs = book.sure_stars()?;
    // Starred clips from an old clips folder that weren't found: they'd look like any other clip.
    let gone = book.lost.load().map_err(|e| e.to_string())?;
    if held(&book.lost.file).map_err(|e| e.to_string())? {
        return Err("the list of starred clips it couldn't find was put back from a backup, so some may be missing; it goes on once you say so in General > Storage".into());
    }
    match lost_stars(&gone, &favs) {
        0 => Ok(favs),
        n => Err(format!("{n} starred clips from an earlier clips folder weren't found (see General > Storage)")),
    }
}

/// Saves the marks that couldn't be yet, whether or not there's a cleanup rule: in the tray nothing
/// else may wake the window's own tries (`App::tend_stores`).
fn save_waiting(book: &Book) {
    if book.unsaved() {
        book.save(true);
    }
}

/// Once a minute, moves what `cleanup_plan` picks to the Recycle Bin. A clip that can't be moved
/// (open somewhere, or one the Recycle Bin wouldn't surely take: see `recycle_unasked`) is left
/// alone after that. With the bin full, the rest wait until there's room in it again.
pub fn start_cleanup() {
    let mut skipped = std::collections::HashSet::new();
    let (mut held, mut risky, mut full) = (false, false, false);
    // For the preview and what General > Storage says, until the first pass.
    std::thread::spawn(|| {
        _ = sync_recycled(&recycled_file(), &RECYCLED);
        clock_steady();
    });
    every(60, &CLEANUP, move |(folder, rule, ok)| {
        save_waiting(book());
        crate::upload::save();
        let now = SystemTime::now();
        if !clock_steady() {
            return;
        }
        if rule == Cleanup::default() || folder.is_empty() {
            return;
        }
        let _pass = pass_running();
        // It would take the user's own videos and pictures too.
        if let Some(why) = folder_risk(&folder, &ok) {
            if !risky {
                crate::log::write(&format!("Auto-cleanup is off: the clips folder {folder} is {why}, where it would also remove your own videos and pictures."));
            }
            risky = true;
            return;
        }
        risky = false;
        let stars = cleanup_stars(book(), &filed_file(), &folder);
        let (favs, before) = match stars.and_then(|f| Ok((f, sync_recycled(&recycled_file(), &RECYCLED).map_err(|e| e.to_string())?))) {
            Ok(read) => read,
            Err(why) => {
                if !held {
                    crate::log::write(&format!("Auto-cleanup is holding off: {why}."));
                }
                held = true;
                return;
            }
        };
        held = false;
        let clips = list(&folder, usize::MAX);
        let listed: HashMap<&Path, &Clip> = clips.iter().map(|c| (c.path.as_path(), c)).collect();
        let plan = cleanup_plan(&clips, &favs, &before, rule, now).into_iter().map(|p| (listed[p.as_path()].bytes, p)).map(|(n, p)| (p, n)).collect();
        let waiting = cleanup_pass(plan, &mut skipped, || book().sure_stars(), bin_of, recycle_unasked, |path| {
            // Put back by the user, it stays.
            RECYCLED.lock().unwrap().insert(recycled_mark(listed[path]));
            _ = sync_recycled(&recycled_file(), &RECYCLED);
            // Its tags and note go too, as when it's recycled in the window.
            moved(path, None, false, true);
            // Its share link too: nothing would show it any more. Before the window hears of the
            // clip, so it reads the links without this one.
            if let Err(e) = crate::upload::delete_link(path) {
                crate::log::write(&format!("Auto-cleanup couldn't delete the share link of {}: {e:#}", path.display()));
            }
            MOVED.lock().unwrap().push((path.to_path_buf(), None));
            crate::log::write(&format!("Auto-cleanup moved {} to the Recycle Bin (its drive was checked to have one that takes it).", path.display()));
        });
        if waiting > 0 && !full {
            crate::log::write(&format!("Auto-cleanup is waiting with {}: the Recycle Bin is full, and Windows would delete the oldest things in it for good. It goes on once there's room.", crate::count(waiting, "clip")));
        }
        full = waiting > 0;
    });
}

/// One auto-cleanup pass: moves each clip in `plan` to the Recycle Bin with `recycle`, then calls
/// `done` for it. One starred since the plan was made is spared: `favorites` is asked again before
/// each, and the pass ends when they can't be told any more.
/// One that can't be moved is logged and goes in `skipped`, which is left alone from then on.
/// Each clip is counted against what the Recycle Bin on its drive (`bin`) still takes: from the
/// first that doesn't fit, that drive's clips wait, so nothing in the bin is dropped for them and
/// the oldest still go first. Returns how many wait.
fn cleanup_pass(plan: Vec<(PathBuf, u64)>, skipped: &mut std::collections::HashSet<PathBuf>, favorites: impl Fn() -> Result<std::collections::BTreeSet<String>, String>, bin: impl Fn(&Path) -> Option<(String, Bin)>, recycle: impl Fn(&Path) -> anyhow::Result<()>, mut done: impl FnMut(&Path)) -> usize {
    // By drive: what its bin holds by our own count, or None once it's full.
    let mut bins: HashMap<String, Option<u64>> = HashMap::new();
    let mut waiting = 0;
    for (path, size) in plan {
        if skipped.contains(&path) {
            continue;
        }
        let favs = match favorites() {
            Ok(favs) => favs,
            Err(why) => {
                crate::log::write(&format!("Auto-cleanup stopped, to go on later: {why}."));
                return waiting;
            }
        };
        if stored_key(favs.iter(), &path).is_some() {
            continue;
        }
        // Not told, or one that wouldn't take it even when empty: `recycle` says why.
        let bin = bin(&path);
        if let Some((drive, bin)) = &bin
            && bin_refuses(*bin, size).is_none()
        {
            let holds = bins.entry(drive.clone()).or_insert(Some(bin.used));
            match holds {
                Some(n) if size <= bin_room(*bin, *n) => *n = (*n).max(bin.used) + size,
                _ => {
                    *holds = None;
                    waiting += 1;
                    continue;
                }
            }
        }
        match recycle(&path) {
            Ok(()) => done(&path),
            // It filled up since it was asked just above.
            Err(e) if e.is::<BinFull>() => {
                bins.extend(bin.map(|(drive, _)| (drive, None)));
                waiting += 1;
            }
            Err(e) => {
                crate::log::write(&format!("Auto-cleanup left {} alone: {e:#}", path.display()));
                skipped.insert(path);
            }
        }
    }
    waiting
}

/// On a thread of its own, every `secs` seconds: `pass` with the rule in `slot`, unless it's None.
fn every<T: Clone + Send + 'static>(secs: u64, slot: &'static Mutex<Option<T>>, mut pass: impl FnMut(T) + Send + 'static) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(secs));
            let rule = slot.lock().unwrap().clone();
            if let Some(rule) = rule {
                pass(rule);
            }
        }
    });
}

/// Archive: the folder old clips move to (another drive or a NAS), and after how long.
#[derive(Clone, PartialEq, Debug)]
pub struct Archive {
    pub dir: PathBuf,
    pub after: std::time::Duration,
}

/// What the archive would move, oldest first: clips older than `after` (never one from the last
/// 10 minutes).
pub fn archive_plan(clips: &[Clip], after: std::time::Duration, now: SystemTime) -> Vec<&Clip> {
    let mut out: Vec<&Clip> = clips.iter().filter(|c| now.duration_since(c.since).unwrap_or_default() > after.max(GRACE)).collect();
    out.sort_by_key(|c| (c.since, c.modified));
    out
}

/// Whether `dir` is the clips folder or inside it (archived clips would be listed, and cleaned up, again).
pub fn inside(dir: &str, folder: &str) -> bool {
    let lower = |s: &str| PathBuf::from(s.to_lowercase());
    lower(dir).starts_with(lower(folder))
}

/// The clips in the archive folder and its game folders, newest first; None if it isn't there
/// (the drive or NAS is off).
pub fn archived(dir: &Path) -> Option<Vec<Clip>> {
    dir.is_dir().then(|| list(&dir.to_string_lossy(), usize::MAX))
}

static ARCHIVE: Mutex<Option<(String, Archive, String)>> = Mutex::new(None);
/// Clips the archive moved (old, new) or auto-cleanup recycled (old, None), for the window to follow:
/// what it shows, picks and queues. Their marks went along already (`moved`).
static MOVED: Mutex<Vec<(PathBuf, Option<PathBuf>)>> = Mutex::new(Vec::new());

pub fn take_moved() -> Vec<(PathBuf, Option<PathBuf>)> {
    std::mem::take(&mut MOVED.lock().unwrap())
}

/// Why an archive pass ended before its last clip. The rest wait; none of them is given up on.
#[derive(PartialEq, Clone, Debug)]
enum ArchiveStop {
    /// The archive's drive or NAS isn't there any more.
    Gone,
    /// Its drive is full.
    Full,
    /// Its drive can't say that a copy is on the disk (`flush`), so no original may go.
    NoFlush,
    /// The app may not write in it, or its drive is write-protected.
    Denied,
    /// The stars, tags or notes can't be read, so they couldn't go along.
    Unread(String),
}

/// Whether moving a clip failed for a reason that would stop every other clip too, given whether
/// the archive folder is still there and `writes`, whether the app can write in it (asked only when
/// access was denied, as that may be the clip's doing); None if it's about that clip (open somewhere, say).
fn archive_stop(e: &std::io::Error, there: bool, writes: impl FnOnce() -> bool) -> Option<ArchiveStop> {
    use std::io::ErrorKind::{QuotaExceeded, StorageFull, Unsupported};
    match e.kind() {
        Unsupported => Some(ArchiveStop::NoFlush),
        StorageFull | QuotaExceeded => Some(ArchiveStop::Full),
        // The drive or network dropped, though it may be back already: not ready, the network
        // errors (path, busy, device, adapter, name gone...), timed out, device gone, unreachable.
        _ if there && (e.raw_os_error() == Some(19) || e.raw_os_error() == Some(5) && !writes()) => Some(ArchiveStop::Denied),
        _ if !there || matches!(e.raw_os_error(), Some(21 | 51 | 53..=55 | 59 | 64 | 65 | 67 | 121 | 433 | 1167 | 1231 | 1232 | 1236)) => Some(ArchiveStop::Gone),
        _ => None,
    }
}

/// One archive pass: moves each clip in `plan` into its folder there with `shift`, then calls `done`
/// with where it was and is. Before each, `ready` says if the stars, tags and notes can go along.
/// One that can't be moved is logged and goes in `skipped`, which is left alone from then on; when
/// it's the archive that failed (`there`: whether its folder is, `writes`: whether that can be written
/// in), the pass ends, saying why. A game folder in it that can't be only keeps its own clips waiting.
fn archive_pass(plan: Vec<(PathBuf, PathBuf)>, skipped: &mut std::collections::HashSet<PathBuf>, ready: impl Fn() -> Result<(), String>, there: impl Fn() -> bool, writes: impl Fn() -> bool, shift: impl Fn(&Path, &Path) -> std::io::Result<PathBuf>, mut done: impl FnMut(&Path, &Path)) -> Option<ArchiveStop> {
    for (path, dir) in plan {
        if skipped.contains(&path) {
            continue;
        }
        if let Err(why) = ready() {
            return Some(ArchiveStop::Unread(why));
        }
        match shift(&path, &dir) {
            Ok(new) => done(&path, &new),
            Err(e) => match archive_stop(&e, there(), &writes) {
                Some(stop) => return Some(stop),
                None => {
                    crate::log::write(&format!("Archive left {} alone: {e}", path.display()));
                    skipped.insert(path);
                }
            },
        }
    }
    None
}

/// Whether a file can be made, renamed and removed in `dir`: tried with an empty one that Windows
/// removes as it's closed.
fn can_write(dir: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Foundation::GENERIC_WRITE;
    use windows::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_DELETE_ON_CLOSE};
    let file = dir.join(format!("replay-vault-check-{}.tmp", crate::config::random_hex()));
    std::fs::OpenOptions::new().write(true).create_new(true).access_mode(GENERIC_WRITE.0 | DELETE.0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0).open(file).is_ok()
}

/// Whether the stars, tags, notes and fingerprints can all be read now, or why not.
fn marks_readable() -> Result<(), String> {
    let (favs, tags, notes, lost) = book().load();
    favs.map(drop).and(tags.map(drop)).and(notes.map(drop)).and(lost.map(drop)).and(prints().map(drop)).map_err(|e| e.to_string())
}

/// What General > Storage says while the archive's drive is there but takes no more clips.
pub static ARCHIVE_WAITS: Mutex<Option<&'static str>> = Mutex::new(None);

/// The archive folder whose drive can't flush, until another is picked (or the app restarts).
static NO_FLUSH: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Set while the archive folder wasn't there the last time it was looked for.
pub static ARCHIVE_MISSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The clips folder and archive rule to work with, and the folder it may work in anyway (`ok`, see
/// `rules_off`), from the saved settings; None is off.
pub fn set_archive(folder: &str, ok: &str, rule: Option<Archive>) {
    // Said of the folder before; the next pass tells of this one.
    if ARCHIVE.lock().unwrap().as_ref().map(|(_, r, _)| &r.dir) != rule.as_ref().map(|r| &r.dir) {
        *ARCHIVE_WAITS.lock().unwrap() = None;
        // Picked again later, it's tried again: another drive may be there by then.
        *NO_FLUSH.lock().unwrap() = None;
    }
    *ARCHIVE.lock().unwrap() = rule.map(|r| (folder.to_string(), r, ok.to_string()));
}

/// Every 5 minutes, moves what `archive_plan` picks into the archive's folder of the same name
/// (VALORANT\x.mp4 to <archive>\VALORANT\x.mp4), with its star, tags, note and share link. If the
/// archive folder isn't there (a NAS that's off) or its drive is full, also partway through, the
/// rest wait for it, saying so in the log once.
pub fn start_archive() {
    use std::sync::atomic::Ordering::Relaxed;
    let mut skipped = std::collections::HashSet::new();
    let mut held = false;
    // Why the last pass stopped.
    let mut stopped = None;
    every(300, &ARCHIVE, move |(folder, rule, ok)| {
        let now = SystemTime::now();
        if !clock_steady() {
            return;
        }
        let _pass = pass_running();
        if let Some(why) = folder_risk(&folder, &ok) {
            if !held {
                crate::log::write(&format!("The archive is off: the clips folder {folder} is {why}, where it would also move your own videos and pictures."));
            }
            held = true;
            return;
        }
        held = false;
        if !rule.dir.is_dir() {
            if !ARCHIVE_MISSING.swap(true, Relaxed) {
                crate::log::write(&format!("Archive folder {} isn't there (drive or NAS off?); clips wait until it's back.", rule.dir.display()));
            }
            return;
        }
        if ARCHIVE_MISSING.swap(false, Relaxed) {
            crate::log::write("The archive folder is back; clips move there again.");
            // Some may have failed only because it was going away.
            skipped.clear();
        }
        // Each try would copy a whole clip for nothing.
        if NO_FLUSH.lock().unwrap().as_ref() == Some(&rule.dir) {
            return;
        }
        let clips = list(&folder, usize::MAX);
        let plan = archive_plan(&clips, rule.after, now).into_iter().map(|c| (c.path.clone(), c.group.as_ref().map_or(rule.dir.clone(), |g| rule.dir.join(g)))).collect();
        let stop = archive_pass(plan, &mut skipped, marks_readable, || rule.dir.is_dir(), || can_write(&rule.dir), |path, dir| move_into(path, dir, ""), |old, new| {
            moved(old, Some(new), false, true);
            MOVED.lock().unwrap().push((old.to_path_buf(), Some(new.to_path_buf())));
            crate::log::write(&format!("Archived {} to {}.", old.display(), new.display()));
        });
        let (why, shown) = match &stop {
            None => (String::new(), None),
            Some(ArchiveStop::Gone) => ("its drive or NAS dropped".to_string(), None),
            Some(ArchiveStop::Full) => ("its drive is full".into(), Some("That folder's drive is full. Clips wait until there's room, then go on by themselves.")),
            Some(ArchiveStop::NoFlush) => ("its drive can't confirm that a copy is safely stored, so no clip is removed for one. That's tried again after a restart, or when the folder is picked again".into(), Some("That folder's drive can't confirm that a copy is safely stored, so clips stay where they are. Pick a folder on another drive.")),
            Some(ArchiveStop::Denied) => ("it can't be written to (no permission, or write-protected)".into(), Some("That folder can't be written to (no permission, or its drive is write-protected). Clips wait until it can be, then go on by themselves.")),
            Some(ArchiveStop::Unread(why)) => (why.clone(), None),
        };
        if stop.is_some() && stop != stopped {
            crate::log::write(&format!("The archive in {} stopped, and the other clips wait: {why}.", rule.dir.display()));
        }
        if stop == Some(ArchiveStop::Gone) {
            ARCHIVE_MISSING.store(true, Relaxed);
        }
        if stop == Some(ArchiveStop::NoFlush) {
            *NO_FLUSH.lock().unwrap() = Some(rule.dir);
        }
        *ARCHIVE_WAITS.lock().unwrap() = shown;
        stopped = stop;
    });
}

/// Puts the file on the clipboard the way File Explorer's Copy does, so it pastes into Discord,
/// a chat or a folder as the file itself.
pub fn copy_file(path: &Path) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GHND, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::DROPFILES;
    // A DROPFILES header, then the paths as UTF-16, ending with an extra NUL.
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let header = std::mem::size_of::<DROPFILES>();
    unsafe {
        let mem = GlobalAlloc(GHND, header + wide.len() * 2)?;
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            anyhow::bail!("Windows couldn't make room for it on the clipboard");
        }
        let drop = p as *mut DROPFILES;
        (*drop).pFiles = header as u32;
        (*drop).fWide = true.into();
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p.add(header), wide.len() * 2);
        let _ = GlobalUnlock(mem);
        // With no owner window, Windows may refuse the data.
        if let Err(e) = OpenClipboard(crate::overlay::hwnd()) {
            let _ = GlobalFree(Some(mem));
            return Err(e.into());
        }
        // Once set, the clipboard owns the memory.
        let set = EmptyClipboard().and_then(|()| SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(mem.0))));
        let _ = CloseClipboard();
        if let Err(e) = set {
            let _ = GlobalFree(Some(mem));
            return Err(e.into());
        }
    }
    Ok(())
}

/// Opens a file with its default app (the always-on-top window hides so it isn't in the way), or
/// shows it selected in File Explorer (the window stays open behind Explorer).
pub fn open(path: &Path, reveal: bool) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
    let mut cmd = std::process::Command::new(crate::recorder::windows_exe("explorer.exe"));
    if reveal {
        // explorer wants /select,"path" as one argument.
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
    } else {
        cmd.arg(path);
    }
    let _ = cmd.spawn();
    if reveal {
        crate::overlay::drop_to_normal();
    } else {
        crate::overlay::hide();
    }
}

/// Free bytes on the drive holding `folder` (for this user).
pub fn free_space(folder: &str) -> Option<u64> {
    let mut free = 0u64;
    let dir = windows::core::HSTRING::from(folder);
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&dir, Some(&mut free), None, None).ok()? };
    Some(free)
}

/// A clip's still frame and length, once worked out.
pub struct Preview {
    pub frame: Option<media::Frame>,
    pub secs: Option<f64>,
    /// The width asked for.
    pub width: usize,
}

/// Makes thumbnails and frame previews on one background thread, so the window never waits on a
/// video decode. Results are keyed by (path, time in tenths of a second). The newest request goes
/// first, and one not asked for again in the last frame or the one before (its card scrolled out
/// of view, or the page changed) is dropped instead of decoded.
pub struct Previews {
    queue: Arc<(Mutex<Queue>, std::sync::Condvar)>,
}

type PreviewKey = (PathBuf, u32);

/// How long the graphics card is held (`media::Card`) after the last preview.
const CARD_KEPT: std::time::Duration = std::time::Duration::from_secs(2);

/// The previews asked for, being made and made, shared with the thread making them.
#[derive(Default)]
struct Queue {
    want: HashMap<PreviewKey, Want>,
    /// The one being made, and whether it was forgotten meanwhile (it's then let go when done).
    busy: Option<(PreviewKey, bool)>,
    done: HashMap<PreviewKey, Preview>,
    /// The newest frame of the window that asked for any; how many requests have been made.
    frame: u64,
    asked: u64,
    /// The window was hidden: the graphics card is let go.
    rest: bool,
    /// Previews was dropped: the thread ends.
    closed: bool,
}

/// A preview asked for: its width, whether a keyframe will do, the window frame it was last asked
/// in and its place among the requests.
struct Want {
    width: usize,
    quick: bool,
    frame: u64,
    order: u64,
}

impl Queue {
    /// The next preview to make: the newest one asked for, after dropping those not asked for in
    /// the last frame or the one before. None when there's none.
    fn next(&mut self) -> Option<(PreviewKey, Want)> {
        let latest = self.frame;
        self.want.retain(|_, w| w.frame + 1 >= latest);
        let key = self.want.iter().max_by_key(|(_, w)| (w.frame, w.order)).map(|(k, _)| k.clone())?;
        let want = self.want.remove(&key)?;
        self.busy = Some((key.clone(), false));
        Some((key, want))
    }

    /// Keeps a preview just made, unless it was forgotten while it was being made.
    fn finish(&mut self, key: PreviewKey, preview: Preview) {
        if let Some((_, false)) = self.busy.take() {
            self.done.insert(key, preview);
        }
    }

    /// Forgets the previews `keep` says no to: made, asked for, or being made.
    fn forget(&mut self, keep: impl Fn(&PreviewKey) -> bool) {
        self.done.retain(|k, _| keep(k));
        self.want.retain(|k, _| keep(k));
        if let Some((k, forgotten)) = &mut self.busy
            && !keep(k)
        {
            *forgotten = true;
        }
    }
}

impl Previews {
    pub fn new(repaint: impl Fn() + Send + 'static) -> Self {
        let queue: Arc<(Mutex<Queue>, std::sync::Condvar)> = Arc::default();
        let shared = queue.clone();
        std::thread::spawn(move || {
            let (lock, wake) = &*shared;
            let (mut card, mut thumbs) = (media::Card::new(crate::thumbs::dir()), crate::thumbs::Thumbs::new());
            loop {
                let next = {
                    let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if q.closed {
                            return;
                        }
                        if let Some(next) = q.next() {
                            break Some(next);
                        }
                        if std::mem::take(&mut q.rest) {
                            break None;
                        }
                        // With nothing more to make, the card isn't held for long either.
                        if card.held() {
                            let (back, wait) = wake.wait_timeout(q, CARD_KEPT).unwrap_or_else(|e| e.into_inner());
                            q = back;
                            q.rest |= wait.timed_out();
                        } else {
                            q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
                        }
                    }
                };
                // Not under the lock, which the window waits for.
                let Some((key, want)) = next else {
                    card.rest();
                    thumbs.tidy();
                    continue;
                };
                // Only thumbnails are kept on disk, not the frames seen while scrubbing.
                let keep = key.1 == 10 && !want.quick;
                if let Some(p) = keep.then(|| thumbs.load(&key.0, want.width)).flatten() {
                    lock.lock().unwrap_or_else(|e| e.into_inner()).finish(key, p);
                    repaint();
                    continue;
                }
                let made_of = crate::thumbs::stamp(&key.0);
                let secs = media::duration(&key.0).ok();
                // Never past the end (a short clip asked for its 1 s frame).
                let at = (key.1 as f64 / 10.0).min(secs.unwrap_or(0.0) - 0.1).max(0.0);
                let frame = if want.quick { media::keyframe(&key.0, at, want.width) } else { card.frame(&key.0, at, want.width) }.ok();
                let made = Preview { frame, secs, width: want.width };
                if keep && let Some(made_of) = made_of {
                    thumbs.store(&key.0, made_of, &made);
                }
                lock.lock().unwrap_or_else(|e| e.into_inner()).finish(key, made);
                repaint();
            }
        });
        Self { queue }
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The preview of `path` at `at` seconds if it's ready; asks for it otherwise, as of the
    /// window's frame `frame` (egui's cumulative_frame_nr). `quick` takes the keyframe before `at`
    /// (media::keyframe), for scrubbing.
    pub fn get(&mut self, path: &Path, at: f64, width: usize, quick: bool, frame: u64) -> Option<Preview> {
        let key = (path.to_path_buf(), (at * 10.0).round().max(0.0) as u32);
        let mut q = self.queue();
        if let Some(p) = q.done.remove(&key) {
            return Some(p);
        }
        q.frame = q.frame.max(frame);
        if q.busy.as_ref().is_some_and(|(k, _)| *k == key) {
            return None;
        }
        q.asked += 1;
        let order = q.asked;
        match q.want.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut w) => w.get_mut().frame = frame,
            std::collections::hash_map::Entry::Vacant(w) => {
                w.insert(Want { width, quick, frame, order });
                self.queue.1.notify_one();
            }
        }
        None
    }

    /// Drops everything made so far, and lets go of the graphics card; previews are made again when
    /// next asked for.
    pub fn forget(&mut self) {
        self.retain(|_| false);
        self.queue().rest = true;
        self.queue.1.notify_one();
    }

    /// Forgets the previews whose time in tenths `keep` says no to; they're made again when next
    /// asked for.
    pub fn retain(&mut self, keep: impl Fn(u32) -> bool) {
        self.queue().forget(|k| keep(k.1));
    }

    /// Forgets the previews of `path` (another file has its name now), one being made too; they're
    /// made again from that file when next asked for.
    pub fn forget_path(&mut self, path: &Path) {
        self.queue().forget(|k| k.0 != path);
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        self.queue().closed = true;
        self.queue.1.notify_all();
    }
}

/// A time as local calendar fields (year, month, day, hour, minute, weekday 0 = Sunday).
fn local(t: SystemTime) -> Option<(u16, u16, u16, u16, u16, u16)> {
    local_system_time(t).map(|l| (l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wDayOfWeek))
}

/// Local (year, month, day, hour, minute, second).
fn local_full(t: SystemTime) -> Option<(u16, u16, u16, u16, u16, u16)> {
    local_system_time(t).map(|l| (l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wSecond))
}

fn local_system_time(t: SystemTime) -> Option<windows::Win32::Foundation::SYSTEMTIME> {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let unix_100ns = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() / 100;
    let ft = (unix_100ns + 116_444_736_000_000_000) as u64; // 1601 -> 1970
    let ft = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut utc, mut loc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc).ok()?;
    }
    Some(loc)
}

/// The local calendar day of `t`, for grouping.
pub fn day(t: SystemTime) -> (u16, u16, u16) {
    local(t).map_or((0, 0, 0), |(y, m, d, ..)| (y, m, d))
}

/// "Today", "Yesterday", or "Wed, Nov 4" (with the year if it isn't this year), in local time.
pub fn day_label(t: SystemTime) -> String {
    day_heading(local(t).map(|(y, m, d, .., wd)| (y, m, d, wd)), day(SystemTime::now()))
}

/// The heading over clips from local day `d` (year, month, day, weekday with 0 = Sunday) seen on
/// local day `today`: "Today", "Yesterday", or "Wed, Nov 4" (with the year if it isn't this
/// year); "Earlier" when the time couldn't be read. Counted in calendar days, so a clip from just
/// before midnight is Yesterday right after it, even on a day the clocks change.
pub fn day_heading(d: Option<(u16, u16, u16, u16)>, today: (u16, u16, u16)) -> String {
    let Some((y, m, dd, wd)) = d else { return "Earlier".into() };
    match day_number(today) - day_number((y, m, dd)) {
        0 => return "Today".into(),
        1 => return "Yesterday".into(),
        _ => {}
    }
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let label = format!("{}, {} {dd}", DAYS[wd as usize % 7], MONTHS[(m as usize + 11) % 12]);
    if y == today.0 { label } else { format!("{label}, {y}") }
}

/// Days since 1970-01-01 of a calendar date (Howard Hinnant's days_from_civil).
fn day_number((y, m, d): (u16, u16, u16)) -> i64 {
    let (y, m, d) = (y as i64 - (m <= 2) as i64, m as i64, d as i64);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Local "6:42 PM".
pub fn time_label(t: SystemTime) -> String {
    match local(t) {
        Some((.., h, mi, _)) => format!("{}:{mi:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }),
        None => String::new(),
    }
}

/// "12.3 MB" / "1.2 GB".
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.1} MB") }
}

/// A free name next to `src` for a copy marked `tag`: "Clip (trim).mp4", "Clip (trim 2).mp4", ...
/// Always .mp4 except for a GIF: Windows writes the file in the container its extension names,
/// and it has no writer for .mkv or .mov, so a copy of one of those is made as an .mp4. A name
/// whose export is still being made (`export_temp`) counts as taken.
pub fn copy_name(src: &Path, tag: &str) -> PathBuf {
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    let gif = src.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    let ext = if gif { "gif" } else { "mp4" };
    (1..)
        .map(|n| src.with_file_name(if n == 1 { format!("{stem} ({tag}).{ext}") } else { format!("{stem} ({tag} {n}).{ext}") }))
        .find(|p| free_name(p))
        .unwrap()
}

/// A free name in `folder` for a montage made at `now`: "Montage 2026-11-07 10-53-12.mp4", then
/// "... (2).mp4" and so on if that's taken (or being made, see `copy_name`).
pub fn montage_name(folder: &Path, now: SystemTime) -> PathBuf {
    let stem = format!("Montage {}", stamp(now));
    (1..)
        .map(|n| folder.join(if n == 1 { format!("{stem}.mp4") } else { format!("{stem} ({n}).mp4") }))
        .find(|p| free_name(p))
        .unwrap()
}

/// No file has the name `p`, no export is being made for it, and it isn't an app temp's.
fn free_name(p: &Path) -> bool {
    !p.exists() && !export_temp(p).exists() && !temp_named(p)
}

/// Makes an export with `make` under a hidden name (`export_temp` of what `pick` picks first,
/// `copy_name` or `montage_name`), then gives it the name `pick` picks, never over a file: one that
/// took the name meanwhile (a second trim of the same clip) stays, and the export gets the next
/// free name. Something can hold the new file for a moment (antivirus, Explorer's thumbnails), so
/// that's retried for about 5 s; held longer, the whole file is kept under its hidden name and the
/// error says where (`kept_note`). On any other failure, and once `cancelled` before it's named, the
/// hidden file is removed, also as soon as it's let go within about 5 s. Returns the name it got.
/// The hidden file is claimed (`claim`) before `make` writes there, as Windows' writer writes over
/// whatever is at its name: a file already there (a clip renamed to that name in capitals is the
/// same file to Windows) stays as it is, and the export takes the next name.
pub(crate) fn make_export(pick: impl Fn() -> PathBuf, cancelled: impl Fn() -> bool, make: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<PathBuf> {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_SHARING_VIOLATION};
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::{HRESULT, HSTRING};
    let mut out = pick();
    let mut tmp = export_temp(&out);
    // `pick` counts a name whose hidden file is there as taken, so the next one is another.
    let mut claims = 0;
    while let Err(e) = claim(&tmp) {
        anyhow::ensure!(e.kind() == std::io::ErrorKind::AlreadyExists && claims < 10, "couldn't start the new file {}: {e}", tmp.display());
        claims += 1;
        out = pick();
        tmp = export_temp(&out);
    }
    let is = |e: &windows::core::Error, codes: &[windows::Win32::Foundation::WIN32_ERROR]| codes.iter().any(|c| e.code() == HRESULT::from_win32(c.0));
    let mut keep = false;
    let named = make(&tmp).and_then(|()| {
        let from = HSTRING::from(tmp.as_os_str());
        let (mut tries, mut taken) = (0, 0);
        loop {
            anyhow::ensure!(!cancelled(), "stopped");
            // No MOVEFILE_REPLACE_EXISTING: a file already there stays.
            match unsafe { MoveFileExW(&from, &HSTRING::from(out.as_os_str()), MOVE_FILE_FLAGS(0)) } {
                Ok(()) => return Ok(out),
                Err(e) if is(&e, &[ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION]) => {
                    if tries == 10 {
                        keep = true;
                        // In the log too, as the page's message can be replaced by the next one.
                        let note = kept_note(&tmp, &out);
                        crate::log::write(&format!("Couldn't name an export: {note}"));
                        anyhow::bail!("{note}");
                    }
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                // Taken meanwhile: the next free name (`pick` counts this one's hidden file as
                // taking the first). A few times at most, should names keep being taken.
                Err(e) if is(&e, &[ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS]) && taken < 10 => {
                    taken += 1;
                    out = pick();
                }
                Err(e) => anyhow::bail!("couldn't name it {}: {e}", out.file_name().unwrap_or_default().to_string_lossy()),
            }
        }
    });
    if named.is_err() && !keep {
        for _ in 0..10 {
            match std::fs::remove_file(&tmp) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(std::time::Duration::from_millis(500)),
                _ => break,
            }
        }
    }
    named
}

/// What to tell the user when the export `tmp` was made but something held it, so it couldn't be
/// named `out`: where it is and how to keep it, as the tidy-up may recycle it after a day.
fn kept_note(tmp: &Path, out: &Path) -> String {
    let name = out.file_name().unwrap_or_default().to_string_lossy();
    format!(
        "it was made, but another program had it open, so it couldn't be named {name}. It's saved as {}. Rename it to {name} in File Explorer to keep it; the app may move it to the Recycle Bin after a day.",
        tmp.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn montage_names_never_overwrite() {
        let dir = std::env::temp_dir().join("instant-replay-montage-names");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let first = montage_name(&dir, now);
        assert_eq!(first.file_name().unwrap().to_string_lossy(), format!("Montage {}.mp4", stamp(now)));
        std::fs::write(&first, b"x").unwrap();
        let second = montage_name(&dir, now);
        assert_eq!(second.file_name().unwrap().to_string_lossy(), format!("Montage {} (2).mp4", stamp(now)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Previews dropped by `retain` are asked for again; the rest are kept. Uses a clip that
    /// doesn't exist, so nothing is decoded.
    #[test]
    fn previews_retain_forgets_the_rest() {
        let mut p = Previews::new(|| {});
        let path = std::env::temp_dir().join("instant-replay-no-such-clip.mp4");
        assert!(p.get(&path, 1.0, 160, false, 1).is_none());
        assert!(p.get(&path, 5.0, 160, true, 1).is_none());
        while p.queue().done.len() < 2 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        p.retain(|t| t == 10);
        assert_eq!(p.queue().done.len(), 1);
        assert!(p.get(&path, 1.0, 160, false, 1).is_some());
        assert!(p.get(&path, 5.0, 160, true, 1).is_none(), "asked for again, not answered from memory");
    }

    /// A thumbnail is on disk after it's made, and comes from there once the window was hidden: the
    /// clip's video isn't looked at (here it's made unreadable, its size and time as before). A
    /// scrubbing frame isn't kept.
    #[test]
    fn previews_come_back_from_disk() {
        let dir = std::env::temp_dir().join(format!("instant-replay-kept-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("a.mp4");
        media::tests::synth_clip(&clip, 3, [200, 60, 70]);
        let mut p = Previews::new(|| {});
        let mut made = |at: f64, quick: bool| {
            loop {
                if let Some(made) = p.get(&clip, at, 160, quick, 1) {
                    p.forget();
                    return made;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let (first, scrub) = (made(1.0, false), made(2.0, true));
        assert!(first.frame.is_some() && scrub.frame.is_some());
        let m = std::fs::metadata(&clip).unwrap();
        std::fs::write(&clip, vec![0; m.len() as usize]).unwrap();
        std::fs::File::options().write(true).open(&clip).unwrap().set_modified(m.modified().unwrap()).unwrap();
        let again = made(1.0, false);
        assert_eq!(again.secs, first.secs);
        let (a, b) = (again.frame.unwrap(), first.frame.unwrap());
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert!(a.rgba.iter().zip(&b.rgba).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() / (a.rgba.len() as u64) < 4);
        assert!(made(2.0, true).frame.is_none(), "a scrubbing frame was kept");
        crate::thumbs::forget(&clip);
        assert!(made(1.0, false).frame.is_none(), "forgotten");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The newest request is made first; one not asked for again in the last two frames is
    /// dropped; one forgotten while it's being made is let go when done.
    #[test]
    fn previews_go_newest_first_and_drop_stale_ones() {
        let key = |n: &str| (PathBuf::from(n), 10);
        let want = |frame, order| Want { width: 160, quick: false, frame, order };
        let mut q = Queue::default();
        q.want.insert(key("old.mp4"), want(1, 1));
        q.want.insert(key("a.mp4"), want(3, 2));
        q.want.insert(key("b.mp4"), want(3, 3));
        q.want.insert(key("c.mp4"), want(2, 4));
        q.frame = 3;
        let first = q.next().map(|(k, _)| k);
        assert_eq!(first, Some(key("b.mp4")), "asked last, in the newest frame");
        assert!(!q.want.contains_key(&key("old.mp4")), "not asked for in the last two frames: dropped");
        q.finish(key("b.mp4"), Preview { frame: None, secs: Some(1.0), width: 160 });
        assert!(q.done.contains_key(&key("b.mp4")));
        assert_eq!(q.next().map(|(k, _)| k), Some(key("a.mp4")));
        q.forget(|k| k.0 != Path::new("a.mp4"));
        q.finish(key("a.mp4"), Preview { frame: None, secs: None, width: 160 });
        assert!(!q.done.contains_key(&key("a.mp4")), "forgotten while being made");
        assert_eq!(q.next().map(|(k, _)| k), Some(key("c.mp4")));
        assert!(q.next().is_none());
    }

    #[test]
    fn copy_names_dont_overwrite() {
        let dir = std::env::temp_dir().join("instant-replay-names");
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("Replay 1.mp4");
        assert_eq!(copy_name(&src, "trim").file_name().unwrap(), "Replay 1 (trim).mp4");
        std::fs::write(dir.join("Replay 1 (trim).mp4"), b"x").unwrap();
        assert_eq!(copy_name(&src, "trim").file_name().unwrap(), "Replay 1 (trim 2).mp4");
        assert_eq!(copy_name(&src, "Discord 10MB").file_name().unwrap(), "Replay 1 (Discord 10MB).mp4");
        // Windows can't write .mkv or .mov, so their copies are .mp4.
        assert_eq!(copy_name(&dir.join("Replay 1.mkv"), "trim").file_name().unwrap(), "Replay 1 (trim 2).mp4");
        assert_eq!(copy_name(&dir.join("Old.MOV"), "720p").file_name().unwrap(), "Old (720p).mp4");
        // A GIF of it gets the .gif extension, and is listed as a picture.
        let gif = copy_name(&src.with_extension("gif"), "GIF");
        assert_eq!(gif.file_name().unwrap(), "Replay 1 (GIF).gif");
        std::fs::write(&gif, b"GIF89a").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let listed = list(&dir.to_string_lossy(), 10);
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|c| c.path == gif && c.is_picture));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An export's hidden name keeps its extension last; only that exact shape counts as one, `list`
    /// never shows it, and the name pickers count its name as taken.
    #[test]
    fn export_temps_are_hidden_and_taken() {
        assert_eq!(export_temp(Path::new(r"D:\Clips\VALORANT\Replay 1 (trim).mp4")), Path::new(r"D:\Clips\VALORANT\Replay 1 (trim).rv-export.mp4"));
        assert_eq!(export_temp(Path::new(r"D:\Clips\Replay 1 (GIF).gif")), Path::new(r"D:\Clips\Replay 1 (GIF).rv-export.gif"));
        assert_eq!(centering_temp(Path::new(r"D:\Clips\VALORANT\Replay 1.MP4")), Path::new(r"D:\Clips\VALORANT\Replay 1.rv-centering.mp4"));
        assert_eq!(app_temp_of("Replay 1 (trim).rv-export.mp4"), Some(EXPORT_TEMP));
        assert_eq!(app_temp_of("x.rv-export.gif"), Some(EXPORT_TEMP));
        assert_eq!(app_temp_of("Replay 1.rv-centering.mp4"), Some(CENTERING_TEMP));
        for not in ["x.mp4", "rv-export.mp4", ".rv-export.mp4", "x.rv-export", "x rv-export.mp4", "x.rv-exports.mp4", "rv-export x.mp4", "x.centering.mp4", ".rv-centering.mp4", "x.rv-centering"] {
            assert!(!is_app_temp(not), "{not}");
        }
        let dir = std::env::temp_dir().join(format!("instant-replay-export-temps-{}", crate::config::random_hex()));
        std::fs::create_dir_all(dir.join("VALORANT")).unwrap();
        for f in ["Ace.mp4", "Ace (trim).rv-export.mp4", "Ace.rv-centering.mp4", r"VALORANT\b.mp4", r"VALORANT\b (GIF).rv-export.gif", r"VALORANT\b.rv-centering.mp4", r"VALORANT\b.centering.mp4", "Up.RV-EXPORT.mp4", r"VALORANT\Up.Rv-Centering.mp4"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        // The old centering name stays listed: it may be starred or shared. So do clips renamed
        // to a tag in capitals before such names were refused.
        let mut listed: Vec<String> = list(&dir.display().to_string(), 10).into_iter().map(|c| c.name).collect();
        listed.sort();
        assert_eq!(listed, ["Ace.mp4", "Up.RV-EXPORT.mp4", "Up.Rv-Centering.mp4", "b.centering.mp4", "b.mp4"]);
        assert_eq!(copy_name(&dir.join("Ace.mp4"), "trim").file_name().unwrap(), "Ace (trim 2).mp4");
        assert_eq!(copy_name(&dir.join(r"VALORANT\b.gif"), "GIF").file_name().unwrap(), "b (GIF 2).gif");
        let now = SystemTime::now();
        std::fs::write(export_temp(&dir.join(format!("Montage {}.mp4", stamp(now)))), b"x").unwrap();
        assert_eq!(montage_name(&dir, now).file_name().unwrap().to_string_lossy(), format!("Montage {} (2).mp4", stamp(now)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip can't be renamed to an app temp's name, with either tag in any case (Windows takes
    /// those for the same name), typed with or without the extension: it would vanish from the
    /// list and be taken for a leftover, or be written over by an export or centering.
    #[test]
    fn rename_refuses_app_temp_names() {
        let dir = std::env::temp_dir().join(format!("instant-replay-rename-temp-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("Ace.mp4");
        std::fs::write(&clip, b"x").unwrap();
        for typed in ["Ace.rv-export", "Ace.rv-export.mp4", "Ace.rv-centering", "Ace.rv-centering.MP4", "Ace.RV-EXPORT", "Ace.Rv-Export.MP4", "Ace.RV-CENTERING", "Ace.rv-centerıng"] {
            let e = rename(&clip, typed).unwrap_err();
            assert_eq!(e.to_string(), "that name is kept for the app's own files. Pick another.", "{typed}");
            assert!(clip.exists(), "{typed}");
        }
        assert_eq!(rename(&clip, "Ace rv-export").unwrap(), dir.join("Ace rv-export.mp4"), "only the exact shape is kept");
        // A clip named with a tag in capitals before such names were refused keeps its name, and
        // may change its case, but never to the hidden lower-case name or to another tagged one.
        let up = dir.join("Up.RV-EXPORT.mp4");
        std::fs::write(&up, b"x").unwrap();
        assert_eq!(rename(&up, "Up.RV-EXPORT").unwrap(), up, "unchanged");
        let cased = rename(&up, "Up.Rv-Export").unwrap();
        assert_eq!(cased.file_name().unwrap(), "Up.Rv-Export.mp4");
        for typed in ["Up.rv-export", "Other.RV-EXPORT", "Up.RV-CENTERING"] {
            assert_eq!(rename(&cased, typed).unwrap_err().to_string(), "that name is kept for the app's own files. Pick another.", "{typed}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A placed clip never gets an app temp's name: a game whose name ends with a tag only goes in
    /// front, and a clip whose own name would be one gets a number.
    #[test]
    fn placed_clips_never_get_temp_names() {
        for game in ["VALORANT.rv-export", "x.rv-centering"] {
            for stem in ["Replay 11-21-2026 05-53-32 PM", "2026-11-06 18-42-33", "Ace"] {
                let name = format!("{}.mp4", placed_stem(stem, game));
                assert!(!is_app_temp(&name), "{name}");
            }
        }
        let (from, to) = (std::env::temp_dir().join(format!("instant-replay-placed-temp-{}", crate::config::random_hex())), std::env::temp_dir().join(format!("instant-replay-placed-temp-to-{}", crate::config::random_hex())));
        std::fs::create_dir_all(&from).unwrap();
        let odd = from.join("x.rv-export.mp4");
        std::fs::write(&odd, b"x").unwrap();
        let moved = move_into(&odd, &to, "").unwrap();
        assert_eq!(moved, to.join("x.rv-export (2).mp4"));
        assert!(!is_app_temp(&moved.file_name().unwrap().to_string_lossy()));
        // One named with a tag in capitals before such names were refused keeps its name.
        let up = from.join("Up.RV-EXPORT.mp4");
        std::fs::write(&up, b"x").unwrap();
        assert_eq!(move_into(&up, &to, "").unwrap(), to.join("Up.RV-EXPORT.mp4"));
        std::fs::remove_dir_all(&from).unwrap();
        std::fs::remove_dir_all(&to).unwrap();
    }

    /// An export is made under its hidden name, then named; a failed one leaves nothing; a file
    /// that took the name meanwhile is kept as it was and the new one gets the next free name.
    #[test]
    fn exports_are_named_once_whole() {
        let dir = std::env::temp_dir().join(format!("instant-replay-make-export-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Ace.mp4");
        let pick = || copy_name(&src, "trim");
        let out = dir.join("Ace (trim).mp4");
        let got = make_export(pick, || false, |tmp| {
            assert_eq!(tmp, export_temp(&out));
            std::fs::write(tmp, b"new")?;
            assert!(list(&dir.display().to_string(), 10).is_empty(), "not listed while it's made");
            Ok(())
        })
        .unwrap();
        assert_eq!(got, out);
        assert_eq!(std::fs::read(&out).unwrap(), b"new");
        assert!(!export_temp(&out).exists());
        let e = make_export(pick, || false, |tmp| {
            std::fs::write(tmp, b"half")?;
            anyhow::bail!("cut short")
        });
        assert_eq!(e.unwrap_err().to_string(), "cut short");
        let second = dir.join("Ace (trim 2).mp4");
        assert!(!second.exists() && !export_temp(&second).exists());
        // Another trim takes "(trim 2)" while this one is made: this one becomes "(trim 3)".
        let got = make_export(pick, || false, |tmp| {
            std::fs::write(tmp, b"second")?;
            std::fs::write(&second, b"other")?;
            Ok(())
        })
        .unwrap();
        assert_eq!(got, dir.join("Ace (trim 3).mp4"));
        assert_eq!(std::fs::read(&got).unwrap(), b"second");
        assert_eq!(std::fs::read(&second).unwrap(), b"other", "never replaced");
        assert_eq!(std::fs::read(&out).unwrap(), b"new", "never replaced");
        assert!(!export_temp(&second).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An export never writes over or removes a file already at its hidden name, here a clip named
    /// so in capitals (the same file to Windows) after the export's name was picked: it takes the
    /// next free name, and one that fails removes only its own file.
    #[test]
    fn exports_never_write_over_a_file_at_their_hidden_name() {
        let dir = std::env::temp_dir().join(format!("instant-replay-export-claim-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Ace.mp4");
        let mine = dir.join("Ace (trim).RV-EXPORT.mp4");
        std::fs::write(&mine, b"my clip").unwrap();
        let stale = std::cell::Cell::new(true);
        // The first pick was made before that file was there.
        let pick = || if stale.replace(false) { dir.join("Ace (trim).mp4") } else { copy_name(&src, "trim") };
        let got = make_export(pick, || false, |tmp| {
            assert_eq!(tmp, export_temp(&dir.join("Ace (trim 2).mp4")));
            std::fs::write(tmp, b"new")?;
            Ok(())
        })
        .unwrap();
        assert_eq!(got, dir.join("Ace (trim 2).mp4"));
        assert_eq!(std::fs::read(&got).unwrap(), b"new");
        assert_eq!(std::fs::read(&mine).unwrap(), b"my clip");
        stale.set(true);
        let e = make_export(pick, || false, |tmp| {
            std::fs::write(tmp, b"half")?;
            anyhow::bail!("cut short")
        });
        assert_eq!(e.unwrap_err().to_string(), "cut short");
        assert_eq!(std::fs::read(&mine).unwrap(), b"my clip");
        assert!(!export_temp(&dir.join("Ace (trim 3).mp4")).exists());
        assert!(list(&dir.display().to_string(), 10).iter().any(|c| c.path == mine), "still a clip");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An export something keeps open past the retries is kept whole under its hidden name, and
    /// the error says where and what to do. Takes about 5 s (the retries).
    #[test]
    fn a_held_export_is_kept_and_told() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("instant-replay-held-export-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("Ace (trim).mp4");
        let holder = std::cell::RefCell::new(None);
        let e = make_export(
            || out.clone(),
            || false,
            |tmp| {
                std::fs::write(tmp, b"whole")?;
                // Opened sharing nothing, as an antivirus scan might: it can't be renamed.
                *holder.borrow_mut() = Some(std::fs::File::options().read(true).share_mode(0).open(tmp)?);
                Ok(())
            },
        )
        .unwrap_err();
        let tmp = export_temp(&out);
        assert_eq!(e.to_string(), kept_note(&tmp, &out));
        assert!(e.to_string().contains(&tmp.display().to_string()), "{e}");
        let log = std::fs::read_to_string(crate::log::path()).unwrap();
        assert!(log.contains(&format!("Couldn't name an export: {e}")), "in the log too");
        drop(holder);
        assert_eq!(std::fs::read(&tmp).unwrap(), b"whole", "kept");
        assert!(!out.exists());
        assert_eq!(
            kept_note(Path::new(r"D:\Clips\Ace (trim).rv-export.mp4"), Path::new(r"D:\Clips\Ace (trim).mp4")),
            r"it was made, but another program had it open, so it couldn't be named Ace (trim).mp4. It's saved as D:\Clips\Ace (trim).rv-export.mp4. Rename it to Ace (trim).mp4 in File Explorer to keep it; the app may move it to the Recycle Bin after a day."
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The daily backup is taken only from an old file that reads back as what's being saved: valid
    /// JSON of another shape (`[]` for tags, a setting of the wrong type) leaves the backup alone,
    /// however old it is. Temp files only.
    #[test]
    fn backup_only_from_a_file_of_the_same_kind() {
        let dir = std::env::temp_dir().join(format!("instant-replay-bak-kind-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let two_days_ago = SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
        let old_bak = |file: &Path, text: &str| {
            let bak = file.with_extension("json.bak");
            std::fs::write(&bak, text).unwrap();
            std::fs::File::options().write(true).open(&bak).unwrap().set_modified(two_days_ago).unwrap();
            bak
        };
        let tags_file = dir.join("tags.json");
        let tags = Tags::from([(r"D:\Clips\a.mp4".to_string(), ["Aces".to_string()].into())]);
        std::fs::write(&tags_file, "[]").unwrap();
        let bak = old_bak(&tags_file, r#"{"D:\\Clips\\b.mp4": ["Funny"]}"#);
        write_json(&tags_file, &tags).unwrap();
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), r#"{"D:\\Clips\\b.mp4": ["Funny"]}"#);
        let config_file = dir.join("config.json");
        std::fs::write(&config_file, r#"{"buffer_secs": "x"}"#).unwrap();
        let bak = old_bak(&config_file, "{}");
        write_json(&config_file, &crate::config::Config::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "{}");
        // A good old file still becomes the backup.
        let before = std::fs::read_to_string(&tags_file).unwrap();
        old_bak(&tags_file, "{}");
        write_json(&tags_file, &Tags::new()).unwrap();
        assert_eq!(std::fs::read_to_string(tags_file.with_extension("json.bak")).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// At start: nothing recorded yet records the folder; the same folder (any case or slashes)
    /// does nothing; another one re-keys from it; no clips folder set does nothing.
    #[test]
    fn refile_at_start_decides() {
        assert_eq!(refile_at_start(None, r"D:\Clips"), Refile::Record);
        assert_eq!(refile_at_start(Some("d:/clips/"), r"D:\Clips"), Refile::Nothing);
        assert_eq!(refile_at_start(Some(r"E:\Old"), r"D:\Clips"), Refile::From(r"E:\Old".into()));
        assert_eq!(refile_at_start(Some(r"E:\Old"), " "), Refile::Nothing);
        assert_eq!(refile_at_start(None, ""), Refile::Nothing);
    }

    /// The recorded folder saves and reads back (in a temp file); none, or an empty one, is None.
    #[test]
    fn filed_folder_round_trips() {
        let dir = std::env::temp_dir().join(format!("instant-replay-filed-{}", crate::config::random_hex()));
        let file = dir.join("filed.json");
        assert_eq!(read_filed(&file).unwrap(), None);
        write_json(&file, &r"D:\Clips".to_string()).unwrap();
        assert_eq!(read_filed(&file).unwrap().as_deref(), Some(r"D:\Clips"));
        write_json(&file, &String::new()).unwrap();
        assert_eq!(read_filed(&file).unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A re-key cut short (a crash before the new folder was recorded) is done again at the next
    /// start from the same old folder: keys already moved stay put, the rest move, the lost stay lost.
    #[test]
    fn refolder_plan_again_after_a_crash() {
        let keys: Vec<String> = [r"E:\Old\a.mp4", r"E:\Old\VALORANT\b.mp4", r"E:\Old\lost.mp4"].map(String::from).into();
        let there = |p: &Path| [r"D:\Clips\a.mp4", r"D:\Clips\VALORANT\b.mp4"].iter().any(|t| Path::new(t) == p);
        let (moves, lost) = refolder_plan(&keys, r"E:\Old", r"D:\Clips", there);
        assert_eq!(moves.len(), 2);
        assert_eq!(lost, [r"E:\Old\lost.mp4"]);
        // Only the first move was saved before the crash.
        let half: Vec<String> = keys.iter().map(|k| if *k == moves[0].0 { moves[0].1.clone() } else { k.clone() }).collect();
        let (again, lost_again) = refolder_plan(&half, r"E:\Old", r"D:\Clips", there);
        assert_eq!(again, moves[1..]);
        assert_eq!(lost_again, lost);
        // All saved: nothing more to do.
        let done: Vec<String> = keys.iter().map(|k| moves.iter().find(|(o, _)| o == k).map_or(k.clone(), |(_, n)| n.clone())).collect();
        let (none, lost_still) = refolder_plan(&done, r"E:\Old", r"D:\Clips", there);
        assert!(none.is_empty());
        assert_eq!(lost_still, lost);
    }

    /// `list_read` names the clips folder and its game folders as read; a folder that isn't there
    /// reads as nothing, with no folder read.
    #[test]
    fn list_read_says_which_folders_read() {
        let dir = std::env::temp_dir().join(format!("instant-replay-list-read-{}", crate::config::random_hex()));
        std::fs::create_dir_all(dir.join("VALORANT")).unwrap();
        std::fs::write(dir.join("VALORANT").join("Ace.mp4"), b"x").unwrap();
        let (clips, read) = list_read(&dir.display().to_string(), 10);
        assert_eq!(clips.iter().map(|c| c.group.as_deref()).collect::<Vec<_>>(), [Some("VALORANT")]);
        assert_eq!(read, [dir.clone(), dir.join("VALORANT")]);
        std::fs::remove_dir_all(&dir).unwrap();
        let (clips, read) = list_read(&dir.display().to_string(), 10);
        assert!(clips.is_empty() && read.is_empty());
    }

    /// Tags save and load (in a temp file, not the real tags.json), keep one spelling, and follow
    /// a rename or go with a recycle.
    #[test]
    fn tags_store() {
        let file = std::env::temp_dir().join("instant-replay-tags-test").join("tags.json");
        let (a, b) = (Path::new(r"C:\clips\a.mp4"), Path::new(r"C:\clips\b.mp4"));
        let mut t = Tags::new();
        set_tag(&mut t, a, " Aces ", true);
        set_tag(&mut t, a, "Funny", true);
        set_tag(&mut t, b, "aces", true);
        set_tag(&mut t, b, "  ", true);
        assert_eq!(t[&b.display().to_string()].iter().collect::<Vec<_>>(), ["Aces"]);
        save_json(&file, &t);
        assert_eq!(read_tags(&file).unwrap(), t);
        set_tag(&mut t, b, "Aces", false);
        assert!(!t.contains_key(&b.display().to_string()), "no tags left: no entry");
        let c = Path::new(r"C:\clips\c.mp4");
        assert!(move_tags(&mut t, a, Some(c)));
        assert_eq!(t[&c.display().to_string()].len(), 2);
        assert!(!move_tags(&mut t, a, Some(c)), "nothing left at the old path");
        assert!(move_tags(&mut t, c, None) && t.is_empty());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// A tagged clip renamed and moved into a game folder outside the app is found again by its
    /// fingerprint, not by a clip the same size that only starts the same; an entry from before
    /// fingerprints is left alone, and nothing outside the clips folder is looked for.
    #[test]
    fn refinds_moved_clips_by_fingerprint() {
        let dir = std::env::temp_dir().join("instant-replay-refind");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("VALORANT")).unwrap();
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut other = body.clone();
        *other.last_mut().unwrap() ^= 1;
        let (a, old, elsewhere) = (dir.join("a.mp4"), dir.join("old.mp4"), Path::new(r"Q:\gone\x.mp4"));
        std::fs::write(&a, &body).unwrap();
        let key = |p: &Path| p.display().to_string();
        let marked: std::collections::BTreeSet<String> = [key(&a), key(&old), key(elsewhere)].into();
        let mut prints = Prints::new();
        let scan = |prints: &mut Prints| {
            let clips = list(&dir.to_string_lossy(), usize::MAX);
            refind(&marked, prints, &clips.iter().collect::<Vec<_>>(), &[dir.as_path()], &Default::default())
        };
        // Listed and marked: gets a fingerprint. The old entry has none, so it stays as it is.
        assert_eq!(scan(&mut prints), (vec![], true));
        assert_eq!(prints.keys().collect::<Vec<_>>(), [&key(&a)]);
        assert_eq!(scan(&mut prints), (vec![], false), "nothing new");
        // Moved and renamed outside the app, next to a clip the same size that differs at the end.
        let moved_to = dir.join(r"VALORANT\Ace on Ascent.mp4");
        std::fs::rename(&a, &moved_to).unwrap();
        std::fs::write(dir.join("decoy.mp4"), &other).unwrap();
        prints.insert(key(elsewhere), prints[&key(&a)].clone());
        assert_eq!(scan(&mut prints), (vec![(a.clone(), moved_to.clone())], false));
        assert!(prints.contains_key(&key(&a)) && !prints.contains_key(&key(&moved_to)), "left for moved to carry");
        assert!(prints.contains_key(&key(elsewhere)), "outside the clips folder: not looked for");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip renamed to the name of one deleted outside the app keeps its own star, tags, note and
    /// fingerprint, not the gone clip's leftovers. Temp files.
    #[test]
    fn moved_drops_leftovers_at_the_new_name() {
        let dir = std::env::temp_dir().join(format!("instant-replay-moved-leftovers-{}", crate::config::random_hex()));
        let (old, new, gone) = (dir.join("a.mp4"), dir.join("b.mp4"), dir.join("c.mp4"));
        let key = |p: &Path| p.display().to_string();
        let book = book_in(&dir);
        assert!(book.load().0.is_ok());
        assert!(book.change(false, |m| {
            m.favs.insert(key(&new));
            set_tag(m.tags, &old, "Aces", true);
            set_tag(m.tags, &new, "Funny", true);
            set_note(m.notes, &new, "someone else's clip");
            set_note(m.notes, &gone, "stays");
        }));
        assert!(save_json(&book.prints, &Prints::from([(key(&old), "1:aa".into()), (key(&new), "2:bb".into())])));
        assert!(book.moved(&old, Some(&new), false, false));
        let (favs, t, n, _) = book.marks().unwrap();
        assert!(favs.is_empty(), "the old clip had no star; the leftover one goes");
        assert_eq!(t, [(key(&new), ["Aces".to_string()].into())].into());
        assert_eq!(n.keys().collect::<Vec<_>>(), [&key(&gone)], "the leftover note goes, others stay");
        assert_eq!(read_prints(&book.prints).unwrap(), [(key(&new), "1:aa".to_string())].into());
        // Renamed to its own name: nothing is dropped.
        assert!(book.moved(&new, Some(&new), false, false));
        assert!(book.marks().unwrap().1.contains_key(&key(&new)) && read_prints(&book.prints).unwrap().len() == 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The scan thread's look for marked clips: fingerprints the marked clip into the fingerprints
    /// file (the tests' own), keeps a fingerprint saved there meanwhile, and finds the clip again
    /// once it's renamed. In a temp folder.
    #[test]
    fn refind_saved_keeps_its_prints_and_finds_the_clip() {
        let dir = std::env::temp_dir().join("instant-replay-refind-saved");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, to) = (dir.join("a.mp4"), dir.join("Ace.mp4"));
        std::fs::write(&a, (0..90_000u32).map(|i| (i % 249) as u8).collect::<Vec<u8>>()).unwrap();
        let key = |p: &Path| p.display().to_string();
        let marked: std::collections::BTreeSet<String> = [key(&a)].into();
        let scan = || {
            let clips = list(&dir.to_string_lossy(), usize::MAX);
            refind_saved(&marked, &clips.iter().collect::<Vec<_>>(), &[dir.as_path()], &Default::default())
        };
        assert!(scan().is_empty());
        assert!(prints().unwrap().contains_key(&key(&a)), "saved");
        edit_store(&prints_file(), read_prints, |p| p.insert(key(&dir.join("other.mp4")), "1:aa".into()).is_none());
        std::fs::rename(&a, &to).unwrap();
        assert_eq!(scan(), vec![(a.clone(), to.clone())]);
        assert!(prints().unwrap().contains_key(&key(&dir.join("other.mp4"))), "an edit made meanwhile stays");
        edit_store(&prints_file(), read_prints, |p| {
            p.retain(|k, _| !k.starts_with(&key(&dir)));
            true
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same move reported twice (the archive thread, then the window) keeps what the first
    /// carried; a rename in case only keeps the clip's own entries. In memory only.
    #[test]
    fn a_move_reported_twice_keeps_what_it_carried() {
        let (a, b) = (Path::new(r"C:\clips\a.mp4"), Path::new(r"C:\clips\b.mp4"));
        let key = |p: &Path| p.display().to_string();
        let mut favs: std::collections::BTreeSet<String> = [key(a)].into();
        let (mut t, mut n, mut p) = (Tags::new(), Notes::new(), Prints::new());
        set_tag(&mut t, a, "Aces", true);
        set_note(&mut n, a, "clutch");
        p.insert(key(a), "1:aa".into());
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, a, Some(b), false), [true; 4]);
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, a, Some(b), false), [false; 4], "nothing left under a: nothing to do");
        assert!(favs.contains(&key(b)) && t.contains_key(&key(b)) && n.contains_key(&key(b)) && p.contains_key(&key(b)));
        // Only the case changes: nothing under the new spelling is taken for a leftover.
        let upper = Path::new(r"C:\clips\B.mp4");
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, b, Some(upper), false), [true; 4]);
        assert_eq!(favs.iter().collect::<Vec<_>>(), [&key(upper)]);
        assert_eq!((t.len(), n.len(), p.len()), (1, 1, 1));
        // Recycled: everything goes; reported again, still nothing to do.
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, upper, None, false), [true; 4]);
        assert!(favs.is_empty() && t.is_empty() && n.is_empty() && p.is_empty());
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, upper, None, false), [false; 4]);
    }

    /// A clip with nothing filed under it, renamed by the user to the name of a marked clip deleted
    /// outside the app, doesn't take over that clip's star, tags, note or fingerprint. Reported by
    /// a background move instead, the leftovers stay (it may be a second report). In memory only.
    #[test]
    fn a_rename_drops_a_deleted_clips_marks() {
        let (a, b) = (Path::new(r"C:\clips\a.mp4"), Path::new(r"C:\clips\b.mp4"));
        let key = |p: &Path| p.display().to_string();
        let mut favs: std::collections::BTreeSet<String> = [key(b)].into();
        let (mut t, mut n, mut p) = (Tags::new(), Notes::new(), Prints::new());
        set_tag(&mut t, b, "Aces", true);
        set_note(&mut n, b, "someone else's clip");
        p.insert(key(b), "2:bb".into());
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, a, Some(b), false), [false; 4]);
        assert_eq!((favs.len(), t.len(), n.len(), p.len()), (1, 1, 1, 1));
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, a, Some(b), true), [true; 4]);
        assert!(favs.is_empty() && t.is_empty() && n.is_empty() && p.is_empty());
        // Renamed in case only: its own entries stay.
        let mut favs: std::collections::BTreeSet<String> = [key(b)].into();
        let upper = Path::new(r"C:\clips\B.mp4");
        assert_eq!(carry(&mut favs, &mut t, &mut n, &mut p, b, Some(upper), true), [true, false, false, false]);
        assert_eq!(favs.iter().collect::<Vec<_>>(), [&key(upper)]);
    }

    /// The marks in `dir`, as a new start finds them.
    fn book_in(dir: &Path) -> Book {
        Book::new(["favorites.json", "tags.json", "notes.json", "lost.json", "fingerprints.json"].map(|n| dir.join(n)))
    }

    /// Opens `file` so nothing else can, as a backup tool or antivirus may.
    fn hold(file: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
    }

    /// A stars file another program holds is neither empty nor yesterday's: reading it is an error,
    /// an edit leaves it as it is, and auto-cleanup holds off; let go, it reads as it was. Only no
    /// file at all is empty. Temp files.
    #[test]
    fn a_held_store_is_never_taken_for_empty() {
        let dir = std::env::temp_dir().join(format!("instant-replay-held-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let [favs, lost, filed] = ["favorites.json", "lost.json", "filed.json"].map(|n| dir.join(n));
        // Each time as after a restart.
        let stars = || cleanup_stars(&book_in(&dir), &filed, r"D:\Clips");
        assert_eq!(read_favorites(&favs).unwrap().len(), 0, "a new user");
        assert_eq!(stars().unwrap().len(), 0);
        let text = r#"["D:\\Clips\\a.mp4","D:\\Clips\\new.mp4"]"#;
        std::fs::write(&favs, text).unwrap();
        std::fs::write(dir.join("favorites.json.bak"), r#"["D:\\Clips\\a.mp4"]"#).unwrap();
        let held = hold(&favs);
        assert!(read_favorites(&favs).is_err(), "held, not empty and not yesterday's");
        assert!(!edit_store(&favs, read_favorites, |f| f.insert("b.mp4".into())), "not saved over");
        assert!(stars().is_err(), "cleanup holds off");
        drop(held);
        assert_eq!(std::fs::read_to_string(&favs).unwrap(), text);
        assert_eq!(stars().unwrap().len(), 2, "read again once it's let go");
        // The lost clips or the folder they're filed against held: cleanup can't tell either.
        for f in [&lost, &filed] {
            std::fs::write(f, if f == &lost { "[]" } else { r#""D:\\Clips""# }).unwrap();
            let held = hold(f);
            assert!(stars().is_err(), "{}", f.display());
            drop(held);
            assert!(stars().is_ok());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A damaged stars file reads from its backup, but auto-cleanup holds off until the user has seen
    /// to them, as the newest stars may be missing; the damaged files are kept. With no backup it's an
    /// error, never empty, until it's put back or deleted. Temp files.
    #[test]
    fn a_damaged_store_holds_cleanup() {
        let dir = std::env::temp_dir().join(format!("instant-replay-damaged-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let [favs, lost, filed] = ["favorites.json", "lost.json", "filed.json"].map(|n| dir.join(n));
        // Each time as after a restart.
        let stars = || cleanup_stars(&book_in(&dir), &filed, r"D:\Clips");
        std::fs::write(&favs, "[\"D:").unwrap();
        assert!(read_favorites(&favs).unwrap_err().to_string().contains("damaged"));
        assert!(!edit_store(&favs, read_favorites, |f| f.insert("b.mp4".into())), "not saved over");
        std::fs::write(dir.join("favorites.json.bak"), r#"["D:\\Clips\\a.mp4"]"#).unwrap();
        assert_eq!(read_favorites(&favs).unwrap().len(), 1, "the backup");
        assert!(stars().is_err(), "the newest stars may be missing");
        assert_eq!(std::fs::read_to_string(dir.join("favorites.bad.json")).unwrap(), "[\"D:");
        // An archived clip or an import saves them: nobody has looked at them, also after a restart.
        assert!(edit_store(&favs, read_favorites, |f| f.insert(r"E:\Archive\b.mp4".into())));
        assert!(stars().unwrap_err().contains("backup"), "no save ends the hold by itself");
        with_held(|held| held.remove(&favs));
        assert!(stars().is_err(), "a restart doesn't either");
        assert!(end_hold(&favs));
        assert_eq!(stars().unwrap().len(), 2, "the user has seen to them: cleanup goes on");
        // Damaged again: the copy kept the first time stays.
        std::fs::write(&favs, "{").unwrap();
        assert!(stars().is_err());
        assert_eq!(std::fs::read_to_string(dir.join("favorites.bad.json")).unwrap(), "[\"D:");
        assert_eq!(std::fs::read_to_string(dir.join("favorites.bad.2.json")).unwrap(), "{");
        assert!(edit_store(&favs, read_favorites, |_| true) && end_hold(&favs) && stars().is_ok());
        // The list of lost clips from a backup: some starred ones may be missing from it.
        std::fs::write(dir.join("lost.json.bak"), "[]").unwrap();
        std::fs::write(&lost, "[\"D:").unwrap();
        assert!(stars().is_err());
        assert!(edit_store(&lost, read_favorites, |_| true) && stars().is_err());
        assert!(end_hold(&lost) && stars().is_ok());
        // What can be worked out again starts empty instead.
        std::fs::write(&filed, "{").unwrap();
        assert_eq!(read_filed(&filed), Ok(None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The holds' own file held or damaged never ends a hold: cleanup waits, a hold that couldn't be
    /// written is once it can be, and a damaged file counts as a hold. Temp files.
    #[test]
    fn holds_outlast_their_file() {
        let dir = std::env::temp_dir().join(format!("instant-replay-holds-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (favs, holds) = (dir.join("favorites.json"), dir.join(holds_file().file_name().unwrap()));
        let stars = || book_in(&dir).sure_stars();
        std::fs::write(&favs, "[]").unwrap();
        assert!(stars().is_ok() && !holds.exists(), "nothing to hold, nothing written");
        std::fs::write(&holds, "{}").unwrap();
        let busy = hold(&holds);
        assert!(stars().is_err(), "it can't be told");
        with_held(|held| held.insert(favs.clone()));
        assert!(!end_hold(&favs), "said, not taken for done");
        assert!(with_held(|held| held.contains(&favs)), "and the window still says it's held");
        drop(busy);
        assert!(stars().is_err() && std::fs::read_to_string(&holds).unwrap().contains("favorites.json"));
        assert!(end_hold(&favs) && stars().is_ok());
        std::fs::remove_file(holds.with_extension("json.bak")).unwrap();
        std::fs::write(&holds, "{").unwrap();
        assert!(stars().is_err(), "it may have held them");
        assert!(end_hold(&favs) && stars().is_ok());
        assert!(held(&dir.join("lost.json")).unwrap(), "or the lost clips");
        let mut clock = None;
        assert!(!clock_steady_in(&holds, &mut clock, SystemTime::now(), std::time::Instant::now()), "or the clock");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Stars that couldn't be read are never saved over, whatever else is changed, moved or closed: the
    /// copy in memory was never the stars. Temp files.
    #[test]
    fn unread_stars_survive_the_close() {
        let dir = std::env::temp_dir().join(format!("instant-replay-unread-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, text) = (Path::new(r"D:\Clips\a.mp4"), r#"["D:\\Clips\\a.mp4"]"#);
        std::fs::write(dir.join("favorites.json"), text).unwrap();
        let book = book_in(&dir);
        let busy = hold(&dir.join("favorites.json"));
        let (favs, tags, ..) = book.load();
        assert!(favs.is_err() && tags.is_ok() && book.marks().is_none());
        assert!(!book.change(true, |m| set_tag(m.tags, a, "Aces", true)), "not changed");
        book.moved(a, None, false, true);
        drop(busy);
        book.close();
        assert_eq!(std::fs::read_to_string(dir.join("favorites.json")).unwrap(), text);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing else was written");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The window's save fails, the archive moves a clip, and the app closes with a file held or not, in
    /// every order: the next start has every star, tag, note and lost clip, under the clip's new place.
    /// Temp files.
    #[test]
    fn no_mark_is_lost_in_any_order() {
        let (a, b, to) = (Path::new(r"D:\Clips\a.mp4"), Path::new(r"D:\Clips\b.mp4"), Path::new(r"E:\Archive\a.mp4"));
        let key = |p: &Path| p.display().to_string();
        // Which file is held, and when it's held and let go: before step n of the four below.
        for name in ["favorites.json", "tags.json", "notes.json", "lost.json"] {
            for (from, until) in [(0, 1), (0, 2), (0, 3), (0, 4), (1, 2), (1, 4), (2, 3), (2, 4), (3, 4)] {
                for archive_first in [false, true] {
                    let dir = std::env::temp_dir().join(format!("instant-replay-orders-{}", crate::config::random_hex()));
                    std::fs::create_dir_all(&dir).unwrap();
                    let what = format!("{name} held from {from} until {until}, archive first: {archive_first}");
                    let book = book_in(&dir);
                    assert!(book.load().0.is_ok());
                    assert!(book.change(false, |m| {
                        m.favs.insert(key(a));
                        set_tag(m.tags, a, "Aces", true);
                        set_note(m.notes, a, "clutch");
                        m.lost.insert("x".into());
                    }));
                    let archive = || _ = book.moved(a, Some(to), false, true);
                    let window = || {
                        _ = book.change(true, |m| {
                            m.favs.insert(key(b));
                            set_tag(m.tags, b, "Funny", true);
                            set_note(m.notes, b, "oops");
                            m.lost.insert("y".into());
                        })
                    };
                    let mut busy = None;
                    for step in 0..4 {
                        if step == until {
                            busy = None;
                        }
                        if step == from {
                            busy = Some(hold(&dir.join(name)));
                        }
                        match step {
                            0 if archive_first => archive(),
                            0 => window(),
                            1 if archive_first => window(),
                            1 => archive(),
                            // The try every few seconds.
                            2 => _ = book.save(true),
                            _ => book.close(),
                        }
                    }
                    drop(busy);
                    let want: Marks = (
                        [key(to), key(b)].into(),
                        [(key(to), ["Aces".to_string()].into()), (key(b), ["Funny".to_string()].into())].into(),
                        [(key(to), "clutch".to_string()), (key(b), "oops".to_string())].into(),
                        ["x".to_string(), "y".to_string()].into(),
                    );
                    let next = book_in(&dir);
                    assert!(next.load().0.is_ok());
                    assert_eq!(next.marks(), Some(want.clone()), "{what}");
                    // What was kept beside a held file goes in it, and isn't read again after that.
                    assert!(next.save(false) && !next.unsaved(), "{what}");
                    assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().contains("late")), "{what}");
                    assert_eq!((read_favorites(&dir.join("favorites.json")).unwrap(), read_tags(&dir.join("tags.json")).unwrap(), read_notes(&dir.join("notes.json")).unwrap(), read_favorites(&dir.join("lost.json")).unwrap()), want, "{what}");
                    std::fs::remove_dir_all(&dir).unwrap();
                }
            }
        }
    }

    /// What a close kept beside a held file is used although the clock went back since the file was
    /// written, and not once the file was written after it. Damaged, it holds auto-cleanup like a
    /// backup, as the newest stars were in it. Temp files.
    #[test]
    fn what_a_close_kept_outlasts_the_clock() {
        let dir = std::env::temp_dir().join(format!("instant-replay-late-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (favs, late) = (dir.join("favorites.json"), dir.join("favorites.late.json"));
        let write_at = |at: SystemTime| std::fs::File::options().write(true).open(&favs).unwrap().set_modified(at).unwrap();
        std::fs::write(&favs, r#"["a"]"#).unwrap();
        // Written while the clock was two days ahead.
        write_at(SystemTime::now() + std::time::Duration::from_secs(172_800));
        let close = || {
            let book = book_in(&dir);
            assert!(book.load().0.is_ok());
            let busy = hold(&favs);
            assert!(!book.change(true, |m| _ = m.favs.insert("b".into())));
            book.close();
            drop(busy);
        };
        close();
        assert_eq!(book_in(&dir).load().0.unwrap().len(), 2, "the newest star");
        // The user put the file back themselves meanwhile.
        write_at(SystemTime::now());
        assert_eq!(book_in(&dir).load().0.unwrap().len(), 1, "written since");
        close();
        std::fs::write(&late, "[").unwrap();
        crate::kept::set_written(&late, std::fs::metadata(&favs).unwrap().modified().unwrap()).unwrap();
        let book = book_in(&dir);
        assert_eq!(book.load().0.unwrap().len(), 1, "all that's left");
        assert!(book.sure_stars().unwrap_err().contains("backup"), "the newest star is missing");
        // Closed twice with the file held: the second one's backup goes too, once they're saved.
        std::fs::write(late.with_extension("json.bak"), "[]").unwrap();
        assert!(book.save_stars_again(false) && !late.exists() && !late.with_extension("json.bak").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The archive's thread doesn't wait for a held file, which would keep the window's saves waiting
    /// too; the cleanup thread's next look saves it, so also in the tray. Temp files.
    #[test]
    fn a_held_save_is_done_later_without_the_window() {
        let dir = std::env::temp_dir().join(format!("instant-replay-waiting-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (favs, a, to) = (dir.join("favorites.json"), Path::new(r"D:\Clips\a.mp4"), Path::new(r"E:\Archive\a.mp4"));
        std::fs::write(&favs, r#"["D:\\Clips\\a.mp4"]"#).unwrap();
        let book = book_in(&dir);
        assert!(book.load().0.is_ok());
        let busy = hold(&favs);
        assert!(!book.moved(a, Some(to), false, true) && book.unsaved());
        drop(busy);
        save_waiting(&book);
        assert!(!book.unsaved());
        assert_eq!(read_favorites(&favs).unwrap().into_iter().collect::<Vec<_>>(), [r"E:\Archive\a.mp4"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Neither the window nor closing the app stands still for a held file. Temp files.
    #[test]
    fn a_quick_save_is_quick() {
        let dir = std::env::temp_dir().join(format!("instant-replay-marks-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("favorites.json"), "[]").unwrap();
        let book = book_in(&dir);
        assert!(book.load().0.is_ok());
        let busy = hold(&dir.join("favorites.json"));
        // The quickest of a few, as the tests share the lock and the disk.
        let took = (0..5).map(|i| {
            let started = std::time::Instant::now();
            assert!(!book.change(true, |m| _ = m.favs.insert(i.to_string())));
            started.elapsed()
        });
        assert!(took.min().unwrap() < std::time::Duration::from_millis(600));
        let took = (0..5).map(|_| {
            let started = std::time::Instant::now();
            book.close();
            started.elapsed()
        });
        assert!(took.min().unwrap() < std::time::Duration::from_millis(600));
        drop(busy);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Edits from several threads at once all land: each reads, changes and saves under one lock.
    /// In a temp file.
    #[test]
    fn store_edits_from_threads_all_land() {
        let dir = std::env::temp_dir().join("instant-replay-edit-store");
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("store.json");
        let read = |f: &Path| read_store::<std::collections::BTreeMap<String, u32>>(f);
        let threads: Vec<_> = (0..8u32)
            .map(|i| {
                let file = file.clone();
                std::thread::spawn(move || {
                    for j in 0..5u32 {
                        edit_store(&file, read, |m| m.insert(format!("{i}-{j}"), i * j).is_none());
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(read(&file).unwrap().len(), 40);
        // Nothing changed: not saved again.
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        edit_store(&file, read, |_| false);
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Notes save and load (in a temp file, not the real notes.json), stay one line and short, and
    /// a noted clip renamed outside the app is found again by its fingerprint and keeps its note.
    #[test]
    fn notes_store_and_follow_a_refind() {
        let dir = std::env::temp_dir().join("instant-replay-notes");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.json");
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        let mut n = Notes::new();
        set_note(&mut n, &a, "  Clutch 1v4\non B site  ");
        set_note(&mut n, &b, &"x".repeat(300));
        assert_eq!(n[&a.display().to_string()], "Clutch 1v4 on B site");
        assert_eq!(n[&b.display().to_string()].chars().count(), NOTE_MAX);
        set_note(&mut n, &b, "   ");
        assert!(!n.contains_key(&b.display().to_string()), "an empty note takes it off");
        assert_eq!(read_notes(&file).unwrap(), Notes::new(), "no file yet: no notes (as on an older install)");
        save_json(&file, &n);
        assert_eq!(read_notes(&file).unwrap(), n);
        // Renamed outside the app: found by its fingerprint, and the note goes with it.
        std::fs::write(&a, (0..100_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>()).unwrap();
        let marked: std::collections::BTreeSet<String> = n.keys().cloned().collect();
        let mut prints = Prints::new();
        let scan = |prints: &mut Prints| {
            let clips = list(&dir.to_string_lossy(), usize::MAX);
            refind(&marked, prints, &clips.iter().collect::<Vec<_>>(), &[dir.as_path()], &Default::default())
        };
        scan(&mut prints);
        let to = dir.join("Ace on Ascent.mp4");
        std::fs::rename(&a, &to).unwrap();
        let (moves, _) = scan(&mut prints);
        assert_eq!(moves, vec![(a.clone(), to.clone())]);
        for (old, new) in &moves {
            assert!(move_note(&mut n, old, Some(new)));
        }
        assert_eq!(n[&to.display().to_string()], "Clutch 1v4 on B site");
        assert!(move_note(&mut n, &to, None) && n.is_empty(), "recycled: the note goes");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Puts a small file in the real Recycle Bin, so it only runs when asked (--ignored).
    #[test]
    #[ignore]
    fn recycles_a_file() {
        let f = std::env::temp_dir().join("instant-replay-recycle-test.txt");
        std::fs::write(&f, b"test").unwrap();
        recycle(&f).unwrap();
        assert!(!f.exists());
    }

    /// Auto-cleanup only recycles what the Recycle Bin surely takes: a fixed drive Windows names
    /// the volume of and answers about, whose bin is on and big enough. Anything else, known or
    /// not, Windows might delete for good, so it's left alone.
    #[test]
    fn cleanup_only_recycles_what_the_bin_takes() {
        let gb = 1u64 << 30;
        let ok = Bin { drive: Drive::Fixed, volume: true, answers: true, policy_off: false, nuke: false, max: Some(10 * gb), share: Some(50 * gb), used: 0 };
        assert_eq!(bin_refuses(ok, 2 * gb), None);
        assert_eq!(bin_refuses(Bin { max: Some(2 * gb), ..ok }, 2 * gb), None, "just fits");
        let too_big = bin_refuses(Bin { max: Some(gb), ..ok }, 2 * gb).unwrap();
        assert!(too_big.contains("bigger (2.0 GB)") && too_big.contains("holds (1.0 GB)"), "{too_big}");
        // No size set: 5% of the drive, only on a volume Windows named.
        assert_eq!(bin_refuses(Bin { max: None, ..ok }, 2 * gb), None);
        assert!(bin_refuses(Bin { max: None, share: Some(gb), ..ok }, 2 * gb).unwrap().contains("holds (1.0 GB)"));
        assert!(bin_refuses(Bin { max: None, share: None, ..ok }, 1).unwrap().contains("couldn't be read"));
        assert!(bin_refuses(Bin { max: Some(0), share: None, ..ok }, 1).is_some());
        assert!(bin_refuses(Bin { nuke: true, ..ok }, 1).unwrap().contains("set to delete files right away"));
        assert!(bin_refuses(Bin { policy_off: true, ..ok }, 1).unwrap().contains("turned off"));
        // A SUBST drive: Windows says it's fixed but names no volume, and the bin's size falls
        // back to 5% of the drive. Windows may delete for good there, so it's refused.
        let subst = Bin { volume: false, max: None, ..ok };
        assert!(bin_refuses(subst, 1).unwrap().contains("SUBST"));
        assert!(bin_refuses(Bin { answers: false, ..subst }, 1).is_some());
        assert!(bin_refuses(Bin { answers: false, ..ok }, 1).unwrap().contains("didn't answer"));
        assert!(bin_refuses(Bin { drive: Drive::Network, ..ok }, 1).unwrap().contains("network drive"));
        assert!(bin_refuses(Bin { drive: Drive::Removable, ..ok }, 1).unwrap().contains("removable drive"));
        assert!(bin_refuses(Bin { drive: Drive::Other, ..ok }, 1).is_some());
        // The temp folder is on a fixed drive whose volume Windows names, with a bin of some size.
        let bin = bin_on(&std::env::temp_dir());
        assert_eq!(bin.drive, Drive::Fixed);
        assert!(bin.volume && bin.answers, "{bin:?}");
        assert!(bin.max.or(bin.share).is_some_and(|b| b > 0));
    }

    /// Auto-cleanup judges the bin where a clip really is, and only when that's on the drive its
    /// path shows: a link to a drive that's off, a link to a NAS, a junction to another drive or a
    /// SUBST drive (whatever Windows calls its root) is refused. Nothing is looked at on disk.
    #[test]
    fn cleanup_judges_the_bin_where_the_clip_really_is() {
        let clip = r"C:\Clips\a.mp4";
        assert_eq!(follow_refuses(clip, Some(clip), Some(r"C:\"), Some(r"C:\")), None);
        assert_eq!(follow_refuses(clip, Some(r"C:\Elsewhere\a.mp4"), Some(r"c:\"), Some(r"C:\")), None, "a link on the same drive");
        assert!(follow_refuses(clip, None, Some(r"C:\"), None).unwrap().contains("couldn't tell where"));
        assert!(follow_refuses(clip, Some(r"\\nas\share\a.mp4"), Some(r"C:\"), None).unwrap().contains("network folder"));
        assert!(follow_refuses(clip, Some(r"\\?\UNC\nas\share\a.mp4"), Some(r"C:\"), Some(r"\\nas\share\")).unwrap().contains("network folder"));
        assert!(follow_refuses(clip, Some(r"D:\Clips\a.mp4"), Some(r"C:\"), Some(r"D:\")).unwrap().contains("another drive"), "a junction to another drive");
        assert!(follow_refuses(clip, Some(clip), None, Some(r"C:\")).unwrap().contains("which drive"));
        // Not a full path on a drive letter: a volume path, a relative one, one without its drive.
        for odd in [r"\\?\Volume{12345678-0000-0000-0000-000000000000}\Clips\a.mp4", r"Clips\a.mp4", r"\Clips\a.mp4", r"C:Clips\a.mp4", r"1:\a.mp4"] {
            assert!(follow_refuses(clip, Some(odd), Some(r"C:\"), Some(r"C:\")).unwrap().contains("full drive path"), "{odd}");
        }
        assert_eq!(follow_refuses(clip, Some(r"\\?\C:\Clips\a.mp4"), Some(r"C:\"), Some(r"C:\")), None, "the long form of a drive path");
        // A SUBST drive S: for C:\Sub: Windows gives the root as S:\ (another drive) or as C:\ (not
        // the root of S:\a.mp4); refused either way.
        assert!(follow_refuses(r"S:\a.mp4", Some(r"C:\Sub\a.mp4"), Some(r"S:\"), Some(r"C:\")).is_some());
        assert!(follow_refuses(r"S:\a.mp4", Some(r"C:\Sub\a.mp4"), Some(r"C:\"), Some(r"C:\")).is_some());
        // A drive mounted in a folder: its root is that folder, on both sides.
        assert_eq!(follow_refuses(r"C:\Mnt\Clips\a.mp4", Some(r"C:\Mnt\Clips\a.mp4"), Some(r"C:\Mnt\"), Some(r"C:\Mnt\")), None);
        // The temp folder's root is its drive's top folder.
        let temp = std::env::temp_dir();
        assert!(volume_root(&temp).is_some_and(|r| relative(&temp.display().to_string(), &r).is_some()));
    }

    /// Needs a SUBST drive set up by hand (`subst S: C:\SomeFolder`), with RV_SUBST_DIR set to a
    /// folder on it (`S:\`): auto-cleanup leaves a file there alone. Skips when it isn't set.
    #[test]
    #[ignore]
    fn cleanup_leaves_a_file_on_a_subst_drive() {
        let Ok(dir) = std::env::var("RV_SUBST_DIR") else { return };
        let f = Path::new(&dir).join("instant-replay-subst-test.txt");
        std::fs::write(&f, b"test").unwrap();
        let refused = recycle_unasked(&f);
        let there = f.exists();
        let _ = std::fs::remove_file(&f);
        assert!(refused.is_err() && there, "{refused:?}");
    }

    /// Needs a junction set up by hand to a folder on another drive (`mklink /J C:\Clips D:\Clips`),
    /// with RV_JUNCTION_DIR set to it (`C:\Clips`): auto-cleanup leaves a file in it alone. Skips
    /// when it isn't set.
    #[test]
    #[ignore]
    fn cleanup_leaves_a_file_through_a_junction_to_another_drive() {
        let Ok(dir) = std::env::var("RV_JUNCTION_DIR") else { return };
        let f = Path::new(&dir).join("instant-replay-junction-test.txt");
        std::fs::write(&f, b"test").unwrap();
        let refused = recycle_unasked(&f);
        let there = f.exists();
        let _ = std::fs::remove_file(&f);
        assert!(refused.is_err() && there, "{refused:?}");
    }

    /// A clip starred while a cleanup pass runs is spared; one that can't be moved is left alone
    /// from then on.
    #[test]
    fn cleanup_spares_a_clip_starred_during_the_pass() {
        let (a, b, c) = (PathBuf::from(r"D:\Clips\a.mp4"), PathBuf::from(r"D:\Clips\b.mp4"), PathBuf::from(r"D:\Clips\c.mp4"));
        let favs = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let recycled = std::cell::RefCell::new(Vec::new());
        let mut skipped = std::collections::HashSet::new();
        let recycle = |p: &Path| {
            anyhow::ensure!(p != c, "open somewhere");
            recycled.borrow_mut().push(p.to_path_buf());
            // b is starred (written another way) while a is being recycled.
            favs.borrow_mut().insert(r"d:/clips/B.mp4".to_string());
            Ok(())
        };
        let mut done = Vec::new();
        cleanup_pass([&a, &b, &c].map(|p| (p.clone(), 1)).into(), &mut skipped, || Ok(favs.borrow().clone()), |_| None, recycle, |p| done.push(p.to_path_buf()));
        assert_eq!(*recycled.borrow(), vec![a.clone()]);
        assert_eq!(done, vec![a.clone()]);
        assert!(skipped.contains(&c) && !skipped.contains(&b));
        // The stars can't be told any more: nothing else goes, and nothing is given up on.
        cleanup_pass(vec![(b.clone(), 1)], &mut skipped, || Err("held".into()), |_| None, |_| unreachable!(), |_| {});
        assert!(!skipped.contains(&b));
        // The next pass doesn't try c again.
        cleanup_pass(vec![(c.clone(), 1)], &mut skipped, || Ok(favs.borrow().clone()), |_| None, |_| unreachable!(), |_| {});
    }

    /// A pass bigger than the Recycle Bin stops before Windows would drop what's in it, whether or
    /// not Windows' own count keeps up, and goes on once there's room. A full bin on one drive
    /// doesn't hold back another's, and a clip no bin takes is refused, not waited for. Nothing
    /// real is moved: the bins are made up.
    #[test]
    fn cleanup_stops_when_the_bin_is_full() {
        let gb = 1u64 << 30;
        let empty = Bin { drive: Drive::Fixed, volume: true, answers: true, policy_off: false, nuke: false, max: Some(10 * gb), share: None, used: 0 };
        assert_eq!(bin_room(empty, 0), 10 * gb);
        assert!(bin_room(Bin { used: 6 * gb, ..empty }, 0) < 4 * gb, "a little stays free");
        assert_eq!(bin_room(Bin { used: 12 * gb, ..empty }, 0), 0);
        let clip = |n: u32| (PathBuf::from(format!(r"D:\Clips\{n}.mp4")), 3 * gb);
        for keeps_up in [true, false] {
            // 2 GB of the user's own things are in D:'s bin already.
            let (d, moved) = (std::cell::Cell::new(2 * gb), std::cell::RefCell::new(Vec::new()));
            let shown = std::cell::Cell::new(d.get());
            let bin = |p: &Path| {
                let on_d = p.starts_with(r"D:\");
                Some((if on_d { "d" } else { "e" }.to_string(), Bin { used: if on_d { shown.get() } else { 0 }, ..empty }))
            };
            let recycle = |p: &Path| {
                if p.starts_with(r"D:\") {
                    d.set(d.get() + 3 * gb);
                    assert!(d.get() <= 10 * gb, "Windows would drop the oldest in the bin");
                    if keeps_up {
                        shown.set(d.get());
                    }
                }
                anyhow::ensure!(!p.ends_with("huge.mp4"), "bigger than the bin");
                moved.borrow_mut().push(p.display().to_string());
                Ok(())
            };
            let mut skipped = std::collections::HashSet::new();
            let huge = PathBuf::from(r"E:\Clips\huge.mp4");
            let plan = vec![clip(1), clip(2), clip(3), (PathBuf::from(r"D:\Clips\small.mp4"), 1), (PathBuf::from(r"E:\Clips\4.mp4"), gb), (huge.clone(), 11 * gb)];
            let waiting = cleanup_pass(plan, &mut skipped, || Ok(Default::default()), bin, recycle, |_| {});
            assert_eq!(waiting, 2, "the third, and the small one after it: the oldest go first");
            assert_eq!(*moved.borrow(), [r"D:\Clips\1.mp4", r"D:\Clips\2.mp4", r"E:\Clips\4.mp4"]);
            assert_eq!(skipped, [huge].into(), "one that waits isn't given up on");
            // The user emptied it: the next pass goes on.
            d.set(0);
            shown.set(0);
            assert_eq!(cleanup_pass(vec![clip(3)], &mut skipped, || Ok(Default::default()), bin, recycle, |_| {}), 0);
            assert_eq!(moved.borrow().len(), 4);
            // It fills up between the look at it and the move: that drive's clips wait, too.
            let full = |p: &Path| if p.starts_with(r"D:\") { Err(BinFull.into()) } else { Ok(()) };
            skipped.clear();
            let plan = vec![clip(1), clip(2), (PathBuf::from(r"E:\Clips\4.mp4"), gb)];
            assert_eq!(cleanup_pass(plan, &mut skipped, || Ok(Default::default()), bin, full, |_| {}), 2);
            assert!(skipped.is_empty(), "not given up on until the next start");
        }
    }

    #[test]
    fn renames_safely() {
        let dir = std::env::temp_dir().join("instant-replay-rename");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("Replay 1.mp4");
        std::fs::write(&clip, b"x").unwrap();
        std::fs::write(dir.join("Taken.mp4"), b"y").unwrap();
        // Bad characters go, the extension stays and isn't doubled.
        let a = rename(&clip, "ace: clutch?").unwrap();
        assert_eq!(a.file_name().unwrap(), "ace clutch.mp4");
        let b = rename(&a, "Ace Clutch.MP4").unwrap();
        assert_eq!(b.file_name().unwrap(), "Ace Clutch.mp4");
        // Never over another file, never to nothing.
        assert!(rename(&b, "taken").is_err());
        assert!(rename(&b, " ?. ").is_err());
        // A name ending in a wide character next to where the extension would be.
        let c = rename(&b, "Ślą").unwrap();
        assert_eq!(c.file_name().unwrap(), "Ślą.mp4");
        assert_eq!(std::fs::read(&c).unwrap(), b"x");
        assert_eq!(std::fs::read(dir.join("Taken.mp4")).unwrap(), b"y");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cleanup_picks_oldest_and_spares_favorites() {
        let now = SystemTime::now();
        let hours = |h: u64| now - std::time::Duration::from_secs(h * 3600);
        let clip = |name: &str, gb: u64, modified| Clip { path: PathBuf::from(name), name: name.into(), bytes: gb << 30, modified, since: modified, group: None, is_picture: false };
        let clips = vec![
            clip("new", 5, now - std::time::Duration::from_secs(60)),
            clip("a", 2, hours(1)),
            clip("fav", 50, hours(500)),
            clip("b", 2, hours(30)),
            clip("c", 2, hours(60)),
        ];
        let favs = ["fav".to_string()].into();
        let names = |rule| cleanup_plan(&clips, &favs, &Recycled::new(), rule, now).iter().map(|p| p.display().to_string()).collect::<Vec<_>>();
        // 11 GB besides the favorite; under 8 GB means the two oldest go. The new clip is never picked.
        assert_eq!(names(Cleanup { max_bytes: Some(8 << 30), max_age: None }), ["c", "b"]);
        assert_eq!(names(Cleanup { max_bytes: Some(1 << 30), max_age: None }), ["c", "b", "a"]);
        assert_eq!(names(Cleanup { max_bytes: None, max_age: Some(std::time::Duration::from_secs(48 * 3600)) }), ["c"]);
        assert!(names(Cleanup { max_bytes: Some(20 << 30), max_age: None }).is_empty());
        assert!(names(Cleanup::default()).is_empty());
    }

    /// An old video copied into the clips folder is new there: made on disk with an old modified
    /// date, neither auto-cleanup nor the archive takes it until it's been there as long.
    #[test]
    fn an_old_video_copied_in_is_new() {
        let dir = std::env::temp_dir().join(format!("instant-replay-copied-in-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let day = std::time::Duration::from_secs(86_400);
        std::fs::write(dir.join("a.mp4"), b"clip").unwrap();
        std::fs::File::options().write(true).open(dir.join("a.mp4")).unwrap().set_modified(SystemTime::now() - 400 * day).unwrap();
        let clips = list(&dir.to_string_lossy(), usize::MAX);
        let rule = Cleanup { max_bytes: Some(1), max_age: Some(30 * day) };
        let taken = |now| (cleanup_plan(&clips, &Default::default(), &Recycled::new(), rule, now).len(), archive_plan(&clips, 30 * day, now).len());
        assert_eq!(taken(SystemTime::now()), (0, 0));
        assert_eq!(taken(SystemTime::now() + 31 * day), (1, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip auto-cleanup recycled and the user put back (its dates and size as they were, its name
    /// maybe not) isn't taken again, also after a restart, and doesn't count toward the size. One
    /// that couldn't be saved is still known, and saved the next time. Temp files.
    #[test]
    fn a_restored_clip_stays() {
        let dir = std::env::temp_dir().join(format!("instant-replay-restored-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("recycled.json");
        let now = SystemTime::now();
        let clip = |name: &str, days: u64| {
            let modified = now - std::time::Duration::from_secs(days * 86_400);
            Clip { path: name.into(), name: name.into(), bytes: 1 << 30, modified, since: modified, group: None, is_picture: false }
        };
        let rule = Cleanup { max_bytes: Some(1 << 30), max_age: None };
        let known = Mutex::new(Recycled::new());
        known.lock().unwrap().insert(recycled_mark(&clip("a.mp4", 9)));
        sync_recycled(&file, &known).unwrap();
        // The next start.
        let known = Mutex::new(Recycled::new());
        let before = sync_recycled(&file, &known).unwrap();
        let clips = [clip("a (put back).mp4", 9), clip("b.mp4", 8), clip("c.mp4", 7)];
        assert_eq!(cleanup_plan(&clips, &Default::default(), &before, rule, now), [PathBuf::from("b.mp4")]);
        // Held: cleanup skips its pass, and what's added meanwhile isn't forgotten.
        let held = hold(&file);
        known.lock().unwrap().insert(recycled_mark(&clips[1]));
        assert!(sync_recycled(&file, &known).is_err());
        drop(held);
        assert_eq!(sync_recycled(&file, &known).unwrap().len(), 2);
        assert_eq!(read_store::<Recycled>(&file).unwrap().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The clock set a year ahead (or back) stops the passes for an hour after the last change; a
    /// long sleep, or Windows setting it right by seconds, doesn't.
    #[test]
    fn a_clock_jump_holds_the_passes() {
        let secs = std::time::Duration::from_secs;
        let (now, at) = (SystemTime::now(), std::time::Instant::now());
        let mut clock = Clock::resume(None, now, at);
        assert!(clock.steady(now + secs(60), at + secs(60)));
        assert!(clock.steady(now + secs(40_000 + 20), at + secs(40_000)), "slept; set right by 20 s");
        let year = secs(365 * 86_400);
        assert!(!clock.steady(now + year + secs(40_060), at + secs(40_060)));
        assert!(!clock.steady(now + year + secs(40_120), at + secs(40_120)), "still wrong a minute later");
        assert!(!clock.steady(now + secs(40_180), at + secs(40_180)), "set right: that's a change too");
        assert!(clock.steady(now + secs(43_800), at + secs(43_800)));
    }

    /// A clock that's wrong when the app starts, and a wait cut short by closing the app: the passes
    /// wait the rest of the hour, short runs added up. Each start is made up. Temp file.
    #[test]
    fn a_clock_hold_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("instant-replay-clock-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("holds.json");
        let secs = std::time::Duration::from_secs;
        let (now, at) = (SystemTime::now(), std::time::Instant::now());
        // Looks once a minute from a new start with the clock at `start`; the last one's answer.
        let run = |start: SystemTime, minutes: u64| {
            let mut clock = None;
            (0..=minutes).map(|m| clock_steady_in(&file, &mut clock, start + secs(m * 60), at + secs(m * 60))).last().unwrap()
        };
        let day = secs(86_400);
        assert!(run(now, 10), "the first start ever");
        assert!(run(now + day * 7, 10), "used once a week");
        assert!(!run(now + day * 365, 20), "a year ahead at start");
        assert!(!run(now + day * 365 + secs(1500), 20), "a restart goes on waiting");
        assert!(run(now + day * 365 + secs(3000), 25), "an hour in all");
        assert!(!run(now + day * 8, 59), "set right while the app was closed: that's a change too");
        assert!(run(now + day * 8 + secs(3600), 5));
        // Held: whether a wait was running can't be told.
        let busy = hold(&file);
        assert!(!run(now + day * 9, 0));
        drop(busy);
        assert!(run(now + day * 9, 0));
        // Nonsense in it is a change, not a crash.
        assert!(!Clock::resume(Some((u64::MAX, u64::MAX)), now, at).wait.is_zero());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn archive_picks_old_clips_oldest_first() {
        let now = SystemTime::now();
        let days = |d: u64| now - std::time::Duration::from_secs(d * 86_400);
        let clip = |name: &str, modified| Clip { path: PathBuf::from(name), name: name.into(), bytes: 1, modified, since: modified, group: None, is_picture: false };
        let clips = vec![clip("new", now), clip("b", days(10)), clip("a", days(40)), clip("c", days(6))];
        let names = |d: u64| archive_plan(&clips, std::time::Duration::from_secs(d * 86_400), now).iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(7), ["a", "b"]);
        assert_eq!(names(0), ["a", "b", "c"], "the newest is never picked");
        assert!(inside(r"D:\Clips\archive", r"d:\clips") && inside(r"D:\Clips", r"D:\Clips"));
        assert!(!inside(r"E:\Archive", r"D:\Clips") && !inside(r"D:\Clips2", r"D:\Clips"));
    }

    /// Moves a clip between two temp folders (on two drives here: temp on C:, target on D:, so
    /// the copy-then-remove path runs) keeping its game folder, never over a clip already there.
    #[test]
    fn archive_moves_into_game_folder() {
        let (from, to) = (std::env::temp_dir().join("instant-replay-archive-from"), Path::new(env!("CARGO_MANIFEST_DIR")).join(r"target\archive-test"));
        for d in [&from, &to] {
            let _ = std::fs::remove_dir_all(d);
        }
        std::fs::create_dir_all(from.join("VALORANT")).unwrap();
        std::fs::create_dir_all(to.join("VALORANT")).unwrap();
        let clip = from.join(r"VALORANT\x.mp4");
        std::fs::write(&clip, b"clip").unwrap();
        std::fs::write(to.join(r"VALORANT\x.mp4"), b"older").unwrap();
        let new = move_into(&clip, &to.join("VALORANT"), "").unwrap();
        assert_eq!(new, to.join(r"VALORANT\x (2).mp4"));
        assert_eq!(std::fs::read(&new).unwrap(), b"clip");
        assert_eq!(std::fs::read(to.join(r"VALORANT\x.mp4")).unwrap(), b"older");
        assert!(!clip.exists() && !to.join(r"VALORANT\x (2).mp4.part").exists());
        // The Archive view lists both, in their game folder; a folder that isn't there is offline.
        let shown = archived(&to).unwrap();
        assert!(shown.len() == 2 && shown.iter().all(|c| c.group.as_deref() == Some("VALORANT")));
        assert!(archived(&to.join("not plugged in")).is_none());
        for d in [&from, &to] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// A new clip gets the game in front of its name, also when it stays in the same folder.
    /// To another drive, the clip is only removed once its copy is flushed to the disk and checked:
    /// with either not so, there's no copy under its name and the clip stays. Temp files.
    #[test]
    fn a_copy_is_flushed_and_checked_before_it_counts() {
        let dir = std::env::temp_dir().join(format!("instant-replay-flush-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (clip, dest) = (dir.join("a.mp4"), dir.join("copy.mp4"));
        std::fs::write(&clip, b"clip").unwrap();
        let left = || (clip.exists(), dest.exists(), dir.join("copy.mp4.part").exists());
        assert!(copy_checked(&clip, &dest, |_| Err(std::io::Error::from_raw_os_error(50))).is_err(), "the drive can't flush");
        assert_eq!(left(), (true, false, false));
        // Same size, other bytes: what a drive that lost some of it leaves.
        assert!(copy_checked(&clip, &dest, |part| std::fs::write(part, b"clxp")).is_err(), "it reads back different");
        assert_eq!(left(), (true, false, false));
        copy_then_remove(&clip, &dest).unwrap();
        assert_eq!(left(), (false, true, false));
        // A file that got the name while it was copied stays, and so does the clip.
        std::fs::write(&clip, b"clip").unwrap();
        std::fs::remove_file(&dest).unwrap();
        let taken = copy_checked(&clip, &dest, |_| std::fs::write(&dest, b"theirs")).unwrap_err();
        assert_eq!((taken.kind(), left()), (std::io::ErrorKind::AlreadyExists, (true, true, false)));
        assert_eq!(std::fs::read(&dest).unwrap(), b"theirs");
        // A read-only clip goes too, and its copy stays read-only.
        std::fs::remove_file(&dest).unwrap();
        set_read_only(&clip, true).unwrap();
        assert!(copy_checked(&clip, &dest, |_| Err(std::io::Error::from_raw_os_error(112))).is_err());
        assert_eq!(left(), (true, false, false), "nothing left of a copy cut short");
        copy_then_remove(&clip, &dest).unwrap();
        assert_eq!(left(), (false, true, false));
        assert!(std::fs::metadata(&dest).unwrap().permissions().readonly());
        set_read_only(&dest, false).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file that gets the free name just before the move stays, on the same drive and on another:
    /// the clip takes the next name. Also at a path past Windows' old limit. Temp files.
    #[test]
    fn a_move_never_replaces_a_file_that_appeared() {
        let dir = std::env::temp_dir().join(format!("instant-replay-appeared-{}", crate::config::random_hex()));
        let to = dir.join("n".repeat(120)).join("n".repeat(120));
        std::fs::create_dir_all(&to).unwrap();
        let clip = dir.join("a.mp4");
        for other_drive in [false, true] {
            std::fs::write(&clip, b"clip").unwrap();
            let _ = std::fs::remove_file(to.join("a.mp4"));
            let _ = std::fs::remove_file(to.join("a (2).mp4"));
            let new = move_into_by(&clip, &to, "", |from, dest| {
                if dest.ends_with("a.mp4") {
                    std::fs::write(dest, b"theirs").unwrap();
                }
                if other_drive { Err(std::io::ErrorKind::CrossesDevices.into()) } else { move_new(from, dest) }
            })
            .unwrap();
            assert_eq!(new, to.join("a (2).mp4"));
            assert_eq!((std::fs::read(to.join("a.mp4")).unwrap(), std::fs::read(&new).unwrap()), (b"theirs".to_vec(), b"clip".to_vec()));
            assert!(!clip.exists());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The archive's drive dropping or filling up partway ends the pass with the backlog kept, and
    /// the next pass goes on with it; a clip that's open somewhere is only skipped itself. Nothing
    /// is moved: the drive is made up.
    #[test]
    fn archive_keeps_the_backlog_when_its_drive_drops() {
        let plan = || ["a", "b", "c", "d"].map(|n| (PathBuf::from(n), PathBuf::from("to"))).to_vec();
        let mut skipped = std::collections::HashSet::new();
        // (what the third clip fails with, whether the folder is there after, why the pass stopped)
        for (code, there, stop) in [(64, true, ArchiveStop::Gone), (3, false, ArchiveStop::Gone), (112, true, ArchiveStop::Full), (5, true, ArchiveStop::Denied), (19, true, ArchiveStop::Denied)] {
            let mut done = Vec::new();
            let shift = |p: &Path, dir: &Path| match p.to_str().unwrap() {
                "a" => Err(std::io::Error::from_raw_os_error(32)),
                "c" => Err(std::io::Error::from_raw_os_error(code)),
                "d" => panic!("the pass went on after its drive failed ({code})"),
                _ => Ok(dir.join(p)),
            };
            // While a's failure is looked at, the drive is still there.
            let looks = std::cell::Cell::new(0);
            let there = || {
                looks.set(looks.get() + 1);
                there || looks.get() == 1
            };
            skipped.clear();
            let got = archive_pass(plan(), &mut skipped, || Ok(()), there, || false, shift, |old, _| done.push(old.to_path_buf()));
            assert_eq!(got, Some(stop), "{code}");
            assert_eq!(done, [PathBuf::from("b")]);
            assert_eq!(skipped, [PathBuf::from("a")].into(), "only the clip that's open");
        }
        // One game folder there is locked, the archive itself isn't: only its clip is left.
        let mut done = Vec::new();
        let shift = |p: &Path, dir: &Path| if p == Path::new("a") { Err(std::io::Error::from_raw_os_error(5)) } else { Ok(dir.join(p)) };
        skipped.clear();
        assert_eq!(archive_pass(plan(), &mut skipped, || Ok(()), || true, || true, shift, |old, _| done.push(old.to_path_buf())), None);
        assert_eq!((done.len(), skipped.len()), (3, 1));
        // Back: the next pass goes on with the rest.
        let mut done = Vec::new();
        assert_eq!(archive_pass(plan()[2..].to_vec(), &mut skipped, || Ok(()), || true, || true, |p, dir| Ok(dir.join(p)), |old, _| done.push(old.to_path_buf())), None);
        assert_eq!(done, [PathBuf::from("c"), PathBuf::from("d")]);
        // The stars can't be read: nothing goes without them.
        let got = archive_pass(plan(), &mut skipped, || Err("held".into()), || true, || true, |_, _| unreachable!(), |_, _| {});
        assert_eq!(got, Some(ArchiveStop::Unread("held".into())));
        assert_eq!(archive_stop(&std::io::ErrorKind::Unsupported.into(), true, || true), Some(ArchiveStop::NoFlush));
        // Access denied with the archive fine is about that clip.
        assert_eq!(archive_stop(&std::io::Error::from_raw_os_error(5), true, || true), None);
        let dir = std::env::temp_dir().join(format!("instant-replay-can-write-{}", crate::config::random_hex()));
        assert!(!can_write(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(can_write(&dir) && std::fs::read_dir(&dir).unwrap().count() == 0, "nothing left behind");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An archive folder whose drive couldn't flush is tried again once it's picked again.
    #[test]
    fn a_new_archive_folder_is_tried() {
        let rule = |dir: &str| Some(Archive { dir: dir.into(), after: GRACE });
        set_archive("", "", rule("A"));
        *NO_FLUSH.lock().unwrap() = Some("A".into());
        set_archive("", "", rule("A"));
        assert!(NO_FLUSH.lock().unwrap().is_some(), "the same folder");
        set_archive("", "", rule("B"));
        assert!(NO_FLUSH.lock().unwrap().is_none());
        set_archive("", "", None);
    }

    #[test]
    fn saved_clip_gets_game_name() {
        let dir = std::env::temp_dir().join("instant-replay-game-name");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("2026-11-07 21-40-00.mp4");
        std::fs::write(&clip, b"clip").unwrap();
        let new = move_into(&clip, &dir, "VALORANT").unwrap();
        assert_eq!(new, dir.join("VALORANT 2026-11-07 21-40-00.mp4"));
        assert!(!clip.exists());
        let sorted = dir.join("2026-11-07 21-41-00.mp4");
        std::fs::write(&sorted, b"clip").unwrap();
        assert_eq!(move_into(&sorted, &dir.join("VALORANT"), "VALORANT").unwrap(), dir.join(r"VALORANT\VALORANT 2026-11-07 21-41-00.mp4"));
        // OBS's "Replay" goes, and a second clip of the same second is numbered, never put over the first.
        for (n, want) in [(1u8, "VALORANT 11-21-2026 05-53-32 PM.mp4"), (2, "VALORANT 11-21-2026 05-53-32 PM (2).mp4")] {
            let obs = dir.join("Replay 11-21-2026 05-53-32 PM.mp4");
            std::fs::write(&obs, [n]).unwrap();
            assert_eq!(move_into(&obs, &dir, "VALORANT").unwrap(), dir.join(want));
            assert_eq!(std::fs::read(dir.join(want)).unwrap(), [n]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The game takes the place of OBS's "Replay" in either name style, goes in front of a date
    /// alone or any other name, and nothing changes without one.
    #[test]
    fn placed_names() {
        assert_eq!(placed_stem("Replay 11-21-2026 05-53-32 PM", "VALORANT"), "VALORANT 11-21-2026 05-53-32 PM");
        assert_eq!(placed_stem("Replay 2026-11-21 17-53-32", "Elden Ring"), "Elden Ring 2026-11-21 17-53-32");
        assert_eq!(placed_stem("11-21-2026 05-53-32 PM", "VALORANT"), "VALORANT 11-21-2026 05-53-32 PM");
        assert_eq!(placed_stem("2026-11-21 17-53-32", "Desktop"), "Desktop 2026-11-21 17-53-32");
        // Not OBS's name: as before, the game goes in front of all of it.
        for other in ["Replay 1", "Replay  2026-11-21 17-53-32", "Replay 2026-11-21 17-53-32 (trim)", "replay 2026-11-21 17-53-32", "Ace"] {
            assert_eq!(placed_stem(other, "VALORANT"), format!("VALORANT {other}"));
        }
        for stem in ["Replay 11-21-2026 05-53-32 PM", "VALORANT Replay 11-21-2026 05-53-32 PM", "x"] {
            assert_eq!(placed_stem(stem, ""), stem);
        }
        // A game called Replay: never OBS's own name again.
        assert_eq!(placed_stem("Replay 11-21-2026 05-53-32 PM", "Replay"), "Replay Replay 11-21-2026 05-53-32 PM");
        assert_eq!(placed_stem("2026-11-21 17-53-32", "Replay"), "Replay Replay 2026-11-21 17-53-32");
        assert_eq!(placed_stem("Ace", "Replay"), "Replay Ace");
        assert_eq!(placed_stem("2026-11-21 17-53-32", "replay"), "replay 2026-11-21 17-53-32");
    }

    /// A held clip is tried again soon (50, 100, 200 ms), then every 500 ms, for about 5 s in all
    /// (as before the quick first retries).
    #[test]
    fn move_retries_back_off() {
        let waits: Vec<u64> = (0..).map_while(move_retry_wait).map(|d| d.as_millis() as u64).collect();
        assert_eq!(waits[..5], [50, 100, 200, 500, 500]);
        assert!(waits[3..].iter().all(|&w| w == 500));
        let total: u64 = waits.iter().sum();
        assert!((4_500..=5_000).contains(&total), "{total} ms");
        assert_eq!(move_retry_wait(waits.len() as u32), None);
    }

    #[test]
    fn local_time_labels() {
        let now = SystemTime::now();
        assert_eq!(day_label(now), "Today");
        assert_eq!(day_label(now - std::time::Duration::from_secs(86_400)), "Yesterday");
        assert!(time_label(now).ends_with('M'));
        // 2026-01-15 12:00 UTC is Thursday Jan 15 in US time zones.
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_768_478_400);
        assert!(day_label(t).starts_with("Thu, Jan 15"), "{}", day_label(t));
    }

    /// Day headings count calendar days: right after midnight a clip from just before it is
    /// Yesterday, across a month, a year and a leap day too; older days get their date (and the
    /// year when it isn't this one), and a time that couldn't be read is Earlier.
    #[test]
    fn day_headings() {
        let today = (2026, 11, 9);
        assert_eq!(day_heading(Some((2026, 11, 9, 1)), today), "Today");
        assert_eq!(day_heading(Some((2026, 11, 8, 0)), today), "Yesterday");
        assert_eq!(day_heading(Some((2026, 11, 7, 6)), today), "Sat, Nov 7");
        assert_eq!(day_heading(Some((2026, 10, 31, 6)), (2026, 11, 1)), "Yesterday");
        assert_eq!(day_heading(Some((2025, 12, 31, 3)), (2026, 1, 1)), "Yesterday");
        assert_eq!(day_heading(Some((2025, 12, 30, 2)), (2026, 1, 1)), "Tue, Dec 30, 2025");
        assert_eq!(day_heading(Some((2024, 2, 29, 4)), (2024, 3, 1)), "Yesterday");
        assert_eq!(day_heading(None, today), "Earlier");
        assert_eq!(day_number((1970, 1, 1)), 0);
        assert_eq!(day_number((2026, 11, 9)) - day_number((2025, 11, 9)), 365);
    }

    /// A save replaces the file whole and keeps the one before as a backup, which is read when
    /// the file is broken.
    #[test]
    fn tags_file_survives_a_bad_write() {
        let dir = std::env::temp_dir().join("instant-replay-tags-safe");
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("tags.json");
        let mut tags = Tags::new();
        set_tag(&mut tags, Path::new("a.mp4"), "Aces", true);
        save_json(&file, &tags);
        set_tag(&mut tags, Path::new("b.mp4"), "Funny", true);
        save_json(&file, &tags);
        assert_eq!(read_tags(&file).unwrap(), tags);
        assert!(!dir.join("tags.json.tmp").exists());
        std::fs::write(&file, b"{\"a.mp4\": [\"Ac").unwrap();
        assert_eq!(read_tags(&file).unwrap().len(), 1, "the backup, from before the second save");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn game_folder_names() {
        assert_eq!(folder_name_from_title("VALORANT  "), "VALORANT");
        assert_eq!(folder_name_from_title("Elden Ring - v1.2"), "Elden Ring");
        assert_eq!(folder_name_from_title("Counter-Strike 2"), "Counter-Strike 2");
        assert_eq!(folder_name_from_title(""), "Desktop");
        assert_eq!(folder_name_from_title("Program Manager"), "Desktop");
        // The firewall's prompt on Windows 11 and 10.
        assert_eq!(folder_name_from_title("Windows Security"), "Desktop");
        assert_eq!(folder_name_from_title("Windows Security Alert"), "Desktop");
        assert_eq!(folder_name_from_title("a?b*c"), "abc");
        // Never a folder outside the clips folder.
        assert_eq!(folder_name_from_title(".. . - Google Chrome"), "Desktop");
        assert_eq!(folder_name_from_title("."), "Desktop");
    }

    #[test]
    fn free_space_reads() {
        assert!(free_space(&std::env::temp_dir().display().to_string()).unwrap() > 0);
    }

    /// One form for every way a path can be typed; `fold` drops the case too.
    #[test]
    fn paths_tidy_and_fold() {
        assert_eq!(tidy("D:/Clips//VALORANT/"), r"D:\Clips\VALORANT");
        assert_eq!(tidy(r"\\?\D:\Clips\a.mp4"), r"D:\Clips\a.mp4");
        assert_eq!(tidy(r"\\?\UNC\nas\share\a.mp4"), r"\\nas\share\a.mp4");
        assert_eq!(tidy("//nas/share/"), r"\\nas\share");
        assert_eq!(tidy("D:/"), r"D:\");
        assert_eq!(tidy(r"D:\Clips\a.mp4"), r"D:\Clips\a.mp4");
        assert_eq!(fold(r"d:/CLIPS/a.MP4"), fold(r"D:\Clips\a.mp4"));
        assert_ne!(fold(r"D:\Clips\a.mp4"), fold(r"D:\Clips2\a.mp4"));
        let keys = [r"D:\Clips\b.mp4".to_string(), r"D:\Clips\A.mp4".to_string()];
        assert_eq!(stored_key(keys.iter(), Path::new("d:/clips/a.mp4")), Some(&keys[1]));
        assert_eq!(stored_key(keys.iter(), Path::new(r"D:\Clips\c.mp4")), None);
        assert_eq!(relative(r"d:\CLIPS\VALORANT\a.mp4", "D:/Clips/"), Some(PathBuf::from(r"VALORANT\a.mp4")));
        assert_eq!(relative(r"D:\Clips2\a.mp4", r"D:\Clips"), None);
    }

    /// Stores written by older versions, with the same clip under keys that differ in case or
    /// slashes, load as one entry per clip (tags put together); so does yesterday's copy when the
    /// file itself is broken. Temp files, not the real ones.
    #[test]
    fn stores_load_with_one_key_per_clip() {
        let dir = std::env::temp_dir().join("instant-replay-tidy-load");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (favs, tags, notes) = (dir.join("favorites.json"), dir.join("tags.json"), dir.join("notes.json"));
        std::fs::write(&favs, r#"["D:/Clips/a.mp4", "d:\\clips\\A.mp4", "\\\\?\\D:\\Clips\\b.mp4"]"#).unwrap();
        assert_eq!(read_favorites(&favs).unwrap(), [r"D:\Clips\a.mp4".to_string(), r"D:\Clips\b.mp4".to_string()].into());
        std::fs::write(&tags, r#"{"D:/Clips/a.mp4": ["Aces"], "d:\\clips\\A.mp4": ["Funny"]}"#).unwrap();
        let t = read_tags(&tags).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[r"D:\Clips\a.mp4"].iter().collect::<Vec<_>>(), ["Aces", "Funny"]);
        std::fs::write(&notes, r#"{"D:/Clips/a.mp4": "first", "d:\\clips\\A.mp4": "second"}"#).unwrap();
        assert_eq!(read_notes(&notes).unwrap().into_iter().collect::<Vec<_>>(), [(r"D:\Clips\a.mp4".to_string(), "first".to_string())]);
        // Saved again, the tidy keys are what's written.
        save_json(&tags, &t);
        assert!(std::fs::read_to_string(&tags).unwrap().contains(r#""D:\\Clips\\a.mp4""#));
        // The file broken: yesterday's copy (.json.bak) loads the same way.
        std::fs::write(dir.join("favorites.json.bak"), r#"["D:/Clips/c.mp4"]"#).unwrap();
        std::fs::write(&favs, b"[\"D:").unwrap();
        assert_eq!(read_favorites(&favs).unwrap(), [r"D:\Clips\c.mp4".to_string()].into());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clips folder change carries keys to the same place in the new folder when the file is
    /// there, always when only the case or slashes changed, leaves ones still at the old place, and
    /// calls the rest lost. Keys outside the old folder are left alone.
    #[test]
    fn folder_change_carries_keys() {
        let keys: Vec<String> = [r"D:\Clips\a.mp4", r"D:\Clips\VALORANT\b.mp4", r"D:\Clips\c.mp4", r"F:\Other\x.mp4"].map(String::from).into();
        let on_disk: std::collections::HashSet<PathBuf> = [r"E:\New\a.mp4", r"D:\Clips\VALORANT\b.mp4", r"F:\Other\x.mp4"].map(PathBuf::from).into();
        let exists = |p: &Path| on_disk.contains(p);
        let (moves, lost) = refolder_plan(&keys, r"D:\Clips", "E:/New/", exists);
        assert_eq!(moves, [(keys[0].clone(), r"E:\New\a.mp4".to_string())]);
        assert_eq!(lost, [keys[2].clone()]);
        // Retyped with other case and slashes: every key follows, nothing is looked up.
        let (moves, lost) = refolder_plan(&keys, r"D:\Clips", "d:/clips/", |_| false);
        assert_eq!(moves.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), [r"d:\clips\a.mp4", r"d:\clips\VALORANT\b.mp4", r"d:\clips\c.mp4"]);
        assert!(lost.is_empty());
        assert_eq!(refolder_plan(&keys, r"D:\Clips", r"D:\Clips", |_| false), (vec![], vec![]), "same folder: nothing to do");
        // Carried into a map: what's already at the new key stays, the carried entry fills in.
        let mut tags: Tags = [(keys[0].clone(), ["Aces".to_string()].into()), (r"E:\New\a.mp4".to_string(), ["Funny".to_string()].into())].into();
        assert!(rekey_map(&mut tags, &[(keys[0].clone(), r"E:\New\a.mp4".to_string())], |a, b| a.extend(b)));
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[r"E:\New\a.mp4"].len(), 2);
        assert!(!rekey_map(&mut tags, &[(keys[2].clone(), "x".into())], |a, b| a.extend(b)), "nothing at that key");
        let lost: std::collections::BTreeSet<String> = [keys[2].clone(), keys[3].clone()].into();
        assert_eq!(lost_stars(&lost, &[keys[2].clone()].into()), 1);
        assert_eq!(lost_stars(&lost, &[keys[0].clone()].into()), 0);
    }

    /// A store that can't be saved under the new clips folder leaves the folder they're filed
    /// against as it was, so the next start re-keys again, and auto-cleanup holds off in the new
    /// folder until then; once every store saves, it's recorded and cleanup goes on.
    #[test]
    fn failed_store_save_keeps_the_old_filed_folder() {
        let dir = std::env::temp_dir().join(format!("instant-replay-refile-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (favs, filed) = (dir.join("favorites.json"), dir.join("filed.json"));
        std::fs::write(&favs, r#"["D:\\Old\\a.mp4"]"#).unwrap();
        assert!(save_json(&filed, &r"D:\Old".to_string()));
        let moves = [(r"D:\Old\a.mp4".to_string(), r"E:\New\a.mp4".to_string())];
        // The stars can't be saved: a folder stands where their new file is written first.
        let block = favs.with_extension("json.tmp");
        std::fs::create_dir_all(&block).unwrap();
        let book = book_in(&dir);
        assert!(book.load().0.is_ok());
        let saved = book.rekey(&moves);
        assert!(!saved);
        assert!(!save_filed_in(&filed, r"E:\New", saved));
        assert_eq!(read_filed(&filed).unwrap().as_deref(), Some(r"D:\Old"));
        assert!(cleanup_stars(&book, &filed, r"E:\New").is_err(), "auto-cleanup holds off in the new folder");
        assert_eq!(read_favorites(&favs).unwrap(), [r"D:\Old\a.mp4".to_string()].into(), "the stars on disk are as they were");
        // Saved the next time: the new folder is recorded.
        std::fs::remove_dir(&block).unwrap();
        let book = book_in(&dir);
        assert!(book.load().0.is_ok());
        let saved = book.rekey(&moves);
        assert!(saved);
        assert!(save_filed_in(&filed, r"E:\New", saved));
        assert_eq!(read_filed(&filed).unwrap().as_deref(), Some(r"E:\New"));
        assert!(cleanup_stars(&book, &filed, r"e:/new/").is_ok(), "auto-cleanup goes on (case and slashes aside)");
        assert!(!unfiled(None, r"E:\New"), "none recorded yet");
        assert_eq!(read_favorites(&favs).unwrap(), [r"E:\New\a.mp4".to_string()].into());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip OBS is still writing (its writers share every kind of access, so a plain open for
    /// writing works) isn't listed until it's closed; one only being read is.
    #[test]
    fn list_skips_a_clip_still_being_written() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("instant-replay-list-writing-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("a.mp4");
        let writer = std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(1 | 2 | 4).open(&clip).unwrap();
        let listed = || list(&dir.to_string_lossy(), usize::MAX).len();
        assert_eq!(listed(), 0);
        drop(writer);
        let reader = std::fs::File::open(&clip).unwrap();
        assert_eq!(listed(), 1);
        drop(reader);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Stars left under an earlier clips folder (by a version before they followed a change) are
    /// lost when they can be found by fingerprint, and only listed when they can't. Stars in the
    /// clips folder or the archive folder, however typed, aren't strays. Nothing is looked at on disk.
    #[test]
    fn stray_stars_from_an_earlier_folder() {
        let favs: std::collections::BTreeSet<String> = [r"D:\Clips\VALORANT\a.mp4", r"N:\Archive\b.mp4", r"Q:\Old clips\c.mp4", r"Q:\Old clips\d.mp4", r"\\nas\old\e.mp4"].map(String::from).into();
        let prints: Prints = [(r"q:\old clips\C.mp4".to_string(), "1:x".to_string()), (r"\\nas\old\e.mp4".to_string(), "2:y".to_string()), (r"D:\Clips\VALORANT\a.mp4".to_string(), "3:z".to_string())].into();
        let (lost, unknown) = stray_stars(&favs, &prints, "d:/clips/", r"N:\Archive");
        assert_eq!(lost, [r"Q:\Old clips\c.mp4", r"\\nas\old\e.mp4"].map(String::from).into());
        assert_eq!(unknown, [r"Q:\Old clips\d.mp4"]);
        // No archive folder: an archived star is a stray too.
        assert!(stray_stars(&favs, &prints, r"D:\Clips", "").1.contains(&r"N:\Archive\b.mp4".to_string()));
        assert_eq!(stray_stars(&favs, &prints, r"D:\Clips\VALO", r"N:\Archive").0.len(), 3, "a folder whose name starts the same isn't it");
    }

    /// A star filed under the clips folder typed another way still keeps its clip out of cleanup.
    #[test]
    fn cleanup_spares_a_star_written_another_way() {
        let now = SystemTime::now();
        let clip = |name: &str| Clip { path: PathBuf::from(name), name: name.into(), bytes: 1 << 30, modified: now - std::time::Duration::from_secs(86_400), since: now - std::time::Duration::from_secs(86_400), group: None, is_picture: false };
        let clips = vec![clip(r"D:\Clips\fav.mp4"), clip(r"D:\Clips\other.mp4")];
        let favs = ["d:/CLIPS/FAV.mp4".to_string()].into();
        let plan = cleanup_plan(&clips, &favs, &Recycled::new(), Cleanup { max_bytes: Some(1), max_age: None }, now);
        assert_eq!(plan, [PathBuf::from(r"D:\Clips\other.mp4")]);
    }

    /// Auto-cleanup and the archive stay out of a drive's top folder, the user's own folders and a
    /// folder holding one, however typed; a folder of its own inside one is fine.
    #[test]
    fn rules_stay_out_of_shared_folders() {
        let known: Vec<(&str, PathBuf)> = [("Videos", r"C:\Users\v\Videos"), ("Pictures", r"D:\Pics\Pictures"), ("user", r"C:\Users\v")].map(|(n, p)| (n, PathBuf::from(p))).into();
        let why = |f: &str| shared_folder(f, &known);
        assert_eq!(why(r"C:\Users\v\Videos").as_deref(), Some("your Videos folder"));
        assert_eq!(why("c:/users/V/videos/").as_deref(), Some("your Videos folder"));
        assert_eq!(why(r"\\?\C:\Users\v\Videos").as_deref(), Some("your Videos folder"));
        assert_eq!(why(r"C:\Users\v").as_deref(), Some("your user folder"));
        assert_eq!(why(r"D:\Pics").as_deref(), Some("the folder that holds your Pictures folder"));
        assert_eq!(why("D:/").as_deref(), Some("the top of drive D:"));
        assert_eq!(why(r"\\nas\share\").as_deref(), Some(r"the top of \\nas\share"));
        // Clips are listed one folder down, so files right in the user folder would be too.
        assert_eq!(why(r"C:\Users").as_deref(), Some("the folder that holds your user folder"));
        for fine in [r"C:\Users\v\Videos\Replay Vault Clips", r"E:\Clips", r"\\nas\share\clips", "", "  "] {
            assert_eq!(why(fine), None, "{fine}");
        }
        // Used anyway once confirmed for that folder (however typed); another folder isn't.
        let off = |f: &str, ok: &str| rules_off(f, f, ok, &known);
        assert_eq!(off("E:/", r"E:\"), None);
        assert_eq!(off(r"c:\users\V\videos\", r"C:\Users\v\Videos"), None);
        assert_eq!(off("F:/", r"E:\").as_deref(), Some("the top of drive F:"));
        assert_eq!(off(r"C:\Users\v\Videos", r"C:\Users\v").as_deref(), Some("your Videos folder"));
        assert_eq!(off(r"C:\Users\v\Videos", " ").as_deref(), Some("your Videos folder"));
        assert_eq!(off(r"E:\Clips", r"C:\Users\v\Videos"), None, "a fine folder stays fine");
        // This PC's own folders are found, and the default clips folder is fine.
        assert!(known_folders().iter().any(|(n, p)| *n == "Videos" && !p.as_os_str().is_empty()));
        assert_eq!(folder_risk(&crate::config::Config::default().folder, ""), None);
    }

    /// A clips folder that's really a shared one (a link, SUBST or mapped drive, short name or
    /// `..`) is judged by where it really is; a confirm holds for that same folder only.
    #[test]
    fn rules_follow_the_folder_to_where_it_is() {
        let known: Vec<(&str, PathBuf)> = [("Videos", r"C:\Users\v\Videos")].map(|(n, p)| (n, PathBuf::from(p))).into();
        let videos = r"C:\Users\v\Videos";
        // A junction typed as E:\Link whose final form is Videos.
        assert_eq!(rules_off(r"E:\Link", videos, "", &known).as_deref(), Some("your Videos folder"));
        assert_eq!(rules_off(r"E:\Link", r"\\?\C:\USERS\V\VIDEOS", "", &known).as_deref(), Some("your Videos folder"));
        // Confirmed as Videos written another way: holds. Confirmed for another folder: doesn't.
        assert_eq!(rules_off(r"E:\Link", videos, videos, &known), None);
        assert_eq!(rules_off(r"E:\Link", videos, r"E:\Other", &known).as_deref(), Some("your Videos folder"));
        // A typed folder that's shared stays refused, whatever it resolved to.
        assert_eq!(rules_off(videos, r"E:\Clips", "", &known).as_deref(), Some("your Videos folder"));
        assert_eq!(rules_off(r"E:\Clips", r"E:\Clips", "", &known), None);

        // Real folders: a temp folder stands in for Videos, reached with `..`.
        let base = std::env::temp_dir().join(format!("rv-final-{}", std::process::id()));
        let vids = base.join("Vids");
        std::fs::create_dir_all(vids.join("sub")).unwrap();
        let dotted = |p: &Path| format!(r"{}\sub\..", p.display());
        let vids_text = vids.display().to_string();
        assert_eq!(final_path(&dotted(&vids)).map(|p| fold(&p)), final_path(&vids_text).map(|p| fold(&p)));
        // A known folder written another way: `with_final` adds where it really is.
        let known = with_final(&[("Videos", PathBuf::from(dotted(&vids)))]);
        assert_eq!(known.len(), 2);
        assert_eq!(folder_risk_in(&vids_text, "", &known).as_deref(), Some("your Videos folder"));
        let known = with_final(&[("Videos", vids.clone())]);
        assert_eq!(folder_risk_in(&vids_text, "", &known).as_deref(), Some("your Videos folder"));
        assert_eq!(folder_risk_in(&dotted(&vids), "", &known).as_deref(), Some("your Videos folder"));
        assert_eq!(folder_risk_in(&format!(r"{}\.", vids.display()), "", &known).as_deref(), Some("your Videos folder"));
        assert_eq!(folder_risk_in(&base.display().to_string(), "", &known).as_deref(), Some("the folder that holds your Videos folder"));
        assert_eq!(folder_risk_in(&vids.join("sub").display().to_string(), "", &known), None, "a folder of its own inside it is fine");
        // Confirmed as Vids: holds when typed with `..`; a confirm for sub doesn't carry over.
        assert_eq!(folder_risk_in(&dotted(&vids), &vids_text, &known), None);
        assert!(folder_risk_in(&vids_text, &vids.join("sub").display().to_string(), &known).is_some());
        // A folder that isn't there is judged as typed.
        assert_eq!(final_path(&base.join("gone").display().to_string()), None);
        assert_eq!(folder_risk_in(&base.join("gone").display().to_string(), "", &known), None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A marked clip listed with other case is found right away, without a fingerprint; a lost one
    /// from an old folder (outside the roots, never looked at on disk) is found by its fingerprint.
    #[test]
    fn refinds_case_changes_and_lost_clips() {
        let dir = std::env::temp_dir().join("instant-replay-refind-case");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        std::fs::write(&a, b"aaaa").unwrap();
        std::fs::write(&b, (0..100_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>()).unwrap();
        let upper = a.display().to_string().to_uppercase();
        let old = r"Q:\Old clips\renamed.mp4".to_string();
        let marked: std::collections::BTreeSet<String> = [upper.clone(), old.clone()].into();
        let mut prints: Prints = [(old.clone(), fingerprint(&b).unwrap())].into();
        let clips = list(&dir.to_string_lossy(), usize::MAX);
        let scanned: Vec<&Clip> = clips.iter().collect();
        let (moves, _) = refind(&marked, &mut prints, &scanned, &[dir.as_path()], &Default::default());
        assert_eq!(moves, [(PathBuf::from(&upper), a.clone())], "not lost: the old folder isn't looked in");
        let (moves, _) = refind(&marked, &mut prints, &scanned, &[dir.as_path()], &[old.clone()].into());
        assert_eq!(moves, [(PathBuf::from(&upper), a.clone()), (PathBuf::from(&old), b.clone())]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
