//! Video and audio preview: ffmpeg decodes into pipes, a controller thread paces frames against the
//! audio clock (or the wall clock for silent files), and the UI reads the latest frame from shared state.
//!
//! Decoding starts at a seek point with `-ss` before `-i` (fast and accurate), so every frame's timestamp
//! is relative to that point; frames are requested at the size they are displayed at, scaled by ffmpeg.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::audio::AudioOutput;
use crate::process::{Cancel, FfPaths, RunOptions, Spawned, run, spawn};

/// One decoded frame, non-premultiplied RGBA, already at display size.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// Presentation time in seconds since the seek point of its decode session.
    pub pts: f64,
    pub rgba: Arc<[u8]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerConfig {
    pub path: PathBuf,
    /// ffprobe stream index of the video track to show, if any.
    pub video_stream: Option<u32>,
    /// ffprobe stream indexes of the audio tracks to play together.
    pub audio_streams: Vec<u32>,
    /// `-hwaccel` value, if hardware decoding is configured.
    pub hwaccel: Option<String>,
    /// Extra clockwise rotation for the preview, in degrees (0, 90, 180, 270).
    pub rotation: u16,
    /// Decode size in pixels (already the rotated orientation).
    pub fit: Option<(u32, u32)>,
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Load(PlayerConfig),
    Seek(f64),
    Play,
    Pause,
    SetRate(f64),
    SetVolume(f32),
    SetMuted(bool),
    SetAudioStreams(Vec<u32>),
    SetFit(Option<(u32, u32)>),
    SetRotation(u16),
    Shutdown,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Playback reached the end of the file.
    Ended,
    Error(String),
    /// The first frame of a load or seek is showing.
    FrameShown(f64),
}

/// What the UI reads every frame.
#[derive(Debug, Clone, Default)]
pub struct PlayerState {
    pub playing: bool,
    pub rate: f64,
    /// Current position in seconds.
    pub position: f64,
    pub frame: Option<VideoFrame>,
    /// `true` between a seek/load and the moment its first frame is shown.
    pub loading: bool,
    pub volume: f32,
    pub muted: bool,
    pub fit: Option<(u32, u32)>,
}

struct VideoSession {
    spawned: Spawned,
    frames: Receiver<VideoFrame>,
    /// The frame shown now, and the next one waiting for its time.
    current: Option<VideoFrame>,
    next: Option<VideoFrame>,
    anchor_pos: f64,
    anchor_pts: f64,
    ended: bool,
}

impl VideoSession {
    fn kill(mut self) {
        self.spawned.kill();
    }
}

fn atempo_filter(rate: f64) -> String {
    let mut rate = rate.clamp(0.0625, 1000.0);
    let mut parts = Vec::new();
    while rate < 0.5 {
        parts.push("atempo=0.5".to_owned());
        rate /= 0.5;
    }
    while rate > 100.0 {
        parts.push("atempo=100".to_owned());
        rate /= 100.0;
    }
    parts.push(format!("atempo={rate:.6}"));
    parts.join(",")
}

/// `transpose` filter for a clockwise rotation.
fn transpose_filter(degrees: u16) -> &'static str {
    match degrees % 360 {
        90 => "transpose=1",
        180 => "transpose=1,transpose=1",
        270 => "transpose=2",
        _ => "",
    }
}

pub struct Player {
    tx: Sender<Command>,
    pub events: Receiver<Event>,
    pub state: Arc<Mutex<PlayerState>>,
    cancel: Cancel,
}

impl Player {
    /// Starts the controller thread. `waker` is called whenever the UI should redraw.
    pub fn new(ff: FfPaths, waker: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::new_with_state(ff, waker, Arc::new(Mutex::new(PlayerState { volume: 1.0, rate: 1.0, ..PlayerState::default() })))
    }

    /// Like [`Player::new`], with a shared state the caller already holds.
    pub fn new_with_state(ff: FfPaths, waker: Arc<dyn Fn() + Send + Sync>, state: Arc<Mutex<PlayerState>>) -> Self {
        let (tx, commands) = channel();
        let (event_tx, events) = channel();
        let cancel = Cancel::new();
        let thread_cancel = cancel.clone();
        let shared = state.clone();
        std::thread::Builder::new().name("snip-player".into()).spawn(move || {
            Controller::run(ff, commands, event_tx, shared, waker, thread_cancel);
        }).expect("spawn player thread");
        Self { tx, events, state, cancel }
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        self.cancel.cancel();
    }
}

struct Controller {
    ff: FfPaths,
    config: PlayerConfig,
    audio: Option<AudioOutput>,
    video: Option<VideoSession>,
    /// Live audio decoders; dropped (killed) on every stop.
    audio_sessions: Vec<Spawned>,
    audio_tracks: Vec<Arc<crate::audio::Track>>,
    rate: f64,
    playing: bool,
    /// Where playback started and when (used when there is no audio).
    start_pos: f64,
    start_instant: Instant,
    /// Position while paused.
    paused_pos: f64,
    cancel: Cancel,
    volume: f32,
    muted: bool,
}

impl Controller {
    fn run(ff: FfPaths, commands: Receiver<Command>, events: Sender<Event>, state: Arc<Mutex<PlayerState>>, waker: Arc<dyn Fn() + Send + Sync>, cancel: Cancel) {
        let audio = AudioOutput::open().ok();
        let mut controller = Self {
            ff,
            config: PlayerConfig { path: PathBuf::new(), video_stream: None, audio_streams: Vec::new(), hwaccel: None, rotation: 0, fit: None, duration: None },
            audio,
            video: None,
            audio_sessions: Vec::new(),
            audio_tracks: Vec::new(),
            rate: 1.0,
            playing: false,
            start_pos: 0.0,
            start_instant: Instant::now(),
            paused_pos: 0.0,
            cancel,
            volume: 1.0,
            muted: false,
        };
        loop {
            let tick = if controller.playing { Duration::from_millis(8) } else { Duration::from_millis(25) };
            match commands.recv_timeout(tick) {
                Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => controller.handle(command, &events, &waker),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if controller.tick(&events) {
                waker();
            }
            let snapshot = controller.snapshot();
            let changed = {
                let mut s = state.lock().expect("player state");
                let changed = s.playing != snapshot.playing || s.position != snapshot.position || s.loading != snapshot.loading || s.rate != snapshot.rate
                    || s.frame.as_ref().map(|f| f.pts) != snapshot.frame.as_ref().map(|f| f.pts)
                    || s.frame.as_ref().map(|f| f.rgba.clone()) != snapshot.frame.as_ref().map(|f| f.rgba.clone())
                    || s.volume != snapshot.volume || s.muted != snapshot.muted || s.fit != snapshot.fit;
                *s = snapshot;
                changed
            };
            if changed {
                waker();
            }
        }
        controller.stop_all();
    }

    fn snapshot(&self) -> PlayerState {
        PlayerState {
            playing: self.playing,
            rate: self.rate,
            position: if self.playing { self.clock() } else { self.paused_pos },
            frame: self.video.as_ref().and_then(|v| v.current.clone()),
            loading: self.video.as_ref().is_some_and(|v| v.current.is_none()),
            volume: self.volume,
            muted: self.muted,
            fit: self.config.fit,
        }
    }

    fn has_audio(&self) -> bool {
        !self.audio_tracks.is_empty() && self.audio.is_some()
    }

    /// The media position the user is hearing/seeing now.
    fn clock(&self) -> f64 {
        let elapsed = match &self.audio {
            Some(audio) if self.has_audio() => audio.position(),
            _ => self.start_instant.elapsed().as_secs_f64(),
        };
        let pos = self.start_pos + elapsed * self.rate;
        self.config.duration.map_or(pos, |d| pos.min(d))
    }

    fn stop_video(&mut self) {
        if let Some(v) = self.video.take() {
            v.kill();
        }
    }

    fn stop_audio(&mut self) {
        for mut session in self.audio_sessions.drain(..) {
            session.kill();
        }
        self.audio_tracks.clear();
        if let Some(audio) = &self.audio {
            audio.clear_tracks();
        }
    }

    fn stop_all(&mut self) {
        self.stop_video();
        self.stop_audio();
    }

    fn start_video(&mut self, from: f64) -> Result<(), String> {
        self.stop_video();
        let Some(index) = self.config.video_stream else { return Ok(()) };
        let Some((width, height)) = self.config.fit else { return Ok(()) };
        if width == 0 || height == 0 {
            return Ok(());
        }
        let rotate = self.config.rotation % 360;
        // transpose swaps width and height, so scale to the pre-rotation size.
        let (scale_w, scale_h) = if rotate % 180 == 90 { (height, width) } else { (width, height) };
        let mut args: Vec<String> = vec!["-hide_banner".into()];
        if let Some(hwaccel) = &self.config.hwaccel {
            args.extend(["-hwaccel".into(), hwaccel.clone()]);
        }
        args.extend(["-ss".into(), format!("{from}")]);
        args.extend(["-i".into(), self.config.path.to_string_lossy().into_owned()]);
        args.extend(["-map".into(), format!("0:v:{index}")]);
        let mut filters = vec![format!("scale={scale_w}:{scale_h}:flags=bicubic")];
        let transpose = transpose_filter(rotate);
        if !transpose.is_empty() {
            filters.push(transpose.to_owned());
        }
        filters.push("showinfo".to_owned());
        args.extend(["-vf".into(), filters.join(",")]);
        args.extend(["-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "-".into()]);

        let (pts_tx, pts_rx) = channel::<f64>();
        let mut spawned = spawn(
            &self.ff.ffmpeg,
            &args,
            RunOptions {
                cancel: Some(self.cancel.clone()),
                stream_stdout: true,
                stderr_lines: Some(Box::new(move |line| {
                    if let Some(t) = parse_showinfo_pts(line) {
                        let _ = pts_tx.send(t);
                    }
                })),
                ..RunOptions::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let mut stdout = spawned.stdout.take().expect("stdout streamed");
        let frame_size = width as usize * height as usize * 4;
        let (frame_tx, frames) = sync_channel::<VideoFrame>(2);
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0_u8; frame_size];
            while !cancel.is_cancelled() {
                if read_exact(&mut stdout, &mut buf).is_err() {
                    break;
                }
                let pts = match pts_rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(t) => t,
                    Err(_) => 0.0,
                };
                if frame_tx.send(VideoFrame { width, height, pts, rgba: Arc::from(&buf[..]) }).is_err() {
                    break;
                }
            }
        });
        Ok(VideoSession { spawned, frames, current: None, next: None, anchor_pos: from, anchor_pts: 0.0, ended: false })
        .map(|session| self.video = Some(session))
    }

    fn start_audio(&mut self, from: f64) {
        self.stop_audio();
        let Some(audio) = &self.audio else { return };
        for index in self.config.audio_streams.clone() {
            let track = audio.create_track(1.0);
            let args: Vec<String> = vec![
                "-hide_banner".into(),
                "-ss".into(),
                format!("{from}"),
                "-i".into(),
                self.config.path.to_string_lossy().into_owned(),
                "-map".into(),
                format!("0:a:{index}"),
                "-af".into(),
                atempo_filter(self.rate),
                "-f".into(),
                "f32le".into(),
                "-ac".into(),
                audio.channels().to_string(),
                "-ar".into(),
                audio.sample_rate().to_string(),
                "-".into(),
            ];
            let Ok(mut spawned) = spawn(&self.ff.ffmpeg, &args, RunOptions { cancel: Some(self.cancel.clone()), stream_stdout: true, ..RunOptions::default() }) else { continue };
            let Some(mut stdout) = spawned.stdout.take() else { continue };
            let track2 = track.clone();
            let cancel = self.cancel.clone();
            std::thread::spawn(move || {
                let mut chunk = vec![0_f32; 4096 * 8];
                let mut bytes = vec![0_u8; chunk.len() * 4];
                loop {
                    if cancel.is_cancelled() || read_exact(&mut stdout, &mut bytes).is_err() {
                        break;
                    }
                    for (i, b) in bytes.chunks_exact(4).enumerate() {
                        chunk[i] = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    }
                    let mut ring = track2.ring.lock().expect("ring");
                    let mut i = 0;
                    while i < chunk.len() {
                        if ring.push(chunk[i]) {
                            i += 1;
                        } else {
                            drop(ring);
                            std::thread::sleep(Duration::from_millis(5));
                            if cancel.is_cancelled() {
                                return;
                            }
                            ring = track2.ring.lock().expect("ring");
                        }
                    }
                }
                track2.finished.store(true, Ordering::Relaxed);
            });
            self.audio_sessions.push(spawned);
            self.audio_tracks.push(track);
        }
        audio.start_clock();
    }

    fn restart_from(&mut self, position: f64) {
        let playing = self.playing;
        self.paused_pos = position;
        if playing {
            self.start_pos = position;
            self.start_instant = Instant::now();
            self.start_audio(position);
        }
        let _ = self.start_video(position);
    }

    fn handle(&mut self, command: Command, events: &Sender<Event>, waker: &Arc<dyn Fn() + Send + Sync>) {
        match command {
            Command::Shutdown => {}
            Command::Load(config) => {
                self.stop_all();
                self.config = config;
                self.playing = false;
                self.paused_pos = 0.0;
                self.restart_from(0.0);
            }
            Command::Seek(position) => {
                let position = position.max(0.0);
                self.restart_from(position);
                if !self.playing {
                    let _ = waker();
                }
            }
            Command::Play => {
                if self.config.path.as_os_str().is_empty() {
                    return;
                }
                if self.playing {
                    return;
                }
                if self.config.duration.is_some_and(|d| self.paused_pos >= d) {
                    self.paused_pos = 0.0;
                    self.restart_from(0.0);
                }
                self.playing = true;
                self.start_pos = self.paused_pos;
                self.start_instant = Instant::now();
                self.start_audio(self.paused_pos);
            }
            Command::Pause => {
                if !self.playing {
                    return;
                }
                self.paused_pos = self.clock();
                self.playing = false;
                self.stop_audio();
            }
            Command::SetRate(rate) => {
                let rate = rate.clamp(0.0625, 16.0);
                if (rate - self.rate).abs() < 1e-9 {
                    return;
                }
                if self.playing {
                    // Re-anchor the frame timeline at the frame shown now, then restart audio at the new speed.
                    let now = self.clock();
                    if let Some(v) = &mut self.video {
                        v.anchor_pos = now;
                        v.anchor_pts = v.current.as_ref().map_or(v.anchor_pts, |f| f.pts);
                        v.next = None;
                    }
                    self.paused_pos = now;
                    self.start_pos = now;
                    self.start_instant = Instant::now();
                    self.rate = rate;
                    self.start_audio(now);
                } else {
                    self.rate = rate;
                }
            }
            Command::SetVolume(volume) => {
                self.volume = volume;
                if let Some(audio) = &self.audio {
                    audio.set_volume(volume);
                }
            }
            Command::SetMuted(muted) => {
                self.muted = muted;
                if let Some(audio) = &self.audio {
                    audio.set_muted(muted);
                }
            }
            Command::SetAudioStreams(streams) => {
                self.config.audio_streams = streams;
                if self.playing {
                    self.start_audio(self.clock());
                }
            }
            Command::SetFit(fit) => {
                if self.config.fit != fit {
                    self.config.fit = fit;
                    self.restart_from(if self.playing { self.clock() } else { self.paused_pos });
                }
            }
            Command::SetRotation(rotation) => {
                if self.config.rotation != rotation {
                    self.config.rotation = rotation;
                    self.restart_from(if self.playing { self.clock() } else { self.paused_pos });
                }
            }
        }
        let _ = events;
    }

    /// Pulls frames whose time has come; returns `true` while playing.
    fn tick(&mut self, events: &Sender<Event>) -> bool {
        if !self.playing {
            // While paused, show the first frame of the current seek as soon as it arrives.
            if let Some(v) = &mut self.video {
                if v.current.is_none() {
                    if let Ok(frame) = v.frames.try_recv() {
                        v.anchor_pts = frame.pts;
                        v.current = Some(frame);
                    }
                }
            }
            return false;
        }
        let now = self.clock();
        let mut ended = false;
        if let Some(v) = &mut self.video {
            loop {
                let candidate = match v.next.take() {
                    Some(frame) => Some(frame),
                    None => match v.frames.try_recv() {
                        Ok(frame) => Some(frame),
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            v.ended = true;
                            None
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    },
                };
                let Some(frame) = candidate else { break };
                if v.current.is_none() {
                    v.anchor_pts = frame.pts;
                }
                let time = v.anchor_pos + (frame.pts - v.anchor_pts) / self.rate;
                if time <= now {
                    v.current = Some(frame);
                } else {
                    v.next = Some(frame);
                    break;
                }
            }
            if v.current.is_none() && v.ended {
                // No frame at all (e.g. seeking past the last frame): nothing to show.
                ended = true;
            }
        }
        let audio_done = !self.has_audio() || (self.audio_tracks.iter().all(|t| t.finished.load(Ordering::Relaxed)) && self.audio.as_ref().is_some_and(AudioOutput::is_drained));
        let video_done = self.video.as_ref().map_or(true, |v| v.ended && v.next.is_none());
        if (video_done && audio_done) || self.config.duration.is_some_and(|d| now >= d) {
            ended = true;
        }
        if ended {
            self.playing = false;
            self.paused_pos = self.config.duration.unwrap_or(now);
            self.stop_audio();
            let _ = events.send(Event::Ended);
        }
        true
    }
}

fn read_exact<R: std::io::Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "decoder ended"));
        }
        filled += n;
    }
    Ok(())
}

/// `pts_time` of a `showinfo` line.
pub fn parse_showinfo_pts(line: &str) -> Option<f64> {
    let idx = line.find("pts_time:")?;
    let rest = &line[idx + 9..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Runs ffmpeg once to grab the frame at `timestamp` (what LosslessCut's snapshot does), scaled to `fit`.
pub fn capture_frame(ff: &FfPaths, path: &std::path::Path, stream: Option<u32>, timestamp: f64, fit: (u32, u32), rotation: u16, hwaccel: Option<&str>, cancel: Cancel) -> Result<VideoFrame, crate::process::FfError> {
    let (width, height) = fit;
    let rotate = rotation % 360;
    let (scale_w, scale_h) = if rotate % 180 == 90 { (height, width) } else { (width, height) };
    let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
    if let Some(hwaccel) = hwaccel {
        args.extend(["-hwaccel".into(), hwaccel.to_owned()]);
    }
    args.extend(["-ss".into(), format!("{timestamp}")]);
    args.extend(["-i".into(), path.to_string_lossy().into_owned()]);
    // `captureFrame` maps nothing (the first video stream); the thumbnails map their stream
    if let Some(index) = stream {
        args.extend(["-map".into(), format!("0:v:{index}")]);
    }
    let mut filters = vec![format!("scale={scale_w}:{scale_h}:flags=bicubic")];
    let transpose = transpose_filter(rotate);
    if !transpose.is_empty() {
        filters.push(transpose.to_owned());
    }
    args.extend(["-vf".into(), filters.join(","), "-frames:v".into(), "1".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "-".into()]);
    let out = run(&ff.ffmpeg, &args, RunOptions { cancel: Some(cancel), ..RunOptions::default() })?;
    let expected = width as usize * height as usize * 4;
    if out.stdout.len() < expected {
        return Err(crate::process::FfError::Failed { cmd: String::new(), exit_code: out.exit_code, stderr: "no frame".into() });
    }
    Ok(VideoFrame { width, height, pts: timestamp, rgba: Arc::from(&out.stdout[..expected]) })
}

/// The size a video of `width x height` (after its metadata rotation) takes inside `available`, keeping
/// its sample aspect ratio. `None` when the video or the available area is empty.
pub fn fit_size(width: u32, height: u32, rotation: u16, sample_aspect_ratio: Option<f64>, available: (u32, u32)) -> Option<(u32, u32)> {
    if width == 0 || height == 0 || available.0 == 0 || available.1 == 0 {
        return None;
    }
    let sar = sample_aspect_ratio.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
    let (w, h) = if rotation % 180 == 90 { (height as f64, width as f64) } else { (width as f64, height as f64) };
    let aspect = w * sar / h;
    let (aw, ah) = (available.0 as f64, available.1 as f64);
    let scale = (aw / (h * aspect).max(1.0)).min(ah / h.max(1.0));
    // Never decode larger than the source needs; small videos are not upscaled beyond 2x.
    let scale = scale.min(2.0);
    let out_w = ((h * aspect * scale).round() as u32).max(1);
    let out_h = ((h * scale).round() as u32).max(1);
    Some((out_w, out_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(atempo_filter(1.0), "atempo=1.000000");
        assert_eq!(atempo_filter(0.25), "atempo=0.5,atempo=0.500000");
        assert_eq!(atempo_filter(2.0), "atempo=2.000000");
        assert_eq!(parse_showinfo_pts("[Parsed_showinfo_1 @ 0x148e041d0] n:   0 pts:  12345 pts_time:1.2345 pos: ..."), Some(1.2345));
        assert_eq!(parse_showinfo_pts("nothing"), None);
        assert_eq!(fit_size(1920, 1080, 0, None, (1920, 1080)), Some((1920, 1080)));
        assert_eq!(fit_size(1920, 1080, 0, None, (960, 540)), Some((960, 540)));
        assert_eq!(fit_size(1920, 1080, 90, None, (1000, 1000)), Some((563, 1000)));
        assert_eq!(fit_size(0, 1080, 0, None, (960, 540)), None);
    }
}
