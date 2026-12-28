//! End-to-end: the player decodes a real file written by ffmpeg.

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use snip_media::player::{Command, Event, Player, PlayerConfig};
use snip_media::process::{FfPaths, RunOptions, run};

fn sample(path: &std::path::Path) {
    let ff = FfPaths::discover(None).unwrap();
    let out = run(
        &ff.ffmpeg,
        &[
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc=size=320x180:rate=25".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=48000".into(),
            "-t".into(),
            "3".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-shortest".into(),
            "-y".into(),
            path.to_string_lossy().into_owned(),
        ],
        RunOptions::default(),
    )
    .unwrap();
    assert_eq!(out.exit_code, Some(0));
}

fn config(path: &std::path::Path) -> PlayerConfig {
    PlayerConfig { path: path.to_path_buf(), video_stream: Some(0), audio_streams: vec![1], hwaccel: None, rotation: 0, fit: Some((320, 180)), duration: Some(3.0) }
}

fn wait_for(_player: &Player, state: &Mutex<snip_media::player::PlayerState>, mut cond: impl FnMut(&snip_media::player::PlayerState) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(state) = state.lock() {
            if cond(&state) {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn plays_seeks_and_ends() {
    let mut path = std::env::temp_dir();
    path.push(format!("snip-player-test-{}.mp4", std::process::id()));
    sample(&path);
    let ff = FfPaths::discover(None).unwrap();
    let (waker_tx, _waker_rx) = channel::<()>();
    let waker = Arc::new(move || {
        let _ = waker_tx.send(());
    });
    let state = Arc::new(Mutex::new(snip_media::player::PlayerState::default()));
    let player = Player::new_with_state(ff, waker, state.clone());
    player.send(Command::Load(config(&path)));
    assert!(wait_for(&player, &state, |s| s.frame.is_some()), "a frame is shown after load");
    {
        let s = state.lock().unwrap();
        let frame = s.frame.as_ref().unwrap();
        assert_eq!((frame.width, frame.height), (320, 180));
        assert_eq!(frame.rgba.len(), 320 * 180 * 4);
        assert!(!s.playing);
    }

    player.send(Command::Play);
    assert!(wait_for(&player, &state, |s| s.playing && s.position > 0.5), "playback advances the position");
    player.send(Command::Seek(1.0));
    assert!(wait_for(&player, &state, |s| s.playing && s.position >= 1.0 && s.position < 2.0), "seeking while playing keeps playing");
    player.send(Command::Pause);
    assert!(wait_for(&player, &state, |s| !s.playing), "pause");

    // Seeking while paused shows the frame at the new position.
    player.send(Command::Seek(2.5));
    assert!(wait_for(&player, &state, |s| !s.playing && s.frame.as_ref().is_some_and(|f| f.pts < 0.5)), "the frame comes from the new seek point");

    // Playing on from 2.5 s reaches the end of the 3 s file.
    player.send(Command::Play);
    let ended = wait_for(&player, &state, |s| !s.playing && s.position >= 2.9);
    assert!(ended, "playback ends at the duration");
    assert!(matches!(player.events.try_recv(), Ok(Event::Ended)), "{:?}", player.events.try_recv());

    // A rotated preview: the caller sizes the fit for the rotated orientation, the player transposes.
    player.send(Command::Seek(0.5));
    player.send(Command::SetRotation(90));
    player.send(Command::SetFit(Some((180, 320))));
    assert!(wait_for(&player, &state, |s| s.frame.as_ref().is_some_and(|f| f.width == 180 && f.height == 320)), "rotation swaps the frame size");
    player.send(Command::Shutdown);
    let _ = std::fs::remove_file(&path);
    let _ = PathBuf::new();
}
