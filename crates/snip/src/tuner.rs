//! The value tuner (`ValueTuner`): a slider for one numeric setting. It carries the config key it
//! edits, so it works for every `Control::Tuner` row and writes back through `Config::set_value` —
//! as the value moves, so the setting is live behind the dialog (the waveform's height, say), and
//! closing the dialog keeps it.

use cpui::Ui;

use crate::app::Snip;
use crate::tr;

/// One numeric setting being tuned.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuner {
    pub title: String,
    /// The `configSchema` key (`SettingRow.key`), written with `Config::set_value`.
    pub key: &'static str,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub decimals: usize,
    pub default: f64,
    /// "Precise": the slider's window, 1 % of the range either side of the value when it was
    /// switched on; `None` is the whole range.
    precise: Option<(f64, f64)>,
}

impl Tuner {
    pub fn new(title: String, key: &'static str, value: f64, min: f64, max: f64, decimals: usize, default: f64) -> Self {
        Tuner { title, key, value, min, max, decimals, default, precise: None }
    }

    /// The slider's ends: the precise window, else the whole range.
    fn range(&self) -> (f64, f64) {
        self.precise.unwrap_or((self.min, self.max))
    }
}

/// Draws the dialog when a tuner is open. `true` while it is open (it is an overlay over the
/// settings) or was closed this frame with the value written.
pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) -> bool {
    let Some(mut tuner) = app.tuner.take() else { return false };
    let (mut done, mut reset, mut write) = (false, false, false);
    crate::dialogs::open_dialog_once(app, ui, "tuner");
    ui.dialog("tuner").title(tuner.title.as_str()).children(|ui| {
        let mut precise = tuner.precise.is_some();
        ui.text(format!("{:.*}", tuner.decimals, tuner.value)).mono();
        let (lo, hi) = tuner.range();
        if ui.slider(&mut tuner.value, lo..=hi).w(360.0).changed() {
            // `onChange` sets the setting as the slider moves
            write = true;
        }
        if ui.switch(&mut precise, tr!("Precise")).changed() {
            tuner.precise = if precise {
                // `toggleZoom`: 1 % of the range either side of the value, within the range
                let window = (tuner.max - tuner.min) / 100.0;
                Some(((tuner.value - window).max(tuner.min), (tuner.value + window).min(tuner.max)))
            } else {
                None
            };
        }
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Default")).clicked() {
                reset = true;
            }
            if ui.button(tr!("Done")).primary().clicked() {
                done = true;
            }
        });
    });
    if reset {
        // `handleResetToDefaultClick`: the default value, and the whole range again
        tuner.value = tuner.default;
        tuner.precise = None;
        write = true;
    }
    if write {
        app.cfg.set_value(tuner.key, serde_json::json!(tuner.value));
        app.save_config();
    }
    if done || ui.dialog_dismissed("tuner") {
        // the value is already where it was left
        return write;
    }
    app.tuner = Some(tuner);
    write
}
