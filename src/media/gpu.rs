//! Re-encoded copies that stay on the graphics card: it decodes a frame, crops and scales it (its video
//! processor) and encodes it, with no trip through main memory. Drivers differ, so every copy made this
//! way is checked against the clip, and whatever goes wrong with one, it's made the way without.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_RATIONAL};

use super::*;

/// Frames that can be with the encoder at once.
const POOL: u32 = 16;
/// The encoder giving none of those back for this long, with the PC awake, is stuck.
const STUCK: Duration = Duration::from_secs(10);
/// How much of the progress is making the copy; the rest is checking it.
const MAKING: f32 = 0.97;
/// Once this many frames went through, the driver isn't one that crashes on the first.
const SAFE_FRAMES: u32 = 120;
/// How far a copy's brightness and colours may be off the clip's, on average. Good ones are off by
/// 1 to 5; a green, slanted or torn picture by far more.
const FAR_OFF: [f64; 2] = [16.0, 12.0];

/// How far past the last frame checked the next one is at most, where the clip has no keyframe in between.
const FURTHER: i64 = 2 * SEC as i64;
/// A clip's picture with less between its darkest and lightest than this can be blank in a good copy.
const FAINT: u8 = 24;

/// The app's own.
pub(super) static COPIES: LazyLock<Copies> = LazyLock::new(|| Copies::new(crate::thumbs::dir()));

/// Marks an error as not the card's: the video isn't one for it, or another copy of the app is just trying it.
#[derive(Debug)]
struct NotForCard;

impl std::fmt::Display for NotForCard {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("not for this one")
    }
}

/// Makes copies on the graphics card for as long as it does them well: after a `CardFault`, or `CARD_MISSES`
/// clips it got wrong, the rest are made without it.
pub(super) struct Copies {
    off: AtomicBool,
    /// It made a good one in this run.
    proven: AtomicBool,
    /// Clips it couldn't copy that could be copied without it: they aren't tried on it again.
    missed: Mutex<Vec<PathBuf>>,
    /// Where `thumbs::CardTry` is written.
    dir: PathBuf,
}

impl Copies {
    pub fn new(dir: PathBuf) -> Self {
        Self { off: AtomicBool::new(false), proven: AtomicBool::new(false), missed: Mutex::new(Vec::new()), dir }
    }

    /// `start`..`end` of `src` at `dst`, re-encoded as `e` says, with the sound mixed by `gains`. Not on the
    /// card while a game is open: one that fills the card would stutter for as long as the copy takes.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(&self, src: &Path, dst: &Path, start: f64, end: f64, gains: &[f32], e: Encode, progress: &dyn Fn(f32), stop: &dyn Fn() -> bool) -> anyhow::Result<()> {
        self.encode_on(!crate::autopause::game_open(), src, dst, start, end, gains, e, progress, stop)
    }

    /// `encode`, not on the card unless `card`.
    #[allow(clippy::too_many_arguments)]
    fn encode_on(&self, card: bool, src: &Path, dst: &Path, start: f64, end: f64, gains: &[f32], e: Encode, progress: &dyn Fn(f32), stop: &dyn Fn() -> bool) -> anyhow::Result<()> {
        let on_card = |progress: &dyn Fn(f32)| {
            let size = card_size(&unsafe { reader(src, false)?.GetNativeMediaType(FIRST_VIDEO, 0)? }).context(NotForCard)?;
            let gpu = Gpu::new(size)?;
            let made = remix(src, dst, start, end, gains, Some(&e), Some(&gpu), progress, stop).and_then(|made| check(src, dst, (start, end), &e, &made, stop));
            // Lost (a driver update or crash), wherever it showed.
            made.map_err(|e| if gpu.lost() { e.context(CardFault) } else { e })
        };
        let without = |progress: &dyn Fn(f32)| gpu_else_cpu(dst, e, stop, |e| remix(src, dst, start, end, gains, Some(e), None, progress, stop).map(drop));
        if card { self.make(src, dst, progress, stop, on_card, without) } else { without(progress) }
    }

    /// Makes `dst` from `src` with `on_card`, or if that fails with `without`, whose progress goes on from there.
    #[allow(clippy::too_many_arguments)]
    fn make(&self, src: &Path, dst: &Path, progress: &dyn Fn(f32), stop: &dyn Fn() -> bool, on_card: impl FnOnce(&dyn Fn(f32)) -> anyhow::Result<()>, without: impl FnOnce(&dyn Fn(f32)) -> anyhow::Result<()>) -> anyhow::Result<()> {
        let missed = || self.missed.lock().unwrap_or_else(|e| e.into_inner());
        if self.off.load(Relaxed) || missed().iter().any(|m| m == src) {
            return without(progress);
        }
        let got = Cell::new(0.0f32);
        let tried = self.first_try().and_then(|trying| {
            let (trying, frames) = (Cell::new(trying), Cell::new(0));
            on_card(&|f| {
                frames.set(frames.get() + 1);
                if frames.get() == SAFE_FRAMES {
                    trying.take();
                }
                got.set(got.get().max(f.min(1.0) * MAKING));
                progress(got.get());
            })
        });
        let Err(err) = tried else {
            self.proven.store(true, Relaxed);
            progress(1.0);
            return Ok(());
        };
        let _ = std::fs::remove_file(dst);
        // Before trying without, which can fail too: the next one shouldn't wait for a stuck encoder again.
        let fault = err.is::<CardFault>();
        if fault {
            self.off.store(true, Relaxed);
        }
        if stop() {
            return Err(err);
        }
        if !cfg!(test) {
            crate::log::write(&format!("This copy is made without keeping it on the graphics card: {err:#}"));
        }
        without(&|f| progress(got.get() + (1.0 - got.get()) * f))?;
        // It could be made, so it was the card, or the card with this clip.
        if !fault && !err.is::<NotForCard>() {
            let mut missed = missed();
            // Two copies of one clip at once can both fail.
            if !missed.iter().any(|m| m == src) {
                missed.push(src.to_path_buf());
            }
            if missed.len() >= CARD_MISSES as usize {
                self.off.store(true, Relaxed);
            }
        }
        Ok(())
    }

    /// Held during the run's first copy: a crash or hang is the card's.
    fn first_try(&self) -> anyhow::Result<Option<crate::thumbs::CardTry>> {
        if self.proven.load(Relaxed) {
            return Ok(None);
        }
        let tried = crate::thumbs::CardTry::begin(&self.dir, "copy.try").context(NotForCard)?;
        Ok(Some(tried.ok_or_else(|| anyhow::anyhow!("the app ended twice in a row while first using it, so it's left alone until the next version").context(CardFault))?))
    }
}

/// The graphics card, for one copy of a clip of `size`.
pub(super) struct Gpu {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    manager: IMFDXGIDeviceManager,
    size: (usize, usize),
}

impl Gpu {
    fn new(size: (usize, usize)) -> anyhow::Result<Gpu> {
        init()?;
        let (device, manager) = video_device()?;
        Ok(Gpu { context: unsafe { device.GetImmediateContext()? }.cast()?, device: device.cast()?, manager, size })
    }

    fn lost(&self) -> bool {
        self.device.cast::<ID3D11Device>().is_ok_and(|d| unsafe { d.GetDeviceRemovedReason() }.is_err())
    }

    pub fn reader(&self, path: &Path) -> anyhow::Result<IMFSourceReader> {
        card_reader(path, &self.manager)
    }

    pub fn writer(&self, dst: &Path) -> anyhow::Result<Writer> {
        unsafe { sink_writer(dst, true, Some(&self.manager)) }
    }

    /// Has `r` decode `stream` for a Scaler.
    pub fn decode(&self, r: &IMFSourceReader, stream: u32) -> anyhow::Result<()> {
        unsafe { decode_to_nv12(r, stream) }.context(NotForCard)
    }

    /// For frames of type `t`, as they come from the decoder, encoded as `e` says.
    pub fn scaler(&self, t: &IMFMediaType, e: &Encode) -> anyhow::Result<Scaler<'_>> {
        // The decoder can know more than the file said.
        plain_colour(t).and_then(|()| uncropped(t, self.size)).context(NotForCard)?;
        let ([x, y, w, h], c) = (e.crop, &self.context);
        unsafe {
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: x + w,
                InputHeight: y + h,
                OutputFrameRate: rate,
                OutputWidth: e.width,
                OutputHeight: e.height,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let ways = self.device.CreateVideoProcessorEnumerator(&desc)?;
            let processor = self.device.CreateVideoProcessor(&ways, 0)?;
            let rect = |x: u32, y: u32, w: u32, h: u32| RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 };
            c.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect(x, y, w, h)));
            c.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&rect(0, 0, e.width, e.height)));
            // The same in as out (BT.709, 16 to 235), whatever the clip's are: the values go across as they
            // are, as in frame_pixels. And none of the driver's own "improvements".
            let colour = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 2 | 1 << 4 };
            c.VideoProcessorSetStreamColorSpace(&processor, 0, &colour);
            c.VideoProcessorSetOutputColorSpace(&processor, &colour);
            c.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);

            let mut raw = std::ptr::null_mut();
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut raw)?;
            let pool = IMFVideoSampleAllocatorEx::from_raw(raw);
            pool.SetDirectXManager(&self.manager)?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.ok_or_else(|| anyhow::anyhow!("no attributes"))?;
            attrs.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_VIDEO_ENCODER.0) as u32)?;
            pool.InitializeSampleAllocatorEx(2, POOL, &attrs, &video_type(e, false)?)?;
            Ok(Scaler { gpu: self, ways, processor, pool, needs: (x + w, y + h), long: (SEC / e.fps) as i64 })
        }
    }
}

/// Crops and scales decoded frames for the encoder.
pub(super) struct Scaler<'a> {
    gpu: &'a Gpu,
    ways: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    pool: IMFVideoSampleAllocatorEx,
    /// The least size of a frame that has the whole crop.
    needs: (u32, u32),
    /// How long a frame shows, in 100 ns units.
    long: i64,
}

impl Scaler<'_> {
    /// The frame in `s` as a new sample at `time`.
    pub fn sample(&self, s: &IMFSample, time: i64, stop: &dyn Fn() -> bool) -> anyhow::Result<IMFSample> {
        unsafe {
            // One the card can't decode comes in main memory.
            let (from, layer) = texture(s).context(NotForCard)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            from.GetDesc(&mut desc);
            anyhow::ensure!(desc.Format == DXGI_FORMAT_NV12, "the decoder gave another kind of frame");
            anyhow::ensure!(desc.Width >= self.needs.0 && desc.Height >= self.needs.1, "the video frames are smaller than the clip says");
            let mut waited = Duration::ZERO;
            let out = loop {
                let round = Instant::now();
                // Waits up to a second itself.
                match self.pool.AllocateSample() {
                    // Every one is with the encoder: wait for it to give one back.
                    Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => {
                        anyhow::ensure!(!stop(), "stopped");
                        if waited >= STUCK {
                            return Err(anyhow::anyhow!("the encoder is stuck").context(CardFault));
                        }
                        std::thread::sleep(Duration::from_micros(200));
                        waited += awake(round.elapsed());
                    }
                    r => break r?,
                }
            };
            let (to, to_layer) = texture(&out)?;
            let mut view = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            view.Anonymous.Texture2D.ArraySlice = layer;
            let mut input = None;
            self.gpu.device.CreateVideoProcessorInputView(&from, &self.ways, &view, Some(&mut input))?;
            anyhow::ensure!(to_layer == 0, "the encoder's frames share a texture");
            let view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
            let mut output = None;
            self.gpu.device.CreateVideoProcessorOutputView(&to, &self.ways, &view, Some(&mut output))?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: std::mem::ManuallyDrop::new(input), ..Default::default() };
            let done = self.gpu.context.VideoProcessorBlt(&self.processor, output.as_ref(), 0, std::slice::from_ref(&stream));
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            done?;
            out.SetSampleTime(time)?;
            out.SetSampleDuration(self.long)?;
            let buf = out.GetBufferByIndex(0)?;
            buf.SetCurrentLength(buf.GetMaxLength()?)?;
            Ok(out)
        }
    }
}

/// How much of a wait of about a second at most that took `took` counts: the clock goes on while the PC sleeps.
fn awake(took: Duration) -> Duration {
    took.min(Duration::from_secs(2))
}

/// The texture a sample's frame is in, and which of its layers.
fn texture(s: &IMFSample) -> anyhow::Result<(ID3D11Texture2D, u32)> {
    unsafe {
        let buf: IMFDXGIBuffer = s.GetBufferByIndex(0)?.cast()?;
        let mut raw = std::ptr::null_mut();
        buf.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
        Ok((ID3D11Texture2D::from_raw(raw), buf.GetSubresourceIndex()?))
    }
}

/// An error unless `dst` is `start`..`end` of `src` encoded as `e` says: all its frames, as long, and
/// the same picture in three places. Decoded without the card, which could get it wrong the same way twice.
fn check(src: &Path, dst: &Path, (start, end): (f64, f64), e: &Encode, made: &Made, stop: &dyn Fn() -> bool) -> anyhow::Result<()> {
    let (count, last) = frames_from(dst, 0.0, i64::MAX, stop)?;
    anyhow::ensure!(count == made.kept, "it has {count} frames, not {}", made.kept);
    let near = |a: i64, b: i64| (a - b).abs() < (SEC / 10.0) as i64;
    anyhow::ensure!(near(last, made.last_kept - made.base), "its last frame is at {:.2} s", last as f64 / SEC);
    // The clip's frames as they're stored, which is quick: it was read a moment ago. A few can be ones that
    // need a frame from before the start.
    let (stored, last) = frames_from(src, start, (end * SEC) as i64, stop)?;
    anyhow::ensure!(near(last, made.last), "the clip was only read to {:.2} s", made.last as f64 / SEC);
    anyhow::ensure!(made.seen.abs_diff(stored) <= 5 + stored / 50, "{} frames were read, not {stored}", made.seen);
    let mut checked = i64::MIN;
    for part in [0.15, 0.5, 0.85] {
        checked = same_picture(src, dst, made.first + ((made.last - made.first) as f64 * part) as i64, checked, e, made, stop)?;
    }
    Ok(())
}

/// The time of the keyframe of `path` before `start` seconds, as stored: the first frame the card's decoder gives
/// after a seek can come with an earlier time.
pub(super) fn keyframe(path: &Path, start: f64) -> anyhow::Result<i64> {
    let r = reader(path, false)?;
    let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
    unsafe {
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(FIRST_VIDEO, true)?;
        seek(&r, start)?;
        r.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
    }
    anyhow::ensure!(sample.is_some(), "nothing in that range");
    Ok(ts)
}

/// The number of video frames of `path` from the keyframe before `start` seconds to `end`, and the time of the last.
fn frames_from(path: &Path, start: f64, end: i64, stop: &dyn Fn() -> bool) -> anyhow::Result<(u32, i64)> {
    let r = reader(path, false)?;
    let (mut count, mut last) = (0, 0);
    unsafe {
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(FIRST_VIDEO, true)?;
        seek(&r, start)?;
        loop {
            anyhow::ensure!(!stop(), "stopped");
            let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
            r.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            if sample.is_some() && ts <= end {
                (count, last) = (count + 1, last.max(ts));
            }
            // Stored in decoding order, so a few before `end` can come after it.
            if flags & END_OF_STREAM != 0 || ts > end.saturating_add(SEC as i64) {
                return Ok((count, last));
            }
        }
    }
}

/// An error unless the copy shows what the clip does at its keyframe at or before `at`; gives that frame's
/// time. If that's no later than `checked`, a frame nearer to `at` is used, at most `FURTHER` on: the ones on the
/// way have to be decoded.
fn same_picture(src: &Path, dst: &Path, at: i64, checked: i64, e: &Encode, made: &Made, stop: &dyn Fn() -> bool) -> anyhow::Result<i64> {
    let open = |r: IMFSourceReader, at: i64| unsafe {
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(FIRST_VIDEO, true)?;
        decode_to_nv12(&r, FIRST_VIDEO)?;
        seek(&r, at as f64 / SEC)?;
        anyhow::Ok(r)
    };
    let next = |r: &IMFSourceReader, e: &Encode, from: i64| unsafe {
        loop {
            anyhow::ensure!(!stop(), "stopped");
            let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
            r.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            if let Some(s) = sample.filter(|_| ts >= from) {
                return anyhow::Ok(Some((ts, frame_pixels(r, FIRST_VIDEO, &s, e)?)));
            }
            if flags & END_OF_STREAM != 0 {
                return Ok(None);
            }
        }
    };
    // Past the first, a quick_reader's frames can come with another one's time, so it's only for that one.
    let mut found = next(&open(quick_reader(src)?, at)?, e, i64::MIN)?;
    if found.as_ref().is_some_and(|(time, _)| *time <= checked) {
        found = next(&open(reader(src, false)?, at)?, e, at.min(checked + FURTHER))?;
    }
    let Some((found_at, clip)) = found else { anyhow::bail!("the clip has no frame there") };
    // The copy may have dropped that very one, so the nearest counts.
    let (time, near) = (found_at.max(made.first) - made.base, (1.5 * SEC / e.fps) as i64);
    let (copy, whole) = (open(reader(dst, false)?, time)?, Encode { crop: [0, 0, e.width, e.height], ..*e });
    let mut off = [f64::MAX; 2];
    while let Some((t, px)) = next(&copy, &whole, time - near)? {
        let now = differ(&clip, &px, (e.width * e.height) as usize);
        if now[0] < off[0] {
            off = now;
        }
        if t >= time + near {
            break;
        }
    }
    anyhow::ensure!(off[0] < FAR_OFF[0] && off[1] < FAR_OFF[1], "its picture at {:.2} s isn't the clip's (off by {:.0} and {:.0})", time as f64 / SEC, off[0], off[1]);
    Ok(found_at)
}

/// How far two NV12 pictures of `luma` pixels are apart on average, in brightness and in colour. All the way
/// when `copy` is blank and `clip` clearly isn't, which in a dark scene isn't far.
fn differ(clip: &[u8], copy: &[u8], luma: usize) -> [f64; 2] {
    let blank = copy[..luma].iter().all(|v| v.abs_diff(copy[0]) <= 8);
    let (dark, light) = clip[..luma].iter().fold((255, 0), |(d, l), &v| (v.min(d), v.max(l)));
    if blank && light.saturating_sub(dark) >= FAINT {
        return [255.0; 2];
    }
    let mean = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() as f64 / a.len().max(1) as f64;
    [mean(&clip[..luma], &copy[..luma]), mean(&clip[luma..], &copy[luma..])]
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{differ as frames_differ, frame_times, hd_clip, synth_clip, synth_scene, synth_sounds};
    use super::*;

    const GO: &dyn Fn() -> bool = &|| false;

    /// A folder for a test's files, gone after it, also when it fails.
    struct Dir(PathBuf);

    impl std::ops::Deref for Dir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A folder, and a Copies of its own.
    fn rig() -> (Dir, Copies) {
        let dir = Dir(std::env::temp_dir().join(format!("rv-gpu-{}", crate::config::random_hex())));
        std::fs::create_dir_all(&*dir).unwrap();
        let copies = Copies::new(dir.join("try"));
        (dir, copies)
    }

    /// Copies::encode, whatever game is open on this PC.
    fn encode(copies: &Copies, src: &Path, dst: &Path, (start, end): (f64, f64), e: Encode) {
        copies.encode_on(true, src, dst, start, end, &[1.0], e, &|_| {}, GO).unwrap();
    }

    /// Whether there's a graphics card to test on; says so if not. Windows' software device, as on a build
    /// server, isn't one: it can be made, but has no video parts or gives decoded frames in main memory.
    pub fn card(test: &str) -> bool {
        static THERE: LazyLock<Result<(), String>> = LazyLock::new(|| {
            let (dir, _) = rig();
            let src = dir.join("clip.mp4");
            synth_scene(&src, (1920, 1080), 1, 10, false, &|_, x, _| (40 + (x / 16) as u8, 128));
            let decoded = Gpu::new((1920, 1080)).and_then(|gpu| {
                let r = gpu.reader(&src)?;
                gpu.decode(&r, FIRST_VIDEO)?;
                texture(&read_to(&r, 0.0, false)?)
            });
            decoded.map(drop).map_err(|e| format!("{e:#}"))
        });
        if let Err(e) = &*THERE {
            // Straight to stderr: the test runner hides what a passing test prints.
            let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("{test} SKIPPED, no graphics card for video: {e}\n").as_bytes());
        }
        THERE.is_ok()
    }

    /// 1080p at 60 fps with sound: a block that jumps every frame over a scene with colour.
    fn busy_clip(dst: &Path) {
        synth_scene(dst, (1920, 1080), 3, 60, true, &|f, x, y| {
            let block = (x / 120, y / 120) == (f % 16, f / 16 % 9);
            (if block { 235 } else { 40 + (x / 16) as u8 }, if x < 960 { 100 } else { 150 })
        });
    }

    /// The compressed sound of a file.
    fn sound(path: &Path) -> Vec<u8> {
        let r = reader(path, false).unwrap();
        let track = audio_streams(&r, path)[0];
        let mut all = Vec::new();
        unsafe {
            r.SetStreamSelection(ALL_STREAMS, false).unwrap();
            r.SetStreamSelection(track, true).unwrap();
            loop {
                let (mut flags, mut sample) = (0u32, None);
                r.ReadSample(track, 0, None, Some(&mut flags), None, Some(&mut sample)).unwrap();
                if let Some(s) = sample {
                    let buf = s.ConvertToContiguousBuffer().unwrap();
                    let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
                    buf.Lock(&mut ptr, None, Some(&mut len)).unwrap();
                    all.extend_from_slice(std::slice::from_raw_parts(ptr, len as usize));
                    buf.Unlock().unwrap();
                }
                if flags & END_OF_STREAM != 0 {
                    return all;
                }
            }
        }
    }

    /// Every kind of copy made on the card is the one made without it: the same frames at the same times,
    /// the same sound, the same size of picture and nearly the same picture.
    #[test]
    fn copies_match() {
        if !card("copies_match") {
            return;
        }
        let (dir, copies) = rig();
        let (_other, without) = rig();
        without.off.store(true, Relaxed);
        let src = dir.join("clip.mp4");
        busy_clip(&src);
        let p = probe(&src).unwrap();
        let of = |share| plan(share, 1920, 1080, 60.0, p.secs).unwrap();
        let low = Encode { fps: 30.0, ..of(Share::P720) };
        for (what, start, e) in [("720p", 0.0, of(Share::P720)), ("30 fps", 0.0, low), ("vertical", 0.0, of(Share::Vertical)), ("10 MB", 0.0, of(Share::Discord10)), ("cut", 2.1, same_size(p.size, p.fps))] {
            let (new, old) = (dir.join("new.mp4"), dir.join("old.mp4"));
            encode(&copies, &src, &new, (start, p.secs), e);
            assert!(copies.proven.load(Relaxed) && !gave_up(&copies), "{what} was made on the card");
            encode(&without, &src, &old, (start, p.secs), e);
            let (a, b) = (frame_times(&new), frame_times(&old));
            assert_eq!(a.len(), b.len(), "{what}");
            assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 0.001), "{what}: other times");
            assert!(sound(&new) == sound(&old), "{what}: other sound");
            let bytes = [&new, &old].map(|f| std::fs::metadata(f).unwrap().len() as f64);
            assert!((0.5..2.0).contains(&(bytes[0] / bytes[1])), "{what}: {bytes:?} bytes");
            for at in [0.0, a[a.len() / 2] + 0.001, a[a.len() - 1] - 0.001] {
                let d = frames_differ(&frame(&new, at, 4000).unwrap(), &frame(&old, at, 4000).unwrap());
                assert!(d.1 < 3.0, "{what} at {at}: {d:?}");
            }
        }
        assert_eq!(std::fs::read_dir(dir.join("try")).unwrap().count(), 0, "nothing left of the first try");
    }

    /// Whether it failed on any clip.
    fn gave_up(copies: &Copies) -> bool {
        copies.off.load(Relaxed) || !copies.missed.lock().unwrap().is_empty()
    }

    /// Sound that ends early, starts late, has a hole or isn't there doesn't hold up the encoder: the copy is
    /// made on the card, with the frames and sound of the one made without it.
    #[test]
    fn sound_with_gaps() {
        if !card("sound_with_gaps") {
            return;
        }
        let (dir, copies) = rig();
        let (_other, without) = rig();
        without.off.store(true, Relaxed);
        let (src, new, old) = (dir.join("clip.mp4"), dir.join("new.mp4"), dir.join("old.mp4"));
        let sounds: [(&str, &[(u32, u32)]); 4] = [("ends early", &[(0, 1)]), ("starts late", &[(6, 8)]), ("a hole", &[(0, 1), (6, 8)]), ("none", &[])];
        for (what, sounds) in sounds {
            synth_sounds(&src, (1920, 1080), 8, 30, sounds, &|f, x, y| (if (x / 120, y / 120) == (f % 16, f / 16 % 9) { 235 } else { 40 }, 128));
            let of = |share| plan(share, 1920, 1080, 30.0, 8.0).unwrap();
            // One kind is enough for the rest: they only differ in the picture.
            let kinds = [of(Share::P720), of(Share::Discord10), same_size((1920, 1080), Some(30.0))];
            for e in &kinds[..if what == "ends early" { 3 } else { 1 }] {
                let gains = vec![1.0; audio_tracks(&src).unwrap()];
                for (copies, dst) in [(&copies, &new), (&without, &old)] {
                    copies.encode_on(true, &src, dst, 0.0, 8.0, &gains, *e, &|_| {}, GO).unwrap();
                }
                assert!(copies.proven.load(Relaxed) && !gave_up(&copies), "{what} was made on the card");
                assert_eq!(frame_times(&new), frame_times(&old), "{what}");
                if !gains.is_empty() {
                    assert!(sound(&new) == sound(&old), "{what}: other sound");
                }
            }
        }
    }

    /// Whatever goes wrong on the card, the copy is made without it, over nothing of the failed one, with
    /// the progress going on. The card isn't tried again on that clip, and after a few such clips or a fault of
    /// its own on none.
    #[test]
    fn falls_back() {
        let (dir, copies) = rig();
        let dst = dir.join("copy.mp4");
        let clip = |n: u32| dir.join(format!("{n}.mp4"));
        let seen = std::cell::RefCell::new(Vec::new());
        let half = |progress: &dyn Fn(f32)| {
            std::fs::write(&dst, b"half").unwrap();
            [0.2, 0.6].iter().for_each(|&f| progress(f));
            anyhow::bail!("lost")
        };
        let whole = |progress: &dyn Fn(f32)| {
            assert!(!dst.exists(), "the half-made one is gone");
            [0.0, 0.5, 1.0].iter().for_each(|&f| progress(f));
            Ok(std::fs::write(&dst, b"whole")?)
        };
        let show = |f| seen.borrow_mut().push(f);
        // It can't be made without either: that's not the card.
        assert!(copies.make(&clip(0), &dst, &show, GO, half, |_| anyhow::bail!("no")).is_err());
        // Nor is a video that's not for it.
        copies.make(&clip(0), &dst, &show, GO, |_| Err(anyhow::anyhow!("HDR").context(NotForCard)), |_| Ok(())).unwrap();
        assert!(!gave_up(&copies));
        seen.borrow_mut().clear();
        copies.make(&clip(0), &dst, &show, GO, half, whole).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"whole");
        assert!(seen.borrow().is_sorted() && seen.borrow().last() == Some(&1.0), "{seen:?}");
        for n in 1..CARD_MISSES {
            std::fs::remove_file(&dst).unwrap();
            copies.make(&clip(0), &dst, &show, GO, |_| panic!("tried again"), whole).unwrap();
            assert!(!copies.off.load(Relaxed), "{n} clips");
            std::fs::remove_file(&dst).unwrap();
            copies.make(&clip(n), &dst, &show, GO, half, whole).unwrap();
        }
        assert!(copies.off.load(Relaxed));
        // Two copies of one clip at once are one clip.
        let (_other, copies) = rig();
        let both = |_: &dyn Fn(f32)| copies.make(&clip(0), &dst, &show, GO, |_| anyhow::bail!("lost"), |_| Ok(())).and_then(|()| anyhow::bail!("lost"));
        copies.make(&clip(0), &dst, &show, GO, both, |_| Ok(())).unwrap();
        assert_eq!(copies.missed.lock().unwrap().len(), 1);
        // Its own fault, also when the copy can't be made without either.
        let (_other, copies) = rig();
        let stuck = |_: &dyn Fn(f32)| Err(anyhow::anyhow!("stuck").context(CardFault));
        assert!(copies.make(&clip(0), &dst, &show, GO, stuck, |_| anyhow::bail!("no")).is_err());
        assert!(copies.off.load(Relaxed));
        // A PC that slept for an hour didn't wait for the encoder that long.
        assert!(awake(Duration::from_secs(3600)) < STUCK / 2 && awake(Duration::from_millis(1)) == Duration::from_millis(1));
    }

    /// A card whose device is gone, on a real clip.
    #[test]
    fn a_lost_device_falls_back() {
        if !card("a_lost_device_falls_back") {
            return;
        }
        let (dir, copies) = rig();
        let (src, dst) = (dir.join("clip.mp4"), dir.join("copy.mp4"));
        hd_clip(&src);
        let mut gpu = Gpu::new((1920, 1080)).unwrap();
        // A manager that was never given its device.
        let (mut token, mut manager) = (0, None);
        unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager).unwrap() };
        gpu.manager = manager.unwrap();
        let e = plan(Share::P720, 1920, 1080, 30.0, 3.0).unwrap();
        let on_card = |progress: &dyn Fn(f32)| remix(&src, &dst, 0.0, 3.0, &[], Some(&e), Some(&gpu), progress, GO).map(drop);
        copies.make(&src, &dst, &|_| {}, GO, on_card, |progress| remix(&src, &dst, 0.0, 3.0, &[], Some(&e), None, progress, GO).map(drop)).unwrap();
        assert_eq!(frame_times(&dst).len(), frame_times(&src).len() - 1, "all but the one at the very end");
    }

    /// Cancelled partway, on the card and without: it stops soon, leaves no file, and doesn't start over
    /// or count against the card.
    #[test]
    fn cancels_at_once() {
        let (dir, copies) = rig();
        let (src, dst) = (dir.join("clip.mp4"), dir.join("copy.mp4"));
        busy_clip(&src);
        let e = plan(Share::P720, 1920, 1080, 60.0, 3.0).unwrap();
        for off in [false, true] {
            copies.off.store(off, Relaxed);
            let (frames, since) = (Cell::new(0), Cell::new(None));
            let progress = |_| {
                frames.set(frames.get() + 1);
                if frames.get() == 40 {
                    since.set(Some(Instant::now()));
                }
            };
            let got = copies.encode_on(true, &src, &dst, 0.0, 3.0, &[1.0], e, &progress, &|| frames.get() >= 40);
            assert!(got.is_err() && !dst.exists() && frames.get() == 40, "off {off}: {got:?} after {} frames", frames.get());
            let took = since.get().unwrap().elapsed();
            eprintln!("off {off}: stopped in {took:?}");
            // Far less on a PC with nothing else to do.
            assert!(took < Duration::from_secs(10), "{took:?}");
            assert_eq!(copies.off.load(Relaxed), off);
        }
    }

    /// Cancelled again and again, sooner and later, by each way of making one: the encoder still has frames each
    /// time, and the app goes on.
    fn cancels(rounds: usize) {
        let (dir, copies) = rig();
        let (src, dst) = (dir.join("clip.mp4"), dir.join("copy.mp4"));
        busy_clip(&src);
        let e = plan(Share::P720, 1920, 1080, 60.0, 3.0).unwrap();
        let part = |start: f64, end: f64| Part { path: src.clone(), start, end, gains: vec![1.0] };
        for way in ["card", "old", "parts"] {
            copies.off.store(way != "card", Relaxed);
            let mut slowest = Duration::ZERO;
            for at in [40, 1, 90, 2, 20, 120, 5].into_iter().cycle().take(rounds) {
                let (frames, since) = (Cell::new(0), Cell::new(None));
                let progress = |_: f32| {
                    frames.set(frames.get() + 1);
                    if frames.get() == at {
                        since.set(Some(Instant::now()));
                    }
                };
                let stop = || frames.get() >= at;
                let got = match way {
                    "parts" => join(&[part(0.0, 1.5), part(1.5, 3.0)], &dst, false, None, &progress, &stop),
                    _ => copies.encode_on(true, &src, &dst, 0.0, 3.0, &[1.0], e, &progress, &stop),
                };
                slowest = slowest.max(since.get().unwrap().elapsed());
                assert!(got.is_err() && !dst.exists(), "{way} at {at}: {got:?}");
            }
            eprintln!("{way}: {rounds} cancels, the slowest took {slowest:?}");
            // Far less on a PC with nothing else to do.
            assert!(slowest < Duration::from_secs(10), "{way}: {slowest:?}");
        }
    }

    #[test]
    fn cancels_with_frames_in_the_encoder() {
        cancels(7);
    }

    /// The same for long. Before Writer waited for the encoder, the app crashed in this with the CPU busy: in some
    /// runs of it with two software encodes going, all at Idle priority.
    #[test]
    #[ignore = "slow, and only tells something on a busy CPU"]
    fn cancels_on_a_busy_pc() {
        cancels(15);
    }

    /// A video that isn't for the card is made without, and the next one can still use it.
    #[test]
    fn small_videos_go_without() {
        let (dir, copies) = rig();
        let (src, dst) = (dir.join("clip.mp4"), dir.join("copy.mp4"));
        synth_clip(&src, 1, [200, 40, 40]);
        encode(&copies, &src, &dst, (0.0, 1.0), plan(Share::P720, 640, 360, 30.0, 1.0).unwrap());
        assert_eq!(frame_times(&dst).len(), 30);
        assert!(!gave_up(&copies) && !copies.proven.load(Relaxed));
    }

    /// The app ending twice during a first copy: made without the card from then on.
    #[test]
    fn a_card_that_ends_the_app_is_not_used() {
        let (dir, copies) = rig();
        for _ in 0..2 {
            crate::thumbs::CardTry::begin(&copies.dir, "copy.try").unwrap().unwrap().cut_short();
        }
        copies.make(&dir.join("clip.mp4"), &dir.join("copy.mp4"), &|_| {}, GO, |_| panic!("tried"), |_| Ok(())).unwrap();
        assert!(copies.off.load(Relaxed));
    }

    /// A copy with frames missing, too short, or with another picture doesn't pass.
    #[test]
    fn wrong_copies_are_caught() {
        let (dir, _) = rig();
        let (src, other, dst) = (dir.join("clip.mp4"), dir.join("other.mp4"), dir.join("copy.mp4"));
        busy_clip(&src);
        // Another brightness.
        synth_scene(&other, (1920, 1080), 3, 60, true, &|_, x, _| (200 - (x / 16) as u8, 128));
        let e = Encode { hw: false, ..plan(Share::P720, 1920, 1080, 60.0, 3.0).unwrap() };
        let end = duration(&src).unwrap();
        let made = |from: &Path, end: f64| remix(from, &dst, 0.0, end, &[1.0], Some(&e), None, &|_| {}, GO).unwrap();
        let why = |made: &Made| check(&src, &dst, (0.0, end), &e, made, GO).err().map_or(String::new(), |e| format!("{e:#}"));
        let short = made(&src, 1.5);
        assert!(why(&short).contains("only read to"), "{}", why(&short));
        let wrong = made(&other, end);
        assert!(why(&wrong).contains("isn't the clip's"), "{}", why(&wrong));
        let good = made(&src, end);
        assert_eq!(why(&good), "");
        assert!(why(&Made { kept: good.kept + 1, ..good }).contains("frames, not"));
        assert!(why(&Made { seen: good.seen / 2, ..good }).contains("were read"));
        assert!(why(&Made { seen: good.seen * 2, ..good }).contains("were read"));
        // Black and green, of a dark scene and a light one. And one that's a little off.
        let picture = |y: u8, c: u8| [(0..100).map(|i| y + i / 4).collect(), vec![c; 50]].concat();
        for clip in [picture(18, 128), picture(150, 120)] {
            for wrong in [[vec![16; 100], vec![128; 50]].concat(), vec![0; 150]] {
                let d = differ(&clip, &wrong, 100);
                assert!(d[0] >= FAR_OFF[0] || d[1] >= FAR_OFF[1], "{d:?}");
            }
        }
        // A dark one with a faint line that the copy lost.
        let line = [vec![16; 98], vec![36; 2], vec![128; 50]].concat();
        assert!(differ(&line, &[vec![16; 100], vec![128; 50]].concat(), 100)[0] < 1.0);
        assert_eq!(differ(&picture(100, 120), &picture(103, 122), 100), [3.0, 2.0]);
    }
}
