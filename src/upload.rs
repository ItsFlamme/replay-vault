//! Share links: uploads a clip to kappa.lol (a free host; no account, 100 MiB max) and keeps the link plus its delete key in uploads.json, so a link can be taken down later.
//! Only ever runs when the user clicks Upload and confirms.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::clips::{Unread, stored_key, tidy};
use crate::kept::Kept;

const API: &str = "https://kappa.lol/api/";
pub const MAX_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Link {
    pub link: String,
    pub key: String,
}

/// One running upload or delete, shared with the window.
#[derive(Default)]
pub struct Job {
    pub sent: AtomicU64,
    pub total: AtomicU64,
    /// `OPEN`, `SENT` or `CANCELLED`, whichever comes first stays.
    fate: AtomicU8,
    /// What to say once it's cancelled; None for one that can't be (deleting a link).
    said: Option<&'static str>,
    /// None while running; Some(Ok(link or "deleted")) / Some(Err(message)) when done.
    pub done: Mutex<Option<Result<String, String>>>,
}

/// Some of the file is still to be sent.
const OPEN: u8 = 0;
/// All of the file was handed over: the host may have it, so only its answer tells, and the link and
/// delete key in that are waited for.
const SENT: u8 = 1;
/// Cancelled before that: the rest is never sent, so the host can't have the file.
const CANCELLED: u8 = 2;

impl Job {
    /// An upload `sent` bytes in, with nothing really sent.
    #[cfg(test)]
    pub fn made_up(sent: u64, total: u64) -> Self {
        Job { sent: sent.into(), total: total.into(), said: Some("Upload cancelled. Nothing was put online."), ..Default::default() }
    }

    fn settle(&self, fate: u8) -> bool {
        self.fate.compare_exchange(OPEN, fate, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    pub fn can_cancel(&self) -> bool {
        self.said.is_some() && self.fate.load(Ordering::SeqCst) == OPEN
    }

    /// Stops it for good, giving what to say. None when it can't be cancelled (any more): then it goes
    /// on and ends as it would have.
    pub fn cancel(&self) -> Option<&'static str> {
        self.said.filter(|_| self.settle(CANCELLED))
    }
}

/// The share links, by clip path (in one form, clips::tidy_keys; the same clip written two ways keeps
/// the first link), and the moves of clips that wait while they were never read (uploads.json held
/// or damaged since the start). Once read, every change is made to the copy in memory, once.
struct Links {
    kept: Kept<BTreeMap<String, Link>>,
    moves: Mutex<Moves>,
    /// Where `moves` go when the app closes before the links could be read. No links or keys in it.
    /// Written `MOVES_DONE` once they were carried out but it couldn't be removed.
    moved: PathBuf,
}

#[derive(Default)]
struct Moves {
    /// The ones in the file, from before this start, are in `list` too.
    read: bool,
    /// (old, new), in the order they happened.
    list: Vec<(PathBuf, PathBuf)>,
}

/// Carried out twice, moves could give a clip another one's link, so a file of them that can't be
/// removed is marked with this time instead, which no file is really written at.
const MOVES_DONE: SystemTime = SystemTime::UNIX_EPOCH;

fn read_links(file: &Path) -> Result<BTreeMap<String, Link>, Unread> {
    Ok(crate::clips::tidy_keys(crate::clips::read_store(file)?, |_, _| {}))
}

/// This PC's share links.
#[cfg(not(test))]
fn shared() -> &'static Links {
    static LINKS: std::sync::LazyLock<Links> = std::sync::LazyLock::new(|| Links::new(crate::config::dir().join("uploads.json"), crate::config::dir().join("uploads-moved.json")));
    &LINKS
}

/// Each test's own, not read yet.
#[cfg(test)]
fn shared() -> &'static Links {
    use crate::testing::own_file;
    thread_local!(static LINKS: &'static Links = Box::leak(Box::new(Links::new(own_file("uploads.json"), own_file("uploads-moved.json")))));
    LINKS.with(|links| *links)
}

impl Links {
    fn new(file: PathBuf, moved: PathBuf) -> Self {
        Links { kept: Kept::new(file, read_links), moves: Mutex::default(), moved }
    }

    /// The links, read from their file if that's still to be done, each under its clip's path now.
    fn load(&self) -> Result<BTreeMap<String, Link>, Unread> {
        // First, so that a close before the links could be read keeps them too. Read without the lock:
        // a held file takes a second, and the window makes its changes meanwhile.
        let read = self.moves.lock().unwrap().read;
        if !read {
            let before = match self.read_moved() {
                Err(e) if !e.is_damaged() => return Err(e),
                read => read.unwrap_or_default(),
            };
            let mut moves = self.moves.lock().unwrap();
            if !moves.read {
                moves.list.splice(0..0, before);
                moves.read = true;
            }
        }
        self.kept.load()?;
        let map = self.change(|map| map.clone()).unwrap_or_default();
        if self.moved.exists() {
            self.save(false);
        }
        Ok(map)
    }

    /// Saves what isn't in the links' file yet, `quick` as for `Kept::save`. With that the moves an
    /// earlier run left are done, whichever save it is that works.
    fn save(&self, quick: bool) -> bool {
        // Asked before the save: only what was carried out by then is in it.
        let carried_out = {
            let moves = self.moves.lock().unwrap();
            moves.read && moves.list.is_empty() && self.kept.get().is_some()
        };
        let saved = self.kept.save(quick);
        if saved && carried_out && self.moved.exists() {
            self.moves_done();
        }
        saved
    }

    /// The moves an earlier run left, but for ones that were carried out (`MOVES_DONE`).
    fn read_moved(&self) -> Result<Vec<(PathBuf, PathBuf)>, Unread> {
        let done = std::fs::metadata(&self.moved).and_then(|m| m.modified()).is_ok_and(|at| at == MOVES_DONE);
        if done { Ok(Vec::new()) } else { crate::clips::read_store(&self.moved) }
    }

    /// The moves in the file are in the links' own file now: they mustn't be carried out again.
    fn moves_done(&self) {
        // Its backup is of earlier ones, and would be read in its place.
        let _ = std::fs::remove_file(self.moved.with_extension("json.bak"));
        if std::fs::remove_file(&self.moved).is_err()
            && self.moved.exists()
            && let Err(e) = crate::kept::set_written(&self.moved, MOVES_DONE)
        {
            crate::log::write(&format!("Couldn't remove {} or mark it as done: {e}", self.moved.display()));
        }
    }

    /// Makes `change` in memory, after the moves that waited. None while the links were never read.
    fn change<R>(&self, change: impl FnOnce(&mut BTreeMap<String, Link>) -> R) -> Option<R> {
        let mut moves = self.moves.lock().unwrap();
        self.kept.change(|map| {
            for (old, new) in moves.list.drain(..) {
                move_link(map, &old, &new);
            }
            change(map)
        })
    }

    /// `renamed` here.
    fn renamed(&self, old: &Path, new: &Path, quick: bool) {
        self.moves.lock().unwrap().list.push((old.to_path_buf(), new.to_path_buf()));
        self.change(|_| ());
        self.save(quick);
    }

    /// The last save, as the app closes.
    fn close(&self) {
        if !self.moves.lock().unwrap().list.is_empty() && self.load().is_err() {
            let moves = self.moves.lock().unwrap();
            // Not over the ones from before, if they couldn't be read either.
            if (moves.read || !self.moved.exists()) && crate::clips::save_json(&self.moved, &moves.list) {
                crate::log::write("The share links couldn't be read before the app closed, so they follow their clips at the next start.");
            }
        }
        // Kept beside a held file, the links are under their new names too.
        if self.kept.close() && self.kept.get().is_some() && self.moved.exists() {
            self.moves_done();
        }
    }
}

/// Clip path -> its share link. Reads them from their file if that's still to be done, which a held
/// one makes slow.
pub fn links() -> Result<BTreeMap<String, Link>, Unread> {
    shared().load()
}

/// Writes `links` to this test's own file, not read yet.
#[cfg(test)]
pub fn write_own(links: &BTreeMap<String, Link>) {
    assert!(crate::clips::save_json(&shared().kept.file, links));
}

/// `links` for the window: None while they were never read.
pub fn links_now() -> Option<BTreeMap<String, Link>> {
    shared().change(|map| map.clone())
}

/// Whether some of the links aren't in their file yet.
pub fn unfiled() -> bool {
    shared().kept.unsaved()
}

/// Saves the links if some aren't in their file yet. Not waiting for a held one: there's a next time.
pub fn save() {
    shared().save(true);
}

/// As the app closes: what isn't saved yet is, or is kept for the next start.
pub fn close() {
    shared().close();
}

/// Keeps a clip's share link after it's renamed. `quick`: in the window, which doesn't wait for a
/// held file.
pub fn renamed(old: &Path, new: &Path, quick: bool) {
    shared().renamed(old, new, quick);
}

/// The link of the clip at `old`, if it has one, goes under `new`. True if it did.
fn move_link(map: &mut BTreeMap<String, Link>, old: &Path, new: &Path) -> bool {
    let Some(l) = stored_key(map.keys(), old).cloned().and_then(|k| map.remove(&k)) else { return false };
    put_link(map, new, l)
}

/// Files `link` under `path`. Another upload's link that's there already (a deleted clip's that had
/// that name, say) goes `aside`: only its delete key can take that upload down. Always true.
fn put_link(map: &mut BTreeMap<String, Link>, path: &Path, link: Link) -> bool {
    let to = tidy(&path.display().to_string());
    if let Some(other) = stored_key(map.keys(), path).cloned().and_then(|k| map.remove(&k))
        && other.key != link.key
    {
        map.insert(aside(map, &to), other);
    }
    map.insert(to, link);
    true
}

/// A name beside `key` for a link whose clip isn't there any more: no clip has it, so General lists
/// it with the share links of deleted clips (`orphans`), to be deleted there.
fn aside(map: &BTreeMap<String, Link>, key: &str) -> String {
    let p = Path::new(key);
    let (stem, ext) = (p.file_stem().unwrap_or_default().to_string_lossy(), p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
    let name = |n: u32| p.with_file_name(if n == 1 { format!("{stem} (earlier link){ext}") } else { format!("{stem} (earlier link {n}){ext}") }).display().to_string();
    (1..).map(name).find(|k| stored_key(map.keys(), Path::new(k)).is_none()).unwrap()
}

/// Whether `key` is a name `aside` made.
fn is_aside(key: &str) -> bool {
    let stem = Path::new(key).file_stem().unwrap_or_default().to_string_lossy();
    let number = stem.rsplit_once(" (earlier link").and_then(|(_, n)| n.strip_suffix(')'));
    number.is_some_and(|n| n.is_empty() || n.strip_prefix(' ').is_some_and(|n| n.parse::<u32>().is_ok()))
}

/// The clips folder changed: files the link under each old key of `moves` under its new key. One
/// that's under the new key already is that file's and stays; the other goes `aside`. False if they
/// were never read, or couldn't be saved.
pub fn refiled(moves: &[(String, String)]) -> bool {
    shared().change(|map| refile(map, moves)).is_some() && shared().save(false)
}

fn refile(map: &mut BTreeMap<String, Link>, moves: &[(String, String)]) {
    for (old, new) in moves {
        let Some(link) = map.remove(old) else { continue };
        let to = if map.contains_key(new) { aside(map, new) } else { new.clone() };
        map.insert(to, link);
    }
}

/// Counts bytes as they're read, for the progress bar, and gives none any more once cancelled. The
/// file's last ones are only given when it wasn't by then.
struct Counted<R> {
    inner: R,
    /// How many bytes in the file ends; the form's end comes after it.
    whole: u64,
    job: Arc<Job>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let sent = self.job.sent.load(Ordering::Relaxed) + n as u64;
        let last = sent >= self.whole;
        let fate = self.job.fate.load(Ordering::SeqCst);
        if fate == CANCELLED || fate == OPEN && last && !self.job.settle(SENT) {
            return Err(std::io::Error::other("cancelled"));
        }
        self.job.sent.store(sent, Ordering::Relaxed);
        Ok(n)
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Plain words for what the host said.
fn refusal(status: u16, body: &str) -> String {
    match status {
        413 => "That file is too big for kappa.lol (100 MB max). Trim it first.".into(),
        429 => "kappa.lol says that's too many uploads. Wait a bit and try again.".into(),
        500.. => "kappa.lol isn't taking uploads right now. Try again later.".into(),
        _ => format!("kappa.lol refused it ({status}): {}", body.chars().take(120).collect::<String>()),
    }
}

/// Starts uploading `path`; `repaint` is called as it goes and when it's done.
pub fn start(path: &Path, repaint: impl Fn() + Send + 'static) -> Arc<Job> {
    let path = path.to_path_buf();
    spawn(repaint, Some("Upload cancelled. Nothing was put online."), move |job| {
        let link = send(&path, job)?;
        // The link itself stays out of the log (the log goes into support zips).
        crate::log::write(&format!("Uploaded {} for a share link.", path.display()));
        Ok(link)
    })
}

/// Runs `work` on a thread of its own; its result (an error in words) goes in the job, then
/// `repaint` is called. `said`: see Job.
fn spawn(repaint: impl Fn() + Send + 'static, said: Option<&'static str>, work: impl FnOnce(&Arc<Job>) -> anyhow::Result<String> + Send + 'static) -> Arc<Job> {
    let job = Arc::new(Job { said, ..Default::default() });
    let j = job.clone();
    std::thread::spawn(move || {
        let result = work(&j).map_err(|e| format!("{e:#}"));
        *j.done.lock().unwrap() = Some(result);
        repaint();
    });
    job
}

/// Posts `path` to `url` as a one-file form under `field`, counting the bytes sent into `job`.
/// Returns the status and the reply.
fn post_file(url: &str, field: &str, path: &Path, job: &Arc<Job>) -> Result<(u16, String), ureq::Error> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp4".into());
    let mime = match ext.as_str() {
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "png" => "image/png",
        "gif" => "image/gif",
        _ => "video/mp4",
    };
    // A generic name: the real one may have a game or a date in it.
    let boundary = format!("replayvault{}", crate::config::random_hex());
    let head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"clip.{ext}\"\r\nContent-Type: {mime}\r\n\r\n");
    let tail = format!("\r\n--{boundary}--\r\n");
    let total = head.len() as u64 + len + tail.len() as u64;
    // Progress counts the form around the file too, so it ends at exactly 100%.
    job.sent.store(0, Ordering::Relaxed);
    job.total.store(total, Ordering::Relaxed);
    let mut body = Counted { inner: head.as_bytes().chain(file).chain(tail.as_bytes()), whole: head.len() as u64 + len, job: job.clone() };
    let mut resp = agent()
        .post(url)
        .header("User-Agent", "replay-vault")
        .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
        .header("Content-Length", total.to_string())
        .send(ureq::SendBody::from_reader(&mut body))?;
    let status = resp.status().as_u16();
    Ok((status, resp.body_mut().read_to_string().unwrap_or_default()))
}

fn send(path: &Path, job: &Arc<Job>) -> anyhow::Result<String> {
    send_to(&format!("{API}upload"), path, job)
}

fn send_to(url: &str, path: &Path, job: &Arc<Job>) -> anyhow::Result<String> {
    let len = std::fs::metadata(path)?.len();
    anyhow::ensure!(len <= MAX_BYTES, "That clip is {} and kappa.lol takes up to 100 MB. Trim it first.", crate::clips::size(len));
    // Nothing else has the link, so it must have somewhere to go.
    shared().links_ready()?;
    let (status, text) = post_file(url, "file", path, job).map_err(|e| anyhow::anyhow!("Upload failed. Check your connection and try again. ({e})"))?;
    anyhow::ensure!(status == 200, "{}", refusal(status, &text));
    let reply: serde_json::Value = serde_json::from_str(&text).map_err(|_| anyhow::anyhow!("{}", refusal(status, &text)))?;
    let (Some(link), Some(key)) = (reply["link"].as_str(), reply["key"].as_str()) else {
        anyhow::bail!("{}", refusal(status, &text));
    };
    anyhow::ensure!(link.starts_with("https://"), "kappa.lol sent back a link that isn't https, so it wasn't kept.");
    shared().keep_link(path, Link { link: link.into(), key: key.into() });
    Ok(link.into())
}

impl Links {
    /// Before an upload: whether its link could be kept, or why not.
    fn links_ready(&self) -> anyhow::Result<()> {
        self.load().map(drop).map_err(|e| anyhow::anyhow!("Nothing was uploaded, as the share link couldn't be saved on this PC: {e}."))
    }

    /// Files the link of the clip at `path`, just uploaded (`links_ready` read the links before).
    fn keep_link(&self, path: &Path, new: Link) {
        self.change(|map| put_link(map, path, new));
        self.save(false);
    }
}

/// What to say about the upload `link` while it couldn't be saved on this PC yet, with the address
/// that deletes it, should that never work. None once it is.
pub fn unsaved(link: &str) -> Option<String> {
    unsaved_in(shared(), link)
}

fn unsaved_in(links: &Links, link: &str) -> Option<String> {
    if !links.kept.unsaved() {
        return None;
    }
    let key = links.kept.get()?.into_values().find(|l| l.link == link)?.key;
    Some(format!("The link couldn't be saved on this PC yet (another program may hold the file). The app keeps trying. If it never shows on the clip, this address deletes the upload: {API}delete?key={key}"))
}

/// Why a link that was shown wasn't deleted: it isn't in the file any more.
const LINK_NOT_FOUND: &str = "Couldn't find the share link on this PC any more, so nothing was deleted. If the link still opens, the upload is still online.";

/// Takes the uploaded copy of `path` off kappa.lol and forgets the link.
pub fn delete(path: &Path, repaint: impl Fn() + Send + 'static) -> Arc<Job> {
    let path = path.to_path_buf();
    spawn(repaint, None, move |_| {
        anyhow::ensure!(delete_link(&path)?, "{LINK_NOT_FOUND}");
        Ok("deleted".into())
    })
}

/// Takes the uploaded copy of `path` off kappa.lol and forgets the link, right here (a network
/// call: only on the user's say, or for a clip auto-cleanup recycled). False if it had none.
pub fn delete_link(path: &Path) -> anyhow::Result<bool> {
    delete_link_in(shared(), path, delete_online)
}

/// `delete_link` in `links`, with the host asked by `online` (given the delete key).
fn delete_link_in(links: &Links, path: &Path, online: impl Fn(&str) -> anyhow::Result<()>) -> anyhow::Result<bool> {
    let map = links.load().map_err(|e| anyhow::anyhow!("Couldn't delete the share link, so it still works: {e}."))?;
    let Some((id, l)) = stored_key(map.keys(), path).and_then(|k| Some((k.clone(), map.get(k)?.clone()))) else { return Ok(false) };
    online(&l.key)?;
    // Found again by its delete key: the clip may have been renamed or archived meanwhile.
    let at = links.change(|map| forget_link(map, &l.key)).flatten();
    links.save(false);
    crate::log::write(&format!("Deleted the share link for {}", at.as_deref().unwrap_or(&id)));
    Ok(true)
}

/// Has kappa.lol delete the upload with this delete key.
fn delete_online(key: &str) -> anyhow::Result<()> {
    let mut resp = agent()
        .get(format!("{API}delete"))
        .query("key", key)
        .header("User-Agent", "replay-vault")
        .call()
        .map_err(|e| anyhow::anyhow!("Couldn't reach kappa.lol. The link still works. ({e})"))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    let ok = serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|v| v["success"] == true);
    // 404: already gone from the host.
    anyhow::ensure!(ok || status == 404, "Couldn't delete it, try again in a bit. The link still works.");
    Ok(())
}

/// Forgets the link with delete key `key` in `map`, wherever it's filed now. The path it was
/// filed under, if it was there.
fn forget_link(map: &mut BTreeMap<String, Link>, key: &str) -> Option<String> {
    let at = map.iter().find(|(_, l)| l.key == key).map(|(k, _)| k.clone())?;
    map.remove(&at);
    Some(at)
}

/// Deletes the share links of the clips in `paths`, one after another, skipping any clip that's
/// there (its link still shows on it) or that can't be told to be gone (`clip_gone`). Done is
/// Ok(how many were deleted), or the last error, or what was kept, with how many went.
pub fn delete_gone(paths: Vec<PathBuf>, repaint: impl Fn() + Send + 'static) -> Arc<Job> {
    spawn(repaint, None, move |_| delete_each(&paths, clip_gone, delete_link))
}

/// Whether the clip at `path` is gone: Some(true) when its file isn't there yet the folder it was
/// in can be read, Some(false) when it's there, None when that folder can't be read (a drive
/// unplugged, a NAS asleep), so there's no telling. A link deleted can't be put back.
fn clip_gone(path: &Path) -> Option<bool> {
    match path.try_exists() {
        Ok(true) => Some(false),
        Ok(false) if path.parent().is_some_and(|d| std::fs::read_dir(d).is_ok()) => Some(true),
        _ => None,
    }
}

/// `delete_gone`'s work: deletes the link of each clip in `paths` that `gone` says is gone with
/// `delete` (true if it had one). The ones `gone` can't judge are kept and said; one that was shown
/// but isn't found any more is an error, not a deletion.
fn delete_each(paths: &[PathBuf], gone: impl Fn(&Path) -> Option<bool>, mut delete: impl FnMut(&Path) -> anyhow::Result<bool>) -> anyhow::Result<String> {
    let (mut deleted, mut kept, mut failed) = (0, 0, None);
    for p in paths {
        match gone(p) {
            Some(true) => match delete(p) {
                Ok(true) => deleted += 1,
                Ok(false) => failed = Some(anyhow::anyhow!(LINK_NOT_FOUND)),
                Err(e) => failed = Some(e),
            },
            Some(false) => {}
            None => kept += 1,
        }
    }
    let kept = match kept {
        0 => String::new(),
        n => format!(" Kept {}: couldn't reach the folder their clips are in, so they may still be there.", crate::count(n, "share link")),
    };
    match failed {
        Some(e) if deleted > 0 => anyhow::bail!("Deleted {deleted} share links; the rest didn't go. {e:#}{kept}"),
        Some(e) => anyhow::bail!("{e:#}{kept}"),
        None if kept.is_empty() => Ok(deleted.to_string()),
        None if deleted == 0 => anyhow::bail!("{}", kept.trim_start()),
        None => anyhow::bail!("Deleted {}.{kept}", crate::count(deleted, "share link")),
    }
}

/// Files the share link `link` (just uploaded) under `path`, where its clip is now: it was
/// filed under where the clip was when the upload began, and the clip may have been renamed or
/// archived meanwhile. In the window: with the file held it's saved later.
pub fn keep_at(link: &str, path: &Path) {
    shared().change(|map| rekey_link(map, link, path));
    save();
}

/// `keep_at` on `map`. True if it moved.
fn rekey_link(map: &mut BTreeMap<String, Link>, link: &str, path: &Path) -> bool {
    let to = tidy(&path.display().to_string());
    let Some(from) = map.iter().find(|(_, l)| l.link == link).map(|(k, _)| k.clone()) else { return false };
    if from == to {
        return false;
    }
    let Some(l) = map.remove(&from) else { return false };
    put_link(map, path, l)
}

/// The keys in `links` whose clip is gone: filed in the clips folder `folder` (or a game folder
/// in it), yet not among `listed`, the clips just read from it. Only where the folder the clip
/// was in was read in full (`read`, see `clips::list_read`): with the clips folder unreachable (a
/// NAS asleep, a drive unplugged) its clips aren't gone. That's also what `delete_gone` asks
/// (`clip_gone`), so a whole game folder deleted isn't judged either. Links filed anywhere else
/// (the archive, an earlier clips folder) aren't judged: that would mean looking at the disk. Only
/// ones put `aside` there are listed too, as no clip has that name.
pub fn orphans<'a>(links: impl Iterator<Item = &'a String>, folder: &str, listed: &[crate::clips::Clip], read: &[PathBuf]) -> Vec<String> {
    if folder.trim().is_empty() || read.is_empty() {
        return Vec::new();
    }
    let links: Vec<(&String, Option<usize>)> = links.map(|k| (k, crate::clips::relative(k, folder).map(|r| r.components().count()))).filter(|(k, deep)| deep.map_or_else(|| is_aside(k), |n| n <= 2)).collect();
    if links.is_empty() {
        return Vec::new();
    }
    let fold = |p: &Path| crate::clips::fold(&p.display().to_string());
    let have: std::collections::HashSet<String> = listed.iter().map(|c| fold(&c.path)).collect();
    let read: std::collections::HashSet<String> = read.iter().map(|d| fold(d)).collect();
    let judged = |k: &String| Path::new(k).parent().is_some_and(|p| read.contains(&fold(p)));
    links.into_iter().filter(|(k, deep)| deep.is_none() || judged(k) && !have.contains(&crate::clips::fold(k))).map(|(k, _)| k.clone()).collect()
}

/// Discord's upload limit for webhooks on servers without boosts.
pub const DISCORD_MAX_BYTES: u64 = 10 << 20;

/// A Discord webhook link: https://discord.com/api/webhooks/<id>/<token> (or discordapp.com,
/// ptb. or canary.).
pub fn is_discord_webhook(url: &str) -> bool {
    let hosts = ["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com", "ptb.discordapp.com", "canary.discordapp.com"];
    let rest = url.trim().strip_prefix("https://").and_then(|r| hosts.iter().find_map(|h| r.strip_prefix(h)?.strip_prefix("/api/webhooks/")));
    let Some((id, token)) = rest.and_then(|r| r.split_once('/')) else { return false };
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Posts `path` to the Discord channel behind `webhook`. Done is Ok("posted").
pub fn post_discord(path: &Path, webhook: &str, repaint: impl Fn() + Send + 'static) -> Arc<Job> {
    let (path, url) = (path.to_path_buf(), webhook.trim().to_string());
    spawn(repaint, Some("Post cancelled. Nothing was sent to Discord."), move |job| {
        let done = send_discord(&url, &path, job)?;
        // The link is a secret, so only the clip goes in the log.
        crate::log::write(&format!("Posted {} to Discord", path.display()));
        Ok(done)
    })
}

fn send_discord(url: &str, path: &Path, job: &Arc<Job>) -> anyhow::Result<String> {
    let len = std::fs::metadata(path)?.len();
    anyhow::ensure!(
        len <= DISCORD_MAX_BYTES,
        "That clip is {} and Discord takes up to 10 MB here. Use Export for sharing > Discord 10 MB, then post the copy.",
        crate::clips::size(len)
    );
    // Not the error itself: it could have the link in it.
    let (status, text) = post_file(url, "files[0]", path, job).map_err(|_| anyhow::anyhow!("Couldn't reach Discord. Check your connection and try again."))?;
    anyhow::ensure!((200..300).contains(&status), "{}", match status {
        401 | 403 | 404 => "Discord doesn't know that webhook (deleted?). Make a new one and paste it on the General page.".to_string(),
        413 => "That file is too big for this Discord server. Use Export for sharing > Discord 10 MB first.".into(),
        429 => "Discord says that's too many posts. Wait a bit and try again.".into(),
        500.. => "Discord isn't taking uploads right now. Try again later.".into(),
        _ => format!("Discord refused it ({status}): {}", text.chars().take(120).collect::<String>()),
    });
    Ok("posted".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// While another program holds the share links' file nothing is lost: uploads that end then keep
    /// their links, each said with the address that deletes it, one of them on a clip moved meanwhile,
    /// and all are in the file with the next save, or after a restart. A temp file.
    #[test]
    fn held_links_are_kept_and_said() {
        let (dir, links) = one_link("held-links");
        let link = |n: &str| Link { link: format!("https://kappa.lol/{n}"), key: format!("key-{n}") };
        let at = |n: &str| PathBuf::from(format!(r"D:\Clips\{n}.mp4"));
        let before = std::fs::read_to_string(&links.kept.file).unwrap();
        let held = hold(&links.kept.file);
        links.renamed(&at("a"), &at("ace"), true);
        links.keep_link(&at("b"), link("b"));
        links.keep_link(&at("c"), link("c"));
        for n in ["b", "c"] {
            let said = unsaved_in(&links, &format!("https://kappa.lol/{n}")).unwrap();
            assert!(said.contains(&format!("delete?key=key-{n}")), "{said}");
        }
        links.renamed(&at("b"), &at("best"), true);
        links.renamed(&at("c"), Path::new(r"E:\Archive\c.mp4"), true);
        let want: BTreeMap<String, Link> = [(r"D:\Clips\ace.mp4".to_string(), link("a")), (r"D:\Clips\best.mp4".to_string(), link("b")), (r"E:\Archive\c.mp4".to_string(), link("c"))].into();
        assert_eq!(links.load().unwrap(), want, "shown on their clips meanwhile");
        links.close();
        drop(held);
        assert_eq!(std::fs::read_to_string(&links.kept.file).unwrap(), before);
        let next = links_of(&dir);
        assert_eq!(next.load().unwrap(), want, "the app closed with the file held");
        for links in [&links, &next] {
            assert!(links.kept.save(false) && unsaved_in(links, "https://kappa.lol/b").is_none());
        }
        assert_eq!(read_links(&links.kept.file).unwrap(), want);
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")).count(), 1, "nothing left beside it");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A link filed where another upload's already is (a deleted clip's that had the name) never
    /// drops that one's delete key: it goes under a name no clip has, listed as a deleted clip's.
    #[test]
    fn a_link_never_drops_anothers_key() {
        let link = |s: &str| Link { link: s.into(), key: s.into() };
        let [a, b] = [r"D:\Clips\a.mp4", r"D:\Clips\b.mp4"];
        let mut map = BTreeMap::from([(a.to_string(), link("a")), (r"d:\clips\B.mp4".to_string(), link("b"))]);
        assert!(move_link(&mut map, Path::new(a), Path::new(b)));
        assert!(put_link(&mut map, Path::new(b), link("c")) && put_link(&mut map, Path::new(b), link("c")));
        let want = [(r"D:\Clips\b (earlier link 2).mp4".to_string(), link("a")), (r"D:\Clips\b (earlier link).mp4".to_string(), link("b")), (b.to_string(), link("c"))];
        assert_eq!(map, BTreeMap::from(want));
        let gone = orphans(map.keys(), r"D:\Clips", &[], &[r"D:\Clips".into()]);
        assert_eq!(gone.len(), 3, "General can delete them");
        // A new clips folder where that clip has a link of its own.
        let mut map = BTreeMap::from([(a.to_string(), link("a")), (r"E:\a.mp4".to_string(), link("e"))]);
        refile(&mut map, &[(a.to_string(), r"E:\a.mp4".to_string())]);
        assert_eq!(map, BTreeMap::from([(r"E:\a.mp4".to_string(), link("e")), (r"E:\a (earlier link).mp4".to_string(), link("a"))]));
    }

    /// The share links in `dir`, as a new start finds them.
    fn links_of(dir: &Path) -> Links {
        Links::new(dir.join("uploads.json"), dir.join("uploads-moved.json"))
    }

    /// Opens `file` so nothing else can.
    fn hold(file: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
    }

    /// Share links in a temp folder with one for D:\\Clips\\a.mp4, its key "key-a".
    fn one_link(what: &str) -> (PathBuf, Links) {
        let dir = std::env::temp_dir().join(format!("instant-replay-{what}-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let links = links_of(&dir);
        links.links_ready().unwrap();
        links.keep_link(Path::new(r"D:\Clips\a.mp4"), Link { link: "https://kappa.lol/a".into(), key: "key-a".into() });
        (dir, links)
    }

    /// A clip renamed before the links could be read, as their file was held since the start: deleting
    /// its link is an error meanwhile, never "deleted", and then finds it under the new name. Nothing
    /// goes online.
    #[test]
    fn a_link_is_deleted_after_a_rename_that_waits() {
        let (dir, _) = one_link("delete-owed");
        let (a, b) = (Path::new(r"D:\Clips\a.mp4"), Path::new(r"D:\Clips\b.mp4"));
        let asked = std::cell::RefCell::new(Vec::new());
        let online = |key: &str| {
            asked.borrow_mut().push(key.to_string());
            Ok(())
        };
        let links = links_of(&dir);
        let held = hold(&links.kept.file);
        links.renamed(a, b, true);
        assert!(links.links_ready().unwrap_err().to_string().contains("Nothing was uploaded"));
        let said = delete_link_in(&links, b, online).unwrap_err().to_string();
        assert!(said.contains("still works") && asked.borrow().is_empty(), "{said}");
        drop(held);
        assert!(delete_link_in(&links, b, online).unwrap(), "found under its new name");
        assert_eq!(*asked.borrow(), ["key-a"]);
        assert!(read_links(&links.kept.file).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Clips renamed while the links can't be read, one to a name another had: each link follows its
    /// own clip, once, also when the app closes before the file is let go. No key is written elsewhere.
    #[test]
    fn a_link_follows_renames_across_a_restart() {
        let (dir, links) = one_link("rename-owed");
        let [a, b, c] = [r"D:\Clips\a.mp4", r"D:\Clips\b.mp4", r"D:\Clips\c.mp4"].map(Path::new);
        links.keep_link(b, Link { link: "https://kappa.lol/b".into(), key: "key-b".into() });
        let links = links_of(&dir);
        let held = hold(&links.kept.file);
        links.renamed(b, c, true);
        links.renamed(a, b, true);
        links.close();
        drop(held);
        assert!(!std::fs::read_to_string(&links.moved).unwrap().contains("key-"));
        let next = links_of(&dir);
        for _ in 0..2 {
            let map = next.load().unwrap();
            assert_eq!(map.iter().map(|(k, l)| (k.as_str(), l.key.as_str())).collect::<Vec<_>>(), [(r"D:\Clips\b.mp4", "key-a"), (r"D:\Clips\c.mp4", "key-b")]);
        }
        assert!(!next.moved.exists() && !next.kept.unsaved());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Clips renamed in two runs in a row, the links' file held all through both: the link still
    /// follows its clip.
    #[test]
    fn a_link_follows_renames_of_two_runs() {
        let (dir, _) = one_link("rename-twice");
        let [a, b, c] = [r"D:\Clips\a.mp4", r"D:\Clips\b.mp4", r"D:\Clips\c.mp4"].map(Path::new);
        let held = hold(&dir.join("uploads.json"));
        for (old, new) in [(a, b), (b, c)] {
            let links = links_of(&dir);
            assert!(links.load().is_err());
            links.renamed(old, new, true);
            links.close();
        }
        drop(held);
        assert_eq!(links_of(&dir).load().unwrap().keys().collect::<Vec<_>>(), [r"D:\Clips\c.mp4"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The file of moves can't be removed after they were carried out: the next start doesn't carry
    /// them out again, which would give a clip another one's link. Held for good, it doesn't keep the
    /// window waiting while it's read.
    #[test]
    fn moves_are_carried_out_once() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, links) = one_link("moves-once");
        let [a, b, c] = [r"D:\Clips\a.mp4", r"D:\Clips\b.mp4", r"D:\Clips\c.mp4"].map(Path::new);
        links.keep_link(b, Link { link: "https://kappa.lol/b".into(), key: "key-b".into() });
        assert!(crate::clips::save_json(&links.moved, &vec![(b.to_path_buf(), c.to_path_buf()), (a.to_path_buf(), b.to_path_buf())]));
        // Anyone may read and write it, not remove it.
        let kept = std::fs::OpenOptions::new().read(true).share_mode(3).open(&links.moved).unwrap();
        for _ in 0..2 {
            let map = links_of(&dir).load().unwrap();
            assert_eq!(map.iter().map(|(k, l)| (k.as_str(), l.key.as_str())).collect::<Vec<_>>(), [(r"D:\Clips\b.mp4", "key-a"), (r"D:\Clips\c.mp4", "key-b")]);
        }
        assert!(links.moved.exists());
        drop(kept);
        let next = links_of(&dir);
        assert!(next.load().is_ok() && !next.moved.exists());
        std::fs::write(&next.moved, "[]").unwrap();
        let held = hold(&next.moved);
        let next = links_of(&dir);
        std::thread::scope(|s| {
            let reading = s.spawn(|| next.load().is_err());
            std::thread::sleep(Duration::from_millis(200));
            let started = std::time::Instant::now();
            next.renamed(a, b, true);
            assert!(started.elapsed() < Duration::from_millis(500), "{:?}", started.elapsed());
            assert!(reading.join().unwrap(), "held");
        });
        drop(held);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The links can be read but not written at first: once a later save has them under their new names,
    /// the moves an earlier run left aren't carried out again at the next start.
    #[test]
    fn moves_are_done_once_a_later_save_has_them() {
        use std::os::windows::fs::OpenOptionsExt;
        let [a, b] = [r"D:\Clips\a.mp4", r"D:\Clips\b.mp4"].map(Path::new);
        let links = shared();
        write_own(&BTreeMap::from([(a.display().to_string(), Link { link: "https://kappa.lol/a".into(), key: "key-a".into() })]));
        assert!(crate::clips::save_json(&links.moved, &vec![(a.to_path_buf(), b.to_path_buf())]));
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&links.kept.file).unwrap();
        assert!(links.load().unwrap().contains_key(r"D:\Clips\b.mp4"));
        save();
        assert!(unfiled() && links.moved.exists(), "still only in the file of moves");
        drop(held);
        save();
        assert!(!unfiled() && !links.moved.exists());
    }

    #[test]
    fn discord_webhook_links() {
        for ok in [
            "https://discord.com/api/webhooks/123456/abc-DEF_789",
            " https://discordapp.com/api/webhooks/1/x ",
            "https://ptb.discord.com/api/webhooks/1/x",
            "https://canary.discord.com/api/webhooks/1/x",
        ] {
            assert!(is_discord_webhook(ok), "{ok}");
        }
        for bad in [
            "",
            "http://discord.com/api/webhooks/1/x",
            "https://discord.com/api/webhooks/1/",
            "https://discord.com/api/webhooks/abc/x",
            "https://discord.com/api/webhooks/1/x/y",
            "https://discord.com.evil.io/api/webhooks/1/x",
            "https://evil.io/discord.com/api/webhooks/1/x",
            "https://discord.com/channels/1/2",
        ] {
            assert!(!is_discord_webhook(bad), "{bad}");
        }
    }

    /// An upload that ends after its clip was renamed or archived files its link where the clip
    /// is now; one already there stays.
    #[test]
    fn a_finished_upload_follows_its_clip() {
        let link = |s: &str| Link { link: s.into(), key: "k".into() };
        let mut map = BTreeMap::from([(r"D:\Clips\a.mp4".to_string(), link("https://kappa.lol/a")), (r"D:\Clips\b.mp4".to_string(), link("https://kappa.lol/b"))]);
        assert!(rekey_link(&mut map, "https://kappa.lol/a", Path::new("E:/Archive/VALORANT/a.mp4")));
        assert_eq!(map.keys().collect::<Vec<_>>(), [r"D:\Clips\b.mp4", r"E:\Archive\VALORANT\a.mp4"]);
        assert!(!rekey_link(&mut map, "https://kappa.lol/b", Path::new(r"D:\Clips\b.mp4")), "already there");
        assert!(!rekey_link(&mut map, "https://kappa.lol/gone", Path::new(r"D:\Clips\c.mp4")));
        assert_eq!(map.len(), 2);
    }

    /// A deleted link is forgotten where it's filed now, even if its clip was renamed while the
    /// host was deleting it; the others stay.
    #[test]
    fn a_deleted_link_is_forgotten_after_a_rename() {
        let link = |s: &str, k: &str| Link { link: s.into(), key: k.into() };
        let mut map = BTreeMap::from([(r"D:\Clips\a.mp4".to_string(), link("https://kappa.lol/a", "ka")), (r"D:\Clips\b.mp4".to_string(), link("https://kappa.lol/b", "kb"))]);
        // Renamed between reading the links and the host's answer.
        assert!(rekey_link(&mut map, "https://kappa.lol/a", Path::new(r"D:\Clips\Ace.mp4")));
        assert_eq!(forget_link(&mut map, "ka").as_deref(), Some(r"D:\Clips\Ace.mp4"));
        assert_eq!(map.keys().collect::<Vec<_>>(), [r"D:\Clips\b.mp4"]);
        assert_eq!(forget_link(&mut map, "ka"), None, "already forgotten");
        assert_eq!(map.len(), 1);
    }

    /// A clip is gone only when its file is missing from a folder that can be read; a missing
    /// folder (a drive unplugged, a NAS asleep) can't tell.
    #[test]
    fn a_clip_is_gone_only_from_a_folder_that_reads() {
        let dir = std::env::temp_dir().join(format!("instant-replay-clip-gone-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("here.mp4"), b"x").unwrap();
        assert_eq!(clip_gone(&dir.join("gone.mp4")), Some(true));
        assert_eq!(clip_gone(&dir.join("here.mp4")), Some(false));
        assert_eq!(clip_gone(&dir.join("missing").join("a.mp4")), None);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(clip_gone(&dir.join("here.mp4")), None, "the whole folder went");
    }

    /// Only links of clips surely gone are deleted; the ones that can't be told are kept and said.
    #[test]
    fn delete_gone_keeps_links_it_cant_judge() {
        let paths: Vec<PathBuf> = ["gone1", "gone2", "here", "unknown"].map(PathBuf::from).into();
        let gone = |p: &Path| match p.to_str().unwrap() {
            "here" => Some(false),
            "unknown" => None,
            _ => Some(true),
        };
        let mut asked = Vec::new();
        let err = delete_each(&paths, gone, |p| {
            asked.push(p.to_path_buf());
            Ok(true)
        })
        .unwrap_err()
        .to_string();
        assert_eq!(asked, [PathBuf::from("gone1"), PathBuf::from("gone2")]);
        assert_eq!(err, "Deleted 2 share links. Kept 1 share link: couldn't reach the folder their clips are in, so they may still be there.");
        let err = delete_each(&paths[2..], gone, |_| unreachable!()).unwrap_err().to_string();
        assert!(err.starts_with("Kept 1 share link:"), "{err}");
        assert_eq!(delete_each(&paths[..3], gone, |_| Ok(true)).unwrap(), "2");
        assert_eq!(delete_each(&paths[..1], gone, |_| Ok(false)).unwrap_err().to_string(), LINK_NOT_FOUND, "nothing found isn't a deletion");
        let err = delete_each(&paths, gone, |_| anyhow::bail!("Couldn't delete it.")).unwrap_err().to_string();
        assert_eq!(err, "Couldn't delete it. Kept 1 share link: couldn't reach the folder their clips are in, so they may still be there.");
    }

    /// Links of clips missing from the clips folder's list are orphans; links filed elsewhere,
    /// deeper than a game folder, or in a folder that wasn't read in full, aren't judged.
    #[test]
    fn orphaned_links() {
        let clip = |p: &str| crate::clips::Clip { path: p.into(), name: String::new(), bytes: 1, modified: std::time::SystemTime::now(), since: std::time::SystemTime::now(), group: None, is_picture: false };
        let listed = [clip(r"D:\Clips\here.mp4"), clip(r"D:\Clips\VALORANT\Ace.mp4")];
        let keys = [
            r"D:\Clips\here.mp4",
            r"d:\clips\valorant\ace.mp4",
            r"D:\Clips\gone.mp4",
            r"D:\Clips\VALORANT\gone.mp4",
            r"D:\Clips\a\b\deep.mp4",
            r"E:\Archive\VALORANT\x.mp4",
            r"D:\Clips2\x.mp4",
        ]
        .map(String::from);
        let read = [PathBuf::from(r"D:\Clips"), PathBuf::from(r"D:\Clips\VALORANT")];
        assert_eq!(orphans(keys.iter(), "D:/Clips/", &listed, &read), [r"D:\Clips\gone.mp4", r"D:\Clips\VALORANT\gone.mp4"]);
        assert!(orphans(keys[5..].iter(), r"D:\Clips", &[], &read).is_empty());
        assert!(orphans(keys.iter(), "", &[], &read).is_empty(), "no clips folder set");
        assert!(orphans(keys.iter(), r"D:\Clips", &[], &[]).is_empty(), "the clips folder couldn't be read");
        assert_eq!(orphans(keys.iter(), r"D:\Clips", &listed, &read[..1]), [r"D:\Clips\gone.mp4"], "VALORANT couldn't be read");
        // Put aside in the archive: no clip has that name.
        let aside = [r"E:\Archive\VALORANT\x (earlier link).mp4", r"E:\Archive\x (earlier link 2).mp4", r"E:\Archive\x (earlier link two).mp4"].map(String::from);
        assert_eq!(orphans(aside.iter(), r"D:\Clips", &listed, &read), aside[..2]);
    }

    /// A one-request server on 127.0.0.1 that answers `status`; hands back what it was sent.
    fn serve(status: &str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/webhooks/1/abc", listener.local_addr().unwrap());
        let status = status.to_string();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let (mut request, mut len) = (Vec::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                request.extend_from_slice(line.as_bytes());
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            request.extend(body);
            reader.get_mut().write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").as_bytes()).unwrap();
            request
        });
        (url, server)
    }

    /// A server on 127.0.0.1 for one upload: calls `after` once it has read `upto` bytes of the body
    /// (all of them for u64::MAX), reads what's left and answers with a link and its key. Hands back
    /// how much of the body it was told to expect and how much came.
    fn serve_upload(upto: u64, after: impl FnOnce() + Send + 'static) -> (String, std::thread::JoinHandle<(u64, u64)>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/upload", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(listener.accept().unwrap().0);
            let (mut line, mut len) = (String::new(), 0u64);
            while line != "\r\n" {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut read = |most: u64| std::io::copy(&mut reader.by_ref().take(most), &mut std::io::sink()).unwrap_or(0);
            let mut came = read(upto.min(len));
            after();
            came += read(len - came);
            let body = r#"{"link":"https://kappa.lol/x","key":"key-x"}"#;
            let _ = reader.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            (len, came)
        });
        (url, server)
    }

    /// An upload cancelled before it starts or midway never gets the whole file to the host and files
    /// no link; the clip stays, and the next try works. Only a server on this PC is asked.
    #[test]
    fn a_cancelled_upload_never_arrives_whole() {
        let clip = std::env::temp_dir().join(format!("instant-replay-cancel-upload-{}.mp4", crate::config::random_hex()));
        std::fs::write(&clip, vec![7u8; 40 << 20]).unwrap();
        for (upto, all_but) in [(0, true), (4 << 20, false)] {
            let job = Arc::new(Job::made_up(0, 0));
            if all_but {
                assert!(job.cancel().is_some());
            }
            let j = job.clone();
            let (url, server) = serve_upload(upto, move || _ = j.cancel());
            assert!(send_to(&url, &clip, &job).is_err());
            let (len, came) = server.join().unwrap();
            assert!(len > 40 << 20 && came < len, "{came} of {len}");
            assert!(!job.can_cancel() && job.cancel().is_none(), "settled");
            assert!(shared().load().unwrap().is_empty());
        }
        assert_eq!(std::fs::metadata(&clip).unwrap().len(), 40 << 20);
        let (url, server) = serve_upload(u64::MAX, || {});
        assert_eq!(send_to(&url, &clip, &Arc::new(Job::made_up(0, 0))).unwrap(), "https://kappa.lol/x");
        server.join().unwrap();
        std::fs::remove_file(&clip).unwrap();
    }

    /// Once the host has all of the file it can't be cancelled any more, and its link and delete key are
    /// kept.
    #[test]
    fn an_upload_sent_whole_keeps_its_link() {
        let clip = std::env::temp_dir().join(format!("instant-replay-late-cancel-{}.mp4", crate::config::random_hex()));
        std::fs::write(&clip, vec![7u8; 100_000]).unwrap();
        let job = Arc::new(Job::made_up(0, 0));
        let j = job.clone();
        let (url, server) = serve_upload(u64::MAX, move || assert!(!j.can_cancel() && j.cancel().is_none()));
        assert_eq!(send_to(&url, &clip, &job).unwrap(), "https://kappa.lol/x");
        let (len, came) = server.join().unwrap();
        assert_eq!((came, job.sent.load(Ordering::Relaxed)), (len, len));
        assert_eq!(shared().load().unwrap().into_values().collect::<Vec<_>>(), [Link { link: "https://kappa.lol/x".into(), key: "key-x".into() }]);
        std::fs::remove_file(&clip).unwrap();
    }

    /// However close together, either the last bytes go or it's cancelled, never both; deleting a link
    /// can't be cancelled.
    #[test]
    fn cancelled_or_sent_never_both() {
        for _ in 0..200 {
            let job = Arc::new(Job::made_up(0, 8));
            let mut body = Counted { inner: &[1u8; 8][..], whole: 8, job: job.clone() };
            let (said, read) = std::thread::scope(|s| {
                let read = s.spawn(move || body.read(&mut [0; 16]).is_ok());
                (job.cancel(), read.join().unwrap())
            });
            assert_ne!(read, said.is_some());
        }
        assert!(!Job::default().can_cancel() && Job::default().cancel().is_none());
    }

    /// Once the file's last bytes go it can't be cancelled, though the form's end is still to be sent: the
    /// host has the whole file.
    #[test]
    fn sent_once_the_file_is() {
        let job = Arc::new(Job::made_up(0, 12));
        let mut body = Counted { inner: (&[1u8; 2][..]).chain(&[2u8; 8][..]).chain(&[3u8; 2][..]), whole: 10, job: job.clone() };
        for (n, can) in [(2, true), (4, true), (4, false), (2, false)] {
            assert_eq!(body.read(&mut [0; 4]).unwrap(), n);
            assert_eq!(job.can_cancel(), can);
        }
        assert!(job.cancel().is_none());
    }

    #[test]
    fn posts_to_a_webhook() {
        let clip = std::env::temp_dir().join("instant-replay-discord-test.mp4");
        let bytes: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&clip, &bytes).unwrap();
        let (url, server) = serve("200 OK");
        let job = Arc::new(Job::default());
        assert_eq!(send_discord(&url, &clip, &job).unwrap(), "posted");
        let request = server.join().unwrap();
        assert!(request.starts_with(b"POST /api/webhooks/1/abc HTTP/1.1\r\n"));
        let has = |needle: &[u8]| request.windows(needle.len()).any(|w| w == needle);
        assert!(has(b"name=\"files[0]\"; filename=\"clip.mp4\""));
        assert!(has(&bytes), "the file goes in whole");
        // Progress: the file plus the form around it, all of it sent and no more.
        let total = job.total.load(Ordering::Relaxed);
        assert!(total > bytes.len() as u64);
        assert_eq!(job.sent.load(Ordering::Relaxed), total);
        // A refusal comes back in plain words.
        let (url, server) = serve("429 Too Many Requests");
        let err = send_discord(&url, &clip, &job).unwrap_err().to_string();
        server.join().unwrap();
        assert!(err.contains("too many posts"), "{err}");
        // Too big: said before anything is sent.
        std::fs::File::options().write(true).open(&clip).unwrap().set_len(DISCORD_MAX_BYTES + 1).unwrap();
        let err = send_discord("http://127.0.0.1:9/never", &clip, &job).unwrap_err().to_string();
        assert!(err.contains("Discord 10 MB"), "{err}");
        let _ = std::fs::remove_file(&clip);
    }
}
