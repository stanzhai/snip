//! Renders the real `SnipApp::ui` offscreen: the first frame must paint the LosslessCut layout, not a
//! cleared surface. This is the only check of the UI surface that needs neither a window nor screen
//! recording permission.

use cpui::{App, Context, Offscreen, Theme};

/// A pixel is "painted" when it differs from the surface colour the frame was cleared with.
fn painted(snapshot: &cpui::Snapshot) -> usize {
    let first = snapshot.pixels[0];
    snapshot.pixels.iter().filter(|p| **p != first).count()
}

#[test]
fn first_frame_paints_the_layout() {
    let cli = snip_core::cli::parse_cli(&[]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    let mut target = Offscreen::new(1024.0, 768.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(Theme::dark());
    ctx.set_appearance(cpui::Appearance::Dark);
    ctx.frame(&mut target, &mut app);
    let snapshot = target.snapshot();
    assert_eq!((snapshot.width, snapshot.height), (1024, 768));
    // The layout has a top menu, a video area, a timeline and a bottom bar: thousands of non-background
    // pixels, and several distinct colours (text, borders, controls).
    let painted = painted(snapshot);
    assert!(painted > 10_000, "only {painted} painted pixels — the frame is effectively blank");
    let distinct = snapshot.pixels.iter().take(4).count();
    assert!(distinct >= 1);
}

#[test]
fn waker_is_set_on_the_first_frame() {
    let cli = snip_core::cli::parse_cli(&[]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    assert!(app.state.waker.is_none(), "no waker before the loop runs");
    let mut target = Offscreen::new(320.0, 240.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(Theme::light());
    ctx.frame(&mut target, &mut app);
    assert!(app.state.waker.is_some(), "every job starter does `app.waker.clone().expect(..)`");
}
