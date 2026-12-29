//! The batch file list (left panel): paths to open one after another, or to merge.

use cpui::{IconName, Ui};


use crate::app::{BatchFile, Snip};
use crate::commands::Command as Action;
use crate::tr;

pub const WIDTH: f32 = 240.0;

/// `batchLoadPaths`.
pub fn load_paths(app: &mut Snip, new_paths: Vec<std::path::PathBuf>, append: bool) {
    if append {
        let existing: Vec<String> = app.batch_files.iter().map(|f| f.path.clone()).collect();
        let unique: Vec<std::path::PathBuf> = new_paths.into_iter().filter(|p| !existing.iter().any(|e| *e == p.to_string_lossy())).collect();
        if unique.is_empty() {
            return;
        }
        app.selected_batch_files = vec![unique[0].to_string_lossy().into_owned()];
        app.batch_files.extend(unique.iter().cloned().map(batch_file));
    } else {
        if new_paths.is_empty() {
            return;
        }
        app.selected_batch_files = vec![new_paths[0].to_string_lossy().into_owned()];
        app.batch_files = new_paths.iter().cloned().map(batch_file).collect();
    }
}

pub fn batch_file(path: std::path::PathBuf) -> BatchFile {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
    BatchFile { path: path.to_string_lossy().into_owned(), name }
}

/// The path the list marks as open (`openedBatchPath`).
pub fn opened_path(app: &Snip) -> Option<String> {
    app.file.as_ref().map(|f| {
        f.opened_project_path.as_ref().unwrap_or(&f.path).to_string_lossy().into_owned()
    })
}

/// `batchFileJump`.
pub fn jump(app: &mut Snip, direction: i32, also_open: bool, ui: &mut Ui<'_>) {
    if app.batch_files.is_empty() {
        return;
    }
    let current_path = if app.selected_batch_files.is_empty() {
        Some(app.batch_files[0].path.clone())
    } else {
        Some(if direction > 0 { app.selected_batch_files.last().cloned() } else { app.selected_batch_files.first().cloned() }.expect("non-empty"))
    };
    let Some(current_path) = current_path else { return };
    let Some(index) = app.batch_files.iter().position(|f| f.path == current_path) else { return };
    let next = (index as i32 + direction).max(0) as usize;
    let Some(next) = app.batch_files.get(next).map(|f| f.path.clone()) else { return };
    app.selected_batch_files = vec![next.clone()];
    if also_open {
        open_single_file(app, &next, ui);
    }
}

pub fn open_selected(app: &mut Snip, ui: &mut Ui<'_>) {
    if let Some(path) = app.selected_batch_files.first().cloned() {
        open_single_file(app, &path, ui);
    }
}

/// `batchOpenSingleFile`: no-op while working or when already open.
pub fn open_single_file(app: &mut Snip, path: &str, ui: &mut Ui<'_>) {
    if app.working.is_some() || opened_path(app).as_deref() == Some(path) {
        return;
    }
    crate::actions::open_single(app, std::path::PathBuf::from(path), ui);
}

/// `batchListRemoveFile`.
pub fn remove_file(app: &mut Snip, path: &str) {
    if let Some(index) = app.batch_files.iter().position(|f| f.path == path) {
        app.batch_files.remove(index);
        app.selected_batch_files = app.batch_files.get(index).or_else(|| app.batch_files.first()).map(|f| vec![f.path.clone()]).unwrap_or_default();
    }
}

/// `closeBatch`, with the optional confirmation.
pub fn close(app: &mut Snip) {
    if app.cfg.ask_before_close {
        app.dialog = Some(crate::dialogs::Dialog::Confirm {
            title: tr!("Please confirm"),
            description: tr!("Are you sure you want to close the loaded batch of files?"),
            confirm: tr!("Confirm"),
            cancel: tr!("Cancel"),
            action: crate::dialogs::ConfirmAction::CloseBatch,
        });
    } else {
        app.batch_files.clear();
        app.selected_batch_files.clear();
    }
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let count = app.batch_files.len();
    let open = opened_path(app);
    ui.column().w(WIDTH).h_fill().bg(palette.controls_background).border(1.0, palette.gray[6]).gap(4).px(6).py(6).children(|ui| {
        ui.row().w_fill().justify_end().items_center().gap(6).children(|ui| {
            ui.text(format!("{} ({count})", tr!("Batch file list"))).text_sm().w_fill();
            if crate::bottom_bar::icon_click(ui, IconName::Sparkle, tr!("Convert to supported format...")).response().clicked() {
                app.run_command(Action::ConvertFormatBatch, ui);
            }
            if crate::bottom_bar::icon_click(ui, IconName::ListOrdered, tr!("Sort items")).response().clicked() {
                app.batch_sort_descending = Some(!app.batch_sort_descending.unwrap_or(false));
                let desc = app.batch_sort_descending.unwrap_or(false);
                app.batch_files.sort_by(|a, b| natural_cmp(&a.name, &b.name));
                if desc {
                    app.batch_files.reverse();
                }
            }
            if crate::bottom_bar::icon_click(ui, IconName::GitMerge, tr!("Merge/concatenate files...")).text_color(palette.primary_text).response().clicked() {
                app.run_command(crate::commands::Command::BatchOpenSelectedFile, ui);
            }
            if crate::bottom_bar::icon_click(ui, IconName::Close, tr!("Close batch")).response().clicked() {
                close(app);
            }
        });
        ui.scroll().w_fill().h_fill().gap(2).children(|ui| {
            let files = app.batch_files.clone();
            for (i, file) in files.iter().enumerate() {
                let selected = app.selected_batch_files.contains(&file.path);
                let is_open = open.as_deref() == Some(file.path.as_str());
                let style = cpui::Style::row().w_fill().p(4).gap(6).items_center()
                    .bg(if selected { palette.gray[6] } else { palette.controls_background })
                    .rounded(4);
                let (_, response) = ui.container(style).children_with_response(|ui| {
                    ui.icon(IconName::FileVideo).size(16).text_color(if selected { palette.primary_text } else { palette.gray[10] });
                    ui.text(format!("{}. {}", i + 1, file.name)).text_sm().w_fill();
                    if crate::bottom_bar::icon_click(ui, IconName::Close, tr!("Remove")).size(14).text_color(palette.danger).response().clicked() {
                        crate::batch::remove_file(app, &file.path);
                    }
                });
                if response.clicked() {
                    if selected {
                        crate::batch::open_single_file(app, &file.path, ui);
                    } else {
                        app.selected_batch_files = vec![file.path.clone()];
                    }
                    ui.clear_focus();
                }
                if is_open {
                    ui.container(cpui::Style::default().h(1.0).w_fill().bg(palette.primary)).children(|_| {});
                }
                let path = file.path.clone();
                ui.context_menu(&response).children(|ui| {
                    if ui.menu_item(tr!("Remove")).clicked() {
                        crate::batch::remove_file(app, &path);
                    }
                });
            }
        });
    });
}

/// `localeCompare(…, 'en-US', { numeric: true })` for the common cases: digits compare as numbers.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(a_c), Some(b_c)) => {
                if a_c.is_ascii_digit() && b_c.is_ascii_digit() {
                    let num = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| -> u64 {
                        let mut n = 0_u64;
                        while let Some(c) = it.peek().copied() {
                            if !c.is_ascii_digit() {
                                break;
                            }
                            it.next();
                            n = n.saturating_mul(10).saturating_add(c as u64 - '0' as u64);
                        }
                        n
                    };
                    let (an, bn) = (num(&mut ai), num(&mut bi));
                    if an != bn {
                        return an.cmp(&bn);
                    }
                } else {
                    let (la, lb) = (a_c.to_lowercase().next().unwrap_or(a_c), b_c.to_lowercase().next().unwrap_or(b_c));
                    if la != lb {
                        return la.cmp(&lb);
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}
