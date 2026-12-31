//! Clip thumbnails kept on disk, so opening the window again doesn't decode every video in view.
//! There's one file per clip, named by a hash of its path. In it: a checksum of the rest, the
//! format's version, the clip's size and changed time (a clip that changed gets a new picture), the
//! width the picture was made for, the clip's length, and the picture as a JPEG. It's only a cache:
//! whatever goes wrong with it, the picture is made from the video again.

use std::io::{Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use sha2::Digest;

use crate::clips::Preview;
use crate::media::Frame;

/// The most the pictures take on disk; past it the ones not used the longest go. A picture is 20 to
/// 80 KB, so this is well over a thousand clips.
const CAP: u64 = 100 << 20;
/// A half-written picture this old was cut short.
const PART_AGE: Duration = Duration::from_secs(3600);
/// A picture not used for this long goes: its clip was likely deleted outside the app.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 3600);
/// How often the folder is gone over for those.
const TIDY: Duration = Duration::from_secs(24 * 3600);
/// Raise it when what's in the file changes, or when the same clip would get another picture (another
/// moment, colours or scaling): the ones kept before are then made again.
const VERSION: u32 = 1;
/// Checksum, version, stamp, width and length, before the JPEG.
const HEADER: usize = 32 + 4 + 16 + 4 + 8;
/// The largest file and the longest side of a picture; ours are far below both.
const MAX_BYTES: u64 = 2 << 20;
const MAX_SIDE: u32 = 4096;
/// How many runs in a row may end during the graphics card's first picture. One can be the app being
/// closed just then.
const CARD_TRIES: u32 = 2;

/// Set by `clear`, and held while a picture is put in place: nothing is kept after it.
static CLEARED: Mutex<bool> = Mutex::new(false);

/// In %LOCALAPPDATA%\replay-vault (or this copy's own data folder): never in the settings folder,
/// which roams.
pub(crate) fn dir() -> PathBuf {
    crate::obs_install::base().join("thumbs")
}

/// A clip's size and changed time. None if it isn't there.
pub type Stamp = [u8; 16];

pub fn stamp(clip: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(clip).ok()?;
    let changed = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos() as u64;
    let mut out = [0; 16];
    out[..8].copy_from_slice(&m.len().to_le_bytes());
    out[8..].copy_from_slice(&changed.to_le_bytes());
    Some(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn file(dir: &Path, clip: &Path) -> PathBuf {
    dir.join(hex(&sha2::Sha256::digest(crate::clips::fold(&clip.display().to_string()))[..16]))
}

/// Removes the picture of `clip`, which was recycled, renamed or archived.
pub fn forget(clip: &Path) {
    let _ = std::fs::remove_file(file(&dir(), clip));
}

/// Removes every picture, and keeps no more: the app is being taken off this PC.
pub fn clear() -> std::io::Result<()> {
    let mut cleared = CLEARED.lock().unwrap_or_else(|e| e.into_inner());
    *cleared = true;
    clear_in(&dir())
}

/// The graphics card's first picture of a run being made, or its first re-encoded copy (`media::gpu`). Its file
/// is there until this is dropped, so one left behind says the app ended meanwhile: the driver crashed it,
/// or hung until it was closed.
pub struct CardTry {
    file: std::fs::File,
    path: PathBuf,
}

impl CardTry {
    /// None if `CARD_TRIES` runs of this version in a row ended during theirs, by its file `name`. An error
    /// while another copy of the app is at its own, or if the file can't be written.
    pub fn begin(dir: &Path, name: &str) -> std::io::Result<Option<Self>> {
        const FILE_SHARE_DELETE: u32 = 4;
        let cleared = CLEARED.lock().unwrap_or_else(|e| e.into_inner());
        if *cleared {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::create_dir_all(dir)?;
        let path = dir.join(name);
        // Held open with no reading or writing by others, so only one copy at a time is past here.
        let mut file = std::fs::File::options().read(true).write(true).create(true).truncate(false).share_mode(FILE_SHARE_DELETE).open(&path)?;
        let mut was = Vec::new();
        (&file).take(100).read_to_end(&mut was)?;
        let version = env!("CARGO_PKG_VERSION");
        let was = String::from_utf8_lossy(&was);
        let ended = was.split_once(' ').filter(|(v, _)| *v == version).map_or(0, |(_, n)| n.parse().unwrap_or(0));
        if ended >= CARD_TRIES {
            return Ok(None);
        }
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(format!("{version} {}", ended + 1).as_bytes())?;
        // On the disk before the driver is used, which can take Windows down with it.
        file.sync_all()?;
        Ok(Some(Self { file, path }))
    }

    /// As if the app ended now.
    #[cfg(test)]
    pub fn cut_short(mut self) {
        self.path = PathBuf::new();
    }
}

impl Drop for CardTry {
    fn drop(&mut self) {
        // While still held, so it can't be another copy's. Emptied in case it can't be removed.
        if !self.path.as_os_str().is_empty() {
            let _ = self.file.set_len(0);
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn clear_in(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The pictures in one folder, for the thread that makes them.
pub struct Thumbs {
    dir: PathBuf,
    cap: u64,
    /// About how much they take (never less), once counted.
    total: Option<u64>,
    /// When the folder was last gone over.
    tidied: Option<Instant>,
    cleared: &'static Mutex<bool>,
}

impl Thumbs {
    pub fn new() -> Self {
        Self { dir: dir(), cap: CAP, total: None, tidied: None, cleared: &CLEARED }
    }

    /// The picture kept of `clip` as it is now, if it's at least `width` wide, scaled down to that.
    pub fn load(&self, clip: &Path, width: usize) -> Option<Preview> {
        let path = file(&self.dir, clip);
        if std::fs::metadata(&path).ok()?.len() > MAX_BYTES {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let (head, jpg) = bytes.split_at_checked(HEADER)?;
        let made_for = u32::from_le_bytes(head[52..56].try_into().ok()?) as usize;
        if head[..32] != sha2::Sha256::digest(&bytes[32..])[..] || head[32..36] != VERSION.to_le_bytes() || head[36..52] != stamp(clip)? || made_for < width {
            return None;
        }
        let mut img = image::ImageReader::with_format(std::io::Cursor::new(jpg), image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
        img.limits(limits);
        let img = img.decode().ok()?.to_rgba8();
        let frame = Frame { width: img.width() as usize, height: img.height() as usize, rgba: img.into_raw() };
        // Just used: the last to go.
        let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
        Some(Preview { frame: Some(frame.at_most(width)), secs: Some(f64::from_le_bytes(head[56..64].try_into().ok()?)), width })
    }

    /// Keeps `p`, made of `clip` when it was as `made_of` says. Not one that failed or shows nothing.
    pub fn store(&mut self, clip: &Path, made_of: Stamp, p: &Preview) {
        let (Some(f), Some(secs)) = (p.frame.as_ref().filter(|f| !blank(f)), p.secs) else { return };
        let rgb: Vec<u8> = f.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut out = vec![0; 32];
        out.extend(VERSION.to_le_bytes());
        out.extend(made_of);
        out.extend((p.width as u32).to_le_bytes());
        out.extend(secs.to_le_bytes());
        let jpg = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
        if image::ImageEncoder::write_image(jpg, &rgb, f.width as u32, f.height as u32, image::ExtendedColorType::Rgb8).is_err() {
            return;
        }
        let sum = sha2::Sha256::digest(&out[32..]);
        out[..32].copy_from_slice(&sum);
        if self.put(clip, made_of, &out).is_err() {
            return;
        }
        match self.total.map(|t| t + out.len() as u64) {
            Some(total) if total <= self.cap => self.total = Some(total),
            _ => self.trim(),
        }
    }

    /// Removes what's no longer wanted, at most once a day.
    pub fn tidy(&mut self) {
        if self.tidied.is_none_or(|t| t.elapsed() > TIDY) {
            self.trim();
        }
    }

    fn trim(&mut self) {
        self.tidied = Some(Instant::now());
        self.total = Some(trim(&self.dir, self.cap));
    }

    /// Written whole, then renamed, so a half-written picture is never read.
    fn put(&self, clip: &Path, made_of: Stamp, bytes: &[u8]) -> std::io::Result<()> {
        let cleared = self.cleared.lock().unwrap_or_else(|e| e.into_inner());
        if *cleared {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)?;
        let to = file(&self.dir, clip);
        let part = to.with_extension(format!("{}.part", crate::config::random_hex()));
        let put = std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &to));
        if put.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        // Recycled, renamed or changed while its picture was being made: `forget` came too early.
        if stamp(clip) != Some(made_of) {
            let _ = std::fs::remove_file(&to);
        }
        put
    }
}

/// Whether every pixel is about the same: a black or broken frame.
pub(crate) fn blank(f: &Frame) -> bool {
    let px = f.rgba.as_chunks::<4>().0;
    px.iter().all(|p| p.iter().zip(&px[0]).all(|(a, b)| a.abs_diff(*b) <= 8))
}

/// Removes half-written pictures left behind, pictures not used for `UNUSED`, and past `cap` bytes
/// the ones not used the longest, down to 9/10 of it. Only files named as ours are. Returns what's left.
fn trim(dir: &Path, cap: u64) -> u64 {
    let Ok(items) = std::fs::read_dir(dir) else { return 0 };
    let mut kept = Vec::new();
    for e in items.flatten() {
        let (name, Ok(m)) = (e.file_name(), e.metadata()) else { continue };
        let name = name.to_string_lossy();
        let (stem, part) = name.split_once('.').map_or((&*name, false), |(stem, rest)| (stem, rest.ends_with(".part")));
        if !m.is_file() || stem.len() != 32 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) || (stem.len() != name.len() && !part) {
            continue;
        }
        let used = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let old = used.elapsed().is_ok_and(|age| age > if part { PART_AGE } else { UNUSED });
        if old && std::fs::remove_file(e.path()).is_ok() {
            continue;
        }
        if !part {
            kept.push((used, m.len(), e.path()));
        }
    }
    let mut total: u64 = kept.iter().map(|k| k.1).sum();
    if total > cap {
        kept.sort();
        for (_, bytes, path) in kept {
            if total <= cap / 10 * 9 {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                total -= bytes;
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test's own with a made-up "clip" in it, and its pictures' folder.
    fn rig(cap: u64) -> (PathBuf, PathBuf, Thumbs) {
        let dir = std::env::temp_dir().join(format!("replay-vault-thumbs-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("a.mp4");
        std::fs::write(&clip, b"a clip").unwrap();
        let thumbs = Thumbs { dir: dir.join("thumbs"), cap, cleared: Box::leak(Box::default()), ..Thumbs::new() };
        (dir, clip, thumbs)
    }

    /// A picture going from black to red, `w` wide.
    fn picture(w: usize) -> Preview {
        let rgba = (0..w * 90).flat_map(|i| [(i % w * 255 / w) as u8, 20, 40, 255]).collect();
        Preview { frame: Some(Frame { width: w, height: 90, rgba }), secs: Some(12.5), width: w }
    }

    fn keep(t: &mut Thumbs, clip: &Path, p: &Preview) {
        t.store(clip, stamp(clip).unwrap(), p);
    }

    fn files(t: &Thumbs) -> usize {
        std::fs::read_dir(&t.dir).map_or(0, |d| d.count())
    }

    /// A picture comes back as it was kept, also narrower than it was made, but not wider. Once the
    /// clip changes it's not used any more, and the new one takes its place.
    #[test]
    fn keeps_a_picture_until_the_clip_changes() {
        let (dir, clip, mut t) = rig(CAP);
        assert!(t.load(&clip, 160).is_none(), "nothing kept yet, and no folder");
        keep(&mut t, &clip, &picture(160));
        let p = t.load(&clip, 160).unwrap();
        let f = p.frame.unwrap();
        assert_eq!((f.width, f.height, p.secs, p.width), (160, 90, Some(12.5), 160));
        let was = picture(160).frame.unwrap();
        assert!(f.rgba.iter().zip(&was.rgba).all(|(a, b)| a.abs_diff(*b) < 12), "the same picture");
        let narrow = t.load(&clip, 80).unwrap();
        let f = narrow.frame.unwrap();
        assert_eq!((f.width, f.height, f.rgba.len(), narrow.width), (80, 45, 80 * 45 * 4, 80));
        assert!(t.load(&clip, 161).is_none(), "asked for wider");
        assert!(t.load(Path::new(&clip.display().to_string().to_uppercase()), 160).is_some(), "the same file");

        std::fs::write(&clip, b"another").unwrap();
        assert!(t.load(&clip, 160).is_none(), "another size");
        keep(&mut t, &clip, &picture(160));
        assert!(t.load(&clip, 160).is_some());
        std::fs::File::options().write(true).open(&clip).unwrap().set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
        assert!(t.load(&clip, 160).is_none(), "another time");
        assert_eq!(files(&t), 1, "one file a clip, and nothing half-written");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Cut short, changed, empty or not one of ours at all: not used, and made again.
    #[test]
    fn damaged_files_are_made_again() {
        let (dir, clip, mut t) = rig(CAP);
        keep(&mut t, &clip, &picture(160));
        let path = file(&t.dir, &clip);
        let good = std::fs::read(&path).unwrap();
        let mut flipped = good.clone();
        flipped[HEADER + 200] ^= 1;
        for bad in [&good[..good.len() - 1], &good[..HEADER], &good[..10], &[], &flipped, b"not a picture".repeat(50).as_slice()] {
            std::fs::write(&path, bad).unwrap();
            assert!(t.load(&clip, 160).is_none(), "{} bytes", bad.len());
        }
        keep(&mut t, &clip, &picture(160));
        assert!(t.load(&clip, 160).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `bytes` as the kept picture of `clip`, with a right checksum.
    fn plant(t: &Thumbs, clip: &Path, mut bytes: Vec<u8>) {
        let sum = sha2::Sha256::digest(&bytes[32..]);
        bytes[..32].copy_from_slice(&sum);
        std::fs::write(file(&t.dir, clip), bytes).unwrap();
    }

    /// Whole and with a right checksum, but of another version, too big a file or too big a picture:
    /// not used.
    #[test]
    fn other_versions_and_huge_files_are_made_again() {
        let (dir, clip, mut t) = rig(CAP);
        keep(&mut t, &clip, &picture(160));
        let good = std::fs::read(file(&t.dir, &clip)).unwrap();
        let mut other = good.clone();
        other[32..36].copy_from_slice(&(VERSION + 1).to_le_bytes());
        plant(&t, &clip, other);
        assert!(t.load(&clip, 160).is_none(), "another version");
        // What's after the end of a JPEG is ignored, so only its size is wrong.
        for (len, ok) in [(MAX_BYTES as usize, true), (MAX_BYTES as usize + 1, false)] {
            let mut big = good.clone();
            big.resize(len, 0);
            plant(&t, &clip, big);
            assert_eq!(t.load(&clip, 160).is_some(), ok, "{len} bytes");
        }
        for (w, ok) in [(MAX_SIDE, true), (MAX_SIDE + 1, false)] {
            let mut wide = good[..HEADER].to_vec();
            image::codecs::jpeg::JpegEncoder::new(&mut wide).encode(&vec![9; w as usize * 3], w, 1, image::ExtendedColorType::Rgb8).unwrap();
            plant(&t, &clip, wide);
            assert_eq!(t.load(&clip, 160).is_some(), ok, "{w} wide");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A picture not used for 30 days goes, looked for once a day; using it starts the days again.
    #[test]
    fn unused_pictures_go() {
        let (dir, clip, mut t) = rig(CAP);
        let (used, young) = (dir.join("used.mp4"), dir.join("young.mp4"));
        for (c, days) in [(&clip, 31), (&used, 31), (&young, 29)] {
            std::fs::write(c, b"a clip").unwrap();
            keep(&mut t, c, &picture(160));
            let ago = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
            std::fs::File::options().write(true).open(file(&t.dir, c)).unwrap().set_modified(ago).unwrap();
        }
        assert!(t.load(&used, 160).is_some());
        t.tidy();
        assert_eq!(files(&t), 3, "gone over today already");
        t.tidied = None;
        t.tidy();
        assert!(!file(&t.dir, &clip).exists() && file(&t.dir, &used).exists() && file(&t.dir, &young).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Once cleared, a picture that was still being made isn't kept.
    #[test]
    fn nothing_is_kept_once_cleared() {
        let (dir, clip, mut t) = rig(CAP);
        keep(&mut t, &clip, &picture(160));
        *t.cleared.lock().unwrap() = true;
        clear_in(&t.dir).unwrap();
        keep(&mut t, &clip, &picture(160));
        assert!(!t.dir.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The app ending once during the card's first picture is let go, twice in a row isn't, until the
    /// next version. One that ends well starts the count again, and two copies don't count each other.
    #[test]
    fn a_card_that_ends_the_app_twice_is_left_alone() {
        let (dir, _, t) = rig(CAP);
        let begin = || CardTry::begin(&t.dir, "card.try");
        begin().unwrap().unwrap().cut_short();
        let held = begin().unwrap().unwrap();
        assert!(begin().is_err(), "another copy is at it");
        drop(held);
        assert_eq!(files(&t), 0);
        for _ in 0..CARD_TRIES {
            begin().unwrap().unwrap().cut_short();
        }
        assert!(begin().unwrap().is_none() && begin().unwrap().is_none());
        trim(&t.dir, 0);
        assert!(begin().unwrap().is_none(), "not taken for a picture");
        std::fs::write(t.dir.join("card.try"), format!("0.0.1 {CARD_TRIES}")).unwrap();
        let held = begin().unwrap();
        assert!(held.is_some(), "another version");
        clear_in(&t.dir).unwrap();
        drop(held);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Failed and blank pictures aren't kept, nor one of a clip that changed or went meanwhile.
    #[test]
    fn keeps_only_good_pictures() {
        let (dir, clip, mut t) = rig(CAP);
        keep(&mut t, &clip, &Preview { frame: None, secs: Some(1.0), width: 160 });
        keep(&mut t, &clip, &Preview { secs: None, ..picture(160) });
        let black = Frame { width: 160, height: 90, rgba: [3, 0, 2, 255].repeat(160 * 90) };
        keep(&mut t, &clip, &Preview { frame: Some(black), ..picture(160) });
        let before = stamp(&clip).unwrap();
        std::fs::write(&clip, b"changed meanwhile").unwrap();
        t.store(&clip, before, &picture(160));
        std::fs::remove_file(&clip).unwrap();
        t.store(&clip, before, &picture(160));
        assert_eq!(files(&t), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder that can't be made or written to is quietly done without.
    #[test]
    fn does_without_a_folder() {
        let (dir, clip, mut t) = rig(CAP);
        std::fs::write(&t.dir, b"a file where the folder goes").unwrap();
        keep(&mut t, &clip, &picture(160));
        assert!(t.load(&clip, 160).is_none());
        // The clip's file taken by a folder: nothing half-written stays either.
        std::fs::remove_file(&t.dir).unwrap();
        std::fs::create_dir_all(file(&t.dir, &clip).join("x")).unwrap();
        keep(&mut t, &clip, &picture(160));
        assert!(t.load(&clip, 160).is_none());
        assert_eq!(files(&t), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Past the cap the pictures not used the longest go, a half-written one left behind goes, and
    /// files that aren't ours stay.
    #[test]
    fn stays_under_its_cap() {
        let (dir, clip, mut t) = rig(CAP);
        keep(&mut t, &clip, &picture(160));
        let one = std::fs::metadata(file(&t.dir, &clip)).unwrap().len();
        let clips: Vec<PathBuf> = (0..10).map(|i| dir.join(format!("{i}.mp4"))).collect();
        let ago = |s: u64| SystemTime::now() - Duration::from_secs(s);
        let age = |p: &Path, s: u64| std::fs::File::options().write(true).open(p).unwrap().set_modified(ago(s)).unwrap();
        for (i, c) in clips.iter().enumerate() {
            std::fs::write(c, b"a clip").unwrap();
            keep(&mut t, c, &picture(160));
            age(&file(&t.dir, c), 1000 - i as u64);
        }
        std::fs::write(t.dir.join("notes.txt"), vec![0; 4096]).unwrap();
        let (old, young) = (t.dir.join(format!("{}.x.part", "a".repeat(32))), t.dir.join(format!("{}.x.part", "b".repeat(32))));
        std::fs::write(&old, b"cut short").unwrap();
        std::fs::write(&young, b"being written").unwrap();
        age(&old, 2 * 3600);
        // The oldest, but looked at just now.
        assert!(t.load(&clips[0], 160).is_some());
        let mut t = Thumbs { cap: one * 8, total: None, ..t };
        keep(&mut t, &clip, &picture(160));
        let there: Vec<bool> = clips.iter().map(|c| file(&t.dir, c).exists()).collect();
        assert_eq!(there, [true, false, false, false, false, true, true, true, true, true], "the last used stay");
        assert!(file(&t.dir, &clip).exists() && t.total.unwrap() <= one * 8);
        assert!(!old.exists() && young.exists() && t.dir.join("notes.txt").exists());
        // It counts on from there: the next ones over the cap go too.
        for c in &clips[1..5] {
            keep(&mut t, c, &picture(160));
        }
        assert!(t.total.unwrap() <= one * 8 && trim(&t.dir, u64::MAX) <= one * 8);
        clear_in(&t.dir).unwrap();
        assert!(!t.dir.exists());
        clear_in(&t.dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// However a clip goes (recycled, renamed, archived; in the window or on the threads that
    /// clean up), `clips::moved` hears of it, and its picture goes.
    #[test]
    fn goes_with_its_clip() {
        let (dir, clip, _) = rig(CAP);
        let mut t = Thumbs::new();
        assert!(t.dir.starts_with(std::env::temp_dir()) && !t.dir.starts_with(crate::config::dir()));
        for new in [None, Some(dir.join("b.mp4"))] {
            keep(&mut t, &clip, &picture(160));
            assert!(t.load(&clip, 160).is_some());
            crate::clips::moved(&clip, new.as_deref(), new.is_some(), true);
            assert!(!file(&t.dir, &clip).exists());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Remove from this PC and the uninstaller take the pictures along, and the support zip never
    /// has them.
    #[test]
    fn removed_with_the_app() {
        let main = include_str!("main.rs");
        let remove = main.split("fn remove_everything(").nth(1).unwrap().split("process::exit").next().unwrap();
        // Before the install folder's turn, which goes only if it's empty by then.
        assert!(remove.find("thumbs::clear()").unwrap() < remove.find("recycle_install_root()").unwrap());
        let setup = include_str!("../installer/replay-vault.iss");
        let gone = setup.split("[UninstallDelete]").nth(1).unwrap().split("[Code]").next().unwrap();
        for root in ["replay-vault", "obs-instant-replay"] {
            assert!(gone.contains(&format!("Type: filesandordirs; Name: \"{{localappdata}}\\{root}\\thumbs\"")), "{root}");
        }
        let zip = include_str!("pages/help.rs").split("fn support_zip(").nth(1).unwrap().split("support::write(").next().unwrap();
        assert!(!zip.contains("thumbs") && !zip.contains("read_dir"));
    }
}
