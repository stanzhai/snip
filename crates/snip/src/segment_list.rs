//! The segment list (right sidebar): one row per segment, its context menu, and the footer buttons.

use cpui::{IconName, Ui};
use snip_core::segments::Segment;

use crate::app::Snip;
use crate::commands::Command as Action;
use crate::palette::hsl;
use crate::tr;
use crate::video_area::{action_name, action_title};

pub const WIDTH: f32 = 220.0;

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let invert = app.cfg.invert_cut_segments;
    let count = app.segments.cut_segments.len();
    let only_markers = count > 0 && app.segments.cut_segments.iter().all(|s| s.end.is_none());
    let header = if invert {
        Some(tr!("Segments to export:"))
    } else if only_markers {
        Some(tr!("Markers:"))
    } else {
        Some(tr!("Segments to export:"))
    };
    let segments_to_export = app.segments.segments_to_export(app.cfg.segments_to_chapters_only, invert, app.file_duration()).len();
    // Invert mode with nothing between the segments: LosslessCut's warning, the yin-yang icons at `<1>` and `<3>`
    let invert_notice = (segments_to_export == 0 && invert).then(|| crate::i18n::trans_parts(&tr!("You have enabled the \"invert segments\" mode <1></1> which will cut away selected segments instead of keeping them. But there is no space between any segments, or at least two segments are overlapping. This would not produce any output. Either make room between segments or click the Yinyang <3></3> symbol below to disable this mode. Alternatively you may combine overlapping segments from the menu.")));
    let header_text = if segments_to_export == 0 && !invert { tr!("No segments to export.") } else { header.unwrap_or_default() };

    ui.column().w(WIDTH).h_fill().bg(palette.controls_background).border(1.0, palette.gray[6]).gap(4).children(|ui| {
        if let Some(parts) = &invert_notice {
            ui.flow().w_fill().px(8).py(6).gap(4).children(|ui| {
                for (tag, part) in parts {
                    if tag.is_some() {
                        ui.icon(IconName::Contrast).size(14).text_color(palette.danger);
                    } else {
                        ui.text(part.as_str()).text_sm();
                    }
                }
            });
        }
        ui.row().w_fill().px(8).py(6).items_center().children(|ui| {
            ui.text(header_text.as_str()).text_sm().w_fill();
            if crate::bottom_bar::icon_click(ui, IconName::Close, tr!("Close sidebar"), 16.0, None).clicked() {
                app.view.show_right_bar = false;
            }
        });

        let current = app.segments.current_seg_index_safe();
        ui.scroll().w_fill().h_fill().px(4).gap(4).children(|ui| {
            // A row's context menu can remove segments (and so shrink the list) while this loop is
            // still running on the count from the start of the frame: skip what is no longer there.
            for index in 0..count {
                let Some(seg_id) = app.segments.cut_segments.get(index).map(|s| s.seg_id.clone()) else { break };
                ui.key(seg_id, |ui| {
                    draw_row(app, ui, index, index == current, invert);
                });
            }
        });

        ui.separator();
        draw_footer(app, ui, current);
    });
}

fn draw_row(app: &mut Snip, ui: &mut Ui<'_>, index: usize, is_current: bool, invert: bool) {
    let palette = app.palette();
    let Some(seg) = app.segments.cut_segments.get(index).cloned() else { return };
    let color = palette.seg_color(seg.seg_color_index, app.cfg.prefer_strong_colors);
    let start = app.format_timecode(seg.start + app.start_time_offset, false, false);
    let end = seg.end.map(|e| app.format_timecode(e + app.start_time_offset, false, false));
    let dimmed = !seg.selected && !invert;
    let row_style = cpui::Style::row().w_fill().p(5).gap(6).items_center()
        .bg(palette.gray[0])
        .border(1.0, if is_current { palette.gray[9] } else { palette.gray[0] })
        .rounded(5.0);
    let row_style = if dimmed { row_style.opacity(0.5) } else { row_style };
    let (_, response) = ui.container(row_style).children_with_response(|ui| {
        // Badge or (inverted) save icon.
        let badge = hsl(color, |_, s, _| (s * 0.75, if palette.dark { 35.0 } else { 55.0 }));
        ui.container(cpui::Style::default().w(20).h(18).rounded(4.0).bg(badge)).center().children(|ui| {
            ui.text(format!("{}", index + 1)).text_size(10.0).text_color(cpui::Color::hex(0xffffff));
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(match &end {
                Some(end) => format!("{start} - {end}"),
                None => start.clone(),
            }).text_sm().mono().text_color(palette.primary_text);
            if !seg.name.is_empty() {
                ui.text(seg.name.as_str()).text_sm().text_color(palette.primary_text);
            }
            if let Some(tags) = &seg.tags {
                if !tags.is_empty() {
                    let chips: Vec<String> = tags.iter().map(|(k, v)| format!("{k}:{v}")).collect();
                    ui.text(chips.join("  ")).text_sm().muted();
                }
            }
            if let Some(end) = seg.end {
                let duration = app.format_timecode(end - seg.start, true, false);
                ui.text(tr!("Duration {{duration}}", duration = duration)).text_sm().muted();
            }
        });
        if !invert {
            let icon = if seg.selected { IconName::Circle } else { IconName::Check };
            if crate::bottom_bar::icon_click(ui, icon, tr!("Toggle segment selected"), 16.0, Some(palette.gray[11])).clicked() {
                app.segments.toggle_segment_selected(&seg.seg_id);
            }
        }
    });
    if response.clicked() && !invert {
        app.segments.current_seg_index = index;
    }
    if response.double_clicked() && !invert {
        app.seek_abs(Some(seg.start));
    }
    if !invert {
        ui.context_menu(&response).children(|ui| draw_context_menu(app, ui, index));
    }
    let _ = start;
    let _ = Segment::default();
}

fn menu_item(app: &mut Snip, ui: &mut Ui<'_>, label: String, run: impl FnOnce(&mut Snip)) {
    if ui.menu_item(label).clicked() {
        run(app);
    }
}

fn draw_context_menu(app: &mut Snip, ui: &mut Ui<'_>, index: usize) {
    let Some(seg) = app.segments.cut_segments.get(index).cloned() else { return };
    menu_item(app, ui, tr!("Jump to start time"), |app| app.seek_abs(Some(seg.start)));
    if seg.end.is_some() {
        menu_item(app, ui, tr!("Jump to end time"), |app| app.seek_abs(seg.end));
    }
    ui.menu_separator();
    menu_item(app, ui, tr!("Add segment"), |app| {
        if app.check_file_opened() {
            app.segments.add_segment(app.relevant_time(), app.file_duration(), app.cfg.simple_mode);
        }
    });
    menu_item(app, ui, tr!("Label segment"), |app| crate::actions::label_segment_dialog(app, index));
    menu_item(app, ui, tr!("Remove segment"), |app| app.segments.remove_segment(index, true));
    menu_item(app, ui, tr!("Duplicate segment"), |app| app.segments.duplicate_segment(&seg));
    ui.menu_separator();
    menu_item(app, ui, tr!("Select only this segment"), |app| app.segments.select_only_segment(&seg.seg_id));
    menu_item(app, ui, tr!("Select all segments"), |app| app.segments.select_all_segments());
    menu_item(app, ui, tr!("Deselect all segments"), |app| app.segments.deselect_all_segments());
    menu_item(app, ui, tr!("Select all markers"), |app| app.segments.select_all_markers());
    menu_item(app, ui, tr!("Select segments by label"), |app| crate::actions::select_by_label_dialog(app, Some(seg.name.clone())));
    menu_item(app, ui, tr!("Select segments by expression"), |app| crate::actions::expression_dialog(app, crate::dialogs::ExprKind::Select));
    menu_item(app, ui, tr!("Invert selected segments"), |app| app.segments.invert_selected_segments());
    ui.menu_separator();
    menu_item(app, ui, tr!("Label selected segments"), |app| crate::actions::label_selected_dialog(app));
    menu_item(app, ui, tr!("Edit segments by expression"), |app| crate::actions::expression_dialog(app, crate::dialogs::ExprKind::Mutate));
    menu_item(app, ui, tr!("Extract frames from selected segments as image files"), |app| crate::actions::extract_frames(app, false));
    menu_item(app, ui, tr!("Remove selected segments"), |app| app.segments.remove_selected_segments());
    ui.menu_separator();
    menu_item(app, ui, tr!("Change segment order"), |app| crate::actions::change_order_dialog(app, index));
    menu_item(app, ui, tr!("Increase segment order"), |app| app.segments.update_seg_order(index, index + 1));
    menu_item(app, ui, tr!("Decrease segment order"), |app| app.segments.update_seg_order(index, index.saturating_sub(1)));
    ui.menu_separator();
    menu_item(app, ui, tr!("Segment tags"), |app| crate::actions::edit_tags_dialog(app, index));
    menu_item(app, ui, tr!("Extract segment frames as image files"), |app| crate::actions::extract_frames_for(app, Some(index)));
}

fn footer_button(app: &mut Snip, ui: &mut Ui<'_>, icon: IconName, title: String, color: cpui::Color, enabled: bool) -> bool {
    let button = crate::bottom_bar::icon_click(ui, icon, title.clone(), 16.0, Some(if enabled { color } else { app.palette().gray[6] }));
    button.clicked() && enabled
}

fn draw_footer(app: &mut Snip, ui: &mut Ui<'_>, current: usize) {
    let palette = app.palette();
    let count = app.segments.cut_segments.len();
    let cur = app.segments.current_cut_seg().cloned();
    let cur_color = cur.as_ref().map(|s| palette.seg_color(s.seg_color_index, app.cfg.prefer_strong_colors)).unwrap_or(palette.gray[9]);
    let next_color = app.segments.cut_segments.get(current + 1).map(|s| palette.seg_color(s.seg_color_index, app.cfg.prefer_strong_colors)).unwrap_or(palette.gray[9]);
    ui.row().w_fill().justify_center().gap(6).py(4).children(|ui| {
        if footer_button(app, ui, IconName::Plus, tr!("Add segment"), next_color, true) {
            app.run_command(Action::AddSegment, ui);
        }
        if footer_button(app, ui, IconName::Minus, tr!("Remove cutpoint from segment {{segmentNumber}}", segmentNumber = current + 1), cur_color, cur.is_some()) {
            app.segments.remove_current_segment(false);
        }
        if !app.cfg.simple_mode {
            if footer_button(app, ui, IconName::ListOrdered, tr!("Change segment order"), palette.gray[11], count >= 2) {
                crate::actions::change_order_dialog(app, app.segments.current_seg_index_safe());
            }
            if footer_button(app, ui, IconName::Tag, tr!("Label segment"), palette.gray[11], cur.is_some()) {
                crate::actions::label_segment_dialog(app, app.segments.current_seg_index_safe());
            }
            if footer_button(app, ui, IconName::Scissors, tr!("Split segment at cursor"), palette.gray[11], !app.segments.find_segments_at_cursor(app.relevant_time()).is_empty()) {
                if let Err(e) = app.segments.split_current_segment(app.relevant_time()) {
                    app.toast(crate::app::Toast::Error(e.0));
                }
            }
            if footer_button(app, ui, IconName::Circle, tr!("Invert segment selection"), palette.gray[8], true) {
                app.segments.invert_selected_segments();
            }
        }
    });
    let total: f64 = app.segments.selected_segments().iter().map(|s| s.end - s.start).sum();
    ui.row().w_fill().px(8).pb(6).gap(4).children(|ui| {
        ui.text(tr!("Segments total:")).text_sm();
        ui.text(app.format_timecode(total, true, false)).text_sm().mono();
    });
    let _ = action_name(Action::AddSegment);
    let _ = action_title(app, Action::AddSegment);
}

/// The segment tags editor (`Edit segment tags`).
pub fn draw_tags(app: &mut Snip, ui: &mut Ui<'_>) {
    use crate::dialogs::Dialog;
    let Some(Dialog::SegmentTags { index, tags }) = app.dialog.take() else { return };
    let mut tags = tags;
    let title = tr!("Edit segment tags");
    let mut save = false;
    ui.dialog("segment-tags").title(title).children(|ui| {
        let mut remove: Option<usize> = None;
        for (i, (key, value)) in tags.iter_mut().enumerate() {
            ui.key(i, |ui| {
                ui.row().gap(6).items_center().children(|ui| {
                    ui.text_input(key).placeholder(tr!("Name")).w(90.0);
                    ui.text_input(value).placeholder(tr!("Value")).w_fill();
                    if crate::bottom_bar::icon_click(ui, IconName::Close, tr!("Remove"), 16.0, None).clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            if i < tags.len() {
                tags.remove(i);
            }
        }
        if ui.button(tr!("Add segment tag")).outline().clicked() {
            tags.push((String::new(), String::new()));
        }
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Save")).primary().clicked() {
                save = true;
            }
        });
    });
    if save {
        let map = tags.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        app.segments.set_segment_tags(index, map, app.file_duration());
    } else if !ui.dialog_dismissed("segment-tags") {
        app.dialog = Some(Dialog::SegmentTags { index, tags });
    }
}
