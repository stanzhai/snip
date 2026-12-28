//! The value tuner (`ValueTuner`): a slider for one numeric setting.

use cpui::Ui;

use crate::app::Snip;
use crate::tr;

/// One numeric setting being tuned.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuner {
    pub title: String,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub decimals: usize,
    pub default: f64,
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(tuner) = app.tuner.as_mut() else { return };
    let title = tuner.title.clone();
    let (decimals, default) = (tuner.decimals, tuner.default);
    let mut done = false;
    let mut reset = false;
    ui.dialog("tuner").title(title.as_str()).children(|ui| {
        let Some(tuner) = app.tuner.as_mut() else { return };
        ui.text(format!("{:.*}", decimals, tuner.value)).mono();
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
            tuner.value = default;
        }
    }
    if done || ui.dialog_dismissed("tuner") {
        let value = app.tuner.take().map(|t| t.value);
        if let (Some(value), true) = (value, done) {
            // The settings dialog applies the value under the tuner's title.
            let title = title.clone();
            let cfg = &mut app.cfg;
            if title == tr!("Timeline trackpad/wheel sensitivity") {
                cfg.wheel_sensitivity = value;
            } else if title == tr!("Timeline keyboard seek interval") {
                cfg.keyboard_normal_seek_speed = value;
            } else if title == tr!("Timeline keyboard seek interval (longer)") {
                cfg.keyboard_seek_speed2 = value;
            } else if title == tr!("Timeline keyboard seek interval (longest)") {
                cfg.keyboard_seek_speed3 = value;
            } else {
                cfg.keyboard_seek_acc_factor = value;
            }
            app.save_config();
        }
    }
}
