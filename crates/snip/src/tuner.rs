//! The value tuner (`ValueTuner`): a slider for one numeric setting. It carries the config key it
//! edits, so it works for every `Control::Tuner` row and writes back through `Config::set_value`.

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
}

/// Draws the dialog when a tuner is open. `true` while it is open (it is an overlay over the settings).
pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) -> bool {
    if app.tuner.is_none() {
        return false;
    }
    let title = app.tuner.as_ref().map(|t| t.title.clone()).unwrap_or_default();
    let mut done = false;
    let mut reset = false;
    crate::dialogs::open_dialog_once(app, ui, "tuner");
    ui.dialog("tuner").title(title.as_str()).children(|ui| {
        let Some(tuner) = app.tuner.as_mut() else { return };
        ui.text(format!("{:.*}", tuner.decimals, tuner.value)).mono();
        ui.slider(&mut tuner.value, tuner.min..=tuner.max).w(360.0);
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
        if let Some(tuner) = app.tuner.as_mut() {
            tuner.value = tuner.default;
        }
    }
    if done || ui.dialog_dismissed("tuner") {
        if let Some(tuner) = app.tuner.take() {
            if done {
                app.cfg.set_value(tuner.key, serde_json::json!(tuner.value));
                app.save_config();
            }
        }
    }
    true
}
