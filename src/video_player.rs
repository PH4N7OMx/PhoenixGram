//! Video playback for the media viewer, like Telegram Desktop's
//! `Media::Streaming::Player` behind `Media::View::OverlayWidget`.
//!
//! On Windows a dedicated thread drives Media Foundation's `IMFMediaEngine` in
//! frame-server mode: the engine decodes, keeps audio and video in sync, and plays
//! the sound; each new video frame is copied into a WIC bitmap and published to
//! GPUI as a BGRA [`RenderImage`].

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui_kit::RenderImage;

/// Seek steps of `OverlayWidget::handleKeyPress` (`kSeekTimeMs`, `kSeekTimeMsLong`).
pub(crate) const SEEK_STEP: f64 = 5.;
pub(crate) const SEEK_STEP_LONG: f64 = 10.;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Command {
    Play,
    Pause,
    Seek(f64),
    Volume(f64),
    Speed(f64),
}

/// What the viewer shows: the latest frame and the playback position.
#[derive(Default)]
pub(crate) struct Snapshot {
    pub frame: Option<Arc<RenderImage>>,
    /// Frames replaced since the last paint, to be dropped from the atlas.
    pub retired: Vec<Arc<RenderImage>>,
    pub duration: f64,
    pub position: f64,
    pub paused: bool,
    pub ended: bool,
    pub failed: bool,
}

/// A playing video. Dropping it stops the decoder thread and the sound.
pub(crate) struct VideoPlayer {
    commands: async_channel::Sender<Command>,
    state: Arc<Mutex<Snapshot>>,
    volume: f64,
}

impl VideoPlayer {
    /// Starts playing `path`; `repaint` is signalled for every new frame or state change.
    pub(crate) fn open(path: &Path, volume: f64, repaint: async_channel::Sender<()>) -> Self {
        let (commands, receiver) = async_channel::unbounded();
        let state = Arc::new(Mutex::new(Snapshot::default()));
        let shared = Arc::clone(&state);
        let path = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("phoenixgram-video".into())
            .spawn(move || engine::run(&path, volume, &receiver, &shared, &repaint));
        if spawned.is_err()
            && let Ok(mut state) = state.lock()
        {
            state.failed = true;
        }
        Self {
            commands,
            state,
            volume,
        }
    }

    /// The current frame and position, without the retired frames.
    pub(crate) fn snapshot(&self) -> Snapshot {
        let Ok(state) = self.state.lock() else {
            return Snapshot {
                failed: true,
                ..Snapshot::default()
            };
        };
        Snapshot {
            frame: state.frame.clone(),
            retired: Vec::new(),
            duration: state.duration,
            position: state.position,
            paused: state.paused,
            ended: state.ended,
            failed: state.failed,
        }
    }

    /// Frames replaced since the last call; the painter drops them from the atlas.
    pub(crate) fn take_retired(&self) -> Vec<Arc<RenderImage>> {
        self.state
            .lock()
            .map(|mut state| std::mem::take(&mut state.retired))
            .unwrap_or_default()
    }

    pub(crate) fn snapshot_ended(&self) -> bool {
        self.state.lock().is_ok_and(|state| state.ended)
    }

    /// `OverlayWidget::playbackPauseResume`: restarts from the beginning once ended.
    pub(crate) fn toggle(&self) {
        let snapshot = self.snapshot();
        if snapshot.ended {
            let _ = self.commands.try_send(Command::Seek(0.));
            let _ = self.commands.try_send(Command::Play);
        } else if snapshot.paused {
            let _ = self.commands.try_send(Command::Play);
        } else {
            let _ = self.commands.try_send(Command::Pause);
        }
    }

    /// Seeks to `seconds`, clamped to the video.
    pub(crate) fn seek(&self, seconds: f64) {
        let duration = self.snapshot().duration;
        let target = if duration > 0. {
            seconds.clamp(0., duration)
        } else {
            seconds.max(0.)
        };
        let _ = self.commands.try_send(Command::Seek(target));
    }

    /// `seekRelativeTime`.
    pub(crate) fn seek_by(&self, delta: f64) {
        self.seek(self.snapshot().position + delta);
    }

    /// `Media::Player::SpeedController`: 0.5x to 2x.
    pub(crate) fn set_speed(&mut self, speed: f64) {
        let _ = self
            .commands
            .try_send(Command::Speed(speed.clamp(0.5, 2.5)));
    }

    pub(crate) fn set_volume(&mut self, volume: f64) {
        self.volume = volume.clamp(0., 1.);
        let _ = self.commands.try_send(Command::Volume(self.volume));
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.commands.close();
    }
}

/// Plays a short sound once on its own thread (`Media::Audio::Track::playOnce`).
pub(crate) fn play_sound(path: std::path::PathBuf, volume: f64) {
    let _ = std::thread::Builder::new()
        .name("phoenixgram-sound".into())
        .spawn(move || engine::play_once(&path, volume));
}

/// `0:05` or `1:02:03`, like Telegram's `Ui::FormatDurationText`.
pub(crate) fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.).floor() as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Poll interval of the engine thread (about one frame at 60 Hz).
const TICK: Duration = Duration::from_millis(15);
/// Frames replaced but not yet painted are kept until the viewer drops them.
const RETIRED_LIMIT: usize = 32;

fn publish(state: &Mutex<Snapshot>, update: impl FnOnce(&mut Snapshot)) {
    if let Ok(mut state) = state.lock() {
        update(&mut state);
    }
}

#[cfg(windows)]
mod engine {
    use std::{path::Path, sync::Arc, sync::Mutex};

    use gpui_kit::RenderImage;
    use windows::{
        Win32::{
            Foundation::RECT,
            Graphics::Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmap,
                IWICImagingFactory, WICBitmapCacheOnLoad,
            },
            Media::MediaFoundation::{
                CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFMediaEngine,
                IMFMediaEngineClassFactory, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
                MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
                MFCreateAttributes, MFSTARTUP_FULL, MFShutdown, MFStartup,
            },
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
        },
        core::{BSTR, implement},
    };

    use super::{Command, RETIRED_LIMIT, Snapshot, TICK, publish};

    /// `DXGI_FORMAT_B8G8R8A8_UNORM`.
    const BGRA_FORMAT: u32 = 87;

    #[implement(IMFMediaEngineNotify)]
    struct Notify;

    impl IMFMediaEngineNotify_Impl for Notify_Impl {
        fn EventNotify(
            &self,
            _event: u32,
            _param1: usize,
            _param2: u32,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    struct Engine {
        engine: IMFMediaEngine,
        wic: IWICImagingFactory,
        bitmap: Option<(IWICBitmap, u32, u32)>,
    }

    impl Engine {
        fn create(path: &Path, volume: f64) -> windows::core::Result<Self> {
            // SAFETY: COM calls on a COM-initialized thread with owned interfaces;
            // the attribute store and URL outlive the calls that read them.
            unsafe {
                let factory: IMFMediaEngineClassFactory =
                    CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let mut attributes: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attributes, 2)?;
                let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
                let notify: IMFMediaEngineNotify = Notify.into();
                attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, BGRA_FORMAT)?;
                let engine = factory.CreateInstance(0, &attributes)?;
                engine.SetVolume(volume)?;
                engine.SetAutoPlay(true)?;
                engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
                let wic: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                Ok(Self {
                    engine,
                    wic,
                    bitmap: None,
                })
            }
        }

        fn apply(&self, command: Command) {
            // SAFETY: calls on the engine owned by this thread.
            unsafe {
                let _ = match command {
                    Command::Play => self.engine.Play(),
                    Command::Pause => self.engine.Pause(),
                    Command::Seek(seconds) => self.engine.SetCurrentTime(seconds),
                    Command::Volume(volume) => self.engine.SetVolume(volume),
                    Command::Speed(speed) => self
                        .engine
                        .SetDefaultPlaybackRate(speed)
                        .and_then(|()| self.engine.SetPlaybackRate(speed)),
                };
            }
        }

        /// Copies a new frame, if the engine has one, into BGRA pixels.
        fn frame(&mut self, last: &mut i64) -> Option<image::RgbaImage> {
            // SAFETY: engine and WIC calls on this thread; the pixel buffer holds
            // exactly `stride * height` bytes for CopyPixels.
            unsafe {
                let pts = self.engine.OnVideoStreamTick().ok()?;
                if pts == *last {
                    return None;
                }
                let (mut width, mut height) = (0u32, 0u32);
                self.engine
                    .GetNativeVideoSize(Some(&mut width), Some(&mut height))
                    .ok()?;
                if width == 0 || height == 0 {
                    return None;
                }
                if self
                    .bitmap
                    .as_ref()
                    .is_none_or(|(_, w, h)| (*w, *h) != (width, height))
                {
                    let bitmap = self
                        .wic
                        .CreateBitmap(
                            width,
                            height,
                            &GUID_WICPixelFormat32bppBGRA,
                            WICBitmapCacheOnLoad,
                        )
                        .ok()?;
                    self.bitmap = Some((bitmap, width, height));
                }
                let (bitmap, _, _) = self.bitmap.as_ref()?;
                let target = RECT {
                    left: 0,
                    top: 0,
                    right: width as i32,
                    bottom: height as i32,
                };
                self.engine
                    .TransferVideoFrame(bitmap, None, &target, None)
                    .ok()?;
                *last = pts;
                let stride = width * 4;
                let mut pixels = vec![0u8; (stride * height) as usize];
                bitmap
                    .CopyPixels(std::ptr::null(), stride, &mut pixels)
                    .ok()?;
                // The engine leaves alpha undefined for opaque video.
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel[3] = 255;
                }
                image::RgbaImage::from_raw(width, height, pixels)
            }
        }

        fn update(&self, state: &Mutex<Snapshot>) -> bool {
            // SAFETY: read-only engine queries on this thread.
            let (duration, position, paused, ended, failed) = unsafe {
                (
                    self.engine.GetDuration(),
                    self.engine.GetCurrentTime(),
                    self.engine.IsPaused().as_bool(),
                    self.engine.IsEnded().as_bool(),
                    self.engine
                        .GetError()
                        .is_ok_and(|error| error.GetErrorCode() != 0),
                )
            };
            let duration = if duration.is_finite() { duration } else { 0. };
            let mut changed = false;
            publish(state, |snapshot| {
                let paused = paused || ended;
                changed = (snapshot.position - position).abs() > 0.2
                    || snapshot.paused != paused
                    || snapshot.ended != ended
                    || snapshot.failed != failed
                    || snapshot.duration != duration;
                if changed {
                    snapshot.duration = duration;
                    snapshot.position = position;
                    snapshot.paused = paused;
                    snapshot.ended = ended;
                    snapshot.failed = failed;
                }
            });
            changed
        }
    }

    impl Drop for Engine {
        fn drop(&mut self) {
            // SAFETY: releases the engine's media pipeline on its own thread.
            let _ = unsafe { self.engine.Shutdown() };
        }
    }

    pub(super) fn run(
        path: &Path,
        volume: f64,
        commands: &async_channel::Receiver<Command>,
        state: &Mutex<Snapshot>,
        repaint: &async_channel::Sender<()>,
    ) {
        // SAFETY: balanced COM and Media Foundation initialization on this thread.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let started = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.is_ok();
        if started {
            match Engine::create(path, volume) {
                Ok(engine) => drive(engine, commands, state, repaint),
                Err(_) => publish(state, |snapshot| snapshot.failed = true),
            }
            // SAFETY: paired with the successful MFStartup above.
            let _ = unsafe { MFShutdown() };
        } else {
            publish(state, |snapshot| snapshot.failed = true);
        }
        if com {
            // SAFETY: paired with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        let _ = repaint.try_send(());
    }

    pub(super) fn play_once(path: &Path, volume: f64) {
        // SAFETY: balanced COM and Media Foundation initialization on this thread;
        // engine queries run on the thread that owns the engine.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() {
                if let Ok(engine) = Engine::create(path, volume) {
                    let started = std::time::Instant::now();
                    while started.elapsed() < std::time::Duration::from_secs(10) {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        let ended = engine.engine.IsEnded().as_bool();
                        let failed = engine
                            .engine
                            .GetError()
                            .is_ok_and(|error| error.GetErrorCode() != 0);
                        if ended || failed {
                            break;
                        }
                    }
                }
                let _ = MFShutdown();
            }
            if com {
                CoUninitialize();
            }
        }
    }

    fn drive(
        mut engine: Engine,
        commands: &async_channel::Receiver<Command>,
        state: &Mutex<Snapshot>,
        repaint: &async_channel::Sender<()>,
    ) {
        let mut last = -1i64;
        loop {
            loop {
                match commands.try_recv() {
                    Ok(command) => engine.apply(command),
                    Err(async_channel::TryRecvError::Empty) => break,
                    Err(async_channel::TryRecvError::Closed) => return,
                }
            }
            let mut changed = engine.update(state);
            if let Some(frame) = engine.frame(&mut last) {
                let image = Arc::new(RenderImage::new([image::Frame::new(frame)]));
                publish(state, |snapshot| {
                    if let Some(previous) = snapshot.frame.replace(image) {
                        snapshot.retired.push(previous);
                        if snapshot.retired.len() > RETIRED_LIMIT {
                            snapshot.retired.remove(0);
                        }
                    }
                });
                changed = true;
            }
            if changed {
                let _ = repaint.try_send(());
            }
            std::thread::sleep(TICK);
        }
    }
}

#[cfg(not(windows))]
mod engine {
    use std::{path::Path, sync::Mutex};

    use super::{Command, Snapshot, publish};

    pub(super) fn play_once(_path: &Path, _volume: f64) {}

    pub(super) fn run(
        _path: &Path,
        _volume: f64,
        _commands: &async_channel::Receiver<Command>,
        state: &Mutex<Snapshot>,
        repaint: &async_channel::Sender<()>,
    ) {
        publish(state, |snapshot| snapshot.failed = true);
        let _ = repaint.try_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::format_time;

    #[test]
    fn durations_format_like_telegram() {
        assert_eq!(format_time(0.), "0:00");
        assert_eq!(format_time(5.9), "0:05");
        assert_eq!(format_time(83.), "1:23");
        assert_eq!(format_time(3723.), "1:02:03");
        assert_eq!(format_time(-1.), "0:00");
    }

    /// Plays a cached animation through Media Foundation and checks that frames
    /// arrive. Run with `cargo test video_player -- --ignored` on Windows.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs a local MP4 in PHOENIXGRAM_TEST_VIDEO"]
    fn engine_publishes_frames() {
        let Some(path) = std::env::var_os("PHOENIXGRAM_TEST_VIDEO") else {
            return;
        };
        let (repaint, _wake) = async_channel::bounded(1);
        let player = super::VideoPlayer::open(std::path::Path::new(&path), 0., repaint);
        let mut frames = 0;
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            let snapshot = player.snapshot();
            assert!(!snapshot.failed, "Media Foundation reported an error");
            if snapshot.frame.is_some() {
                frames += 1;
            }
        }
        let snapshot = player.snapshot();
        assert!(frames > 0, "no video frame was published");
        assert!(snapshot.duration > 0.);
        let frame = snapshot.frame.expect("frame");
        let bytes = frame.as_bytes(0).expect("pixels");
        assert!(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 16 || p[1] > 16 || p[2] > 16),
            "the frame is black"
        );
    }
}
