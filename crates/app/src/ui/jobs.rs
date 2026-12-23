//! Progress and questions of jobs.

use super::{
    dialogs::{Leave, describe, field, window},
    icon_button, line, note, primary_button,
};
use crate::{
    format,
    i18n::{fill, t},
    jobs::{Jobs, Running, target},
    theme::{self, palette},
};
use egui::{
    Align, Context, FontId, Frame, Grid, Id, Layout, Margin, Rect, RichText, Sense, Ui, UiBuilder,
    Vec2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::jobs::{Action, Answer, Direct, Question, Snapshot, State};
use ferro_vfs::{Entry, VPath};
use std::time::Duration;

const HEIGHT: f32 = 46.0;

/// Whether a job is worth a place on the screen. Most are over in no time.
fn is_shown(running: &Running) -> bool {
    running.skipped.is_some() || running.job.started.elapsed() > Duration::from_millis(400)
}

/// Height of the list, 0 if there is nothing to show.
pub fn height(jobs: &Jobs) -> f32 {
    let count = jobs.list.iter().filter(|running| is_shown(running)).count();
    count.min(4) as f32 * (HEIGHT + 4.0)
}

pub fn show(ui: &mut Ui, jobs: &mut Jobs) {
    let mut dismissed = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for running in jobs.list.iter().filter(|running| is_shown(running)) {
                if job(ui, running) {
                    dismissed = Some(running.id);
                }
            }
        });
    if let Some(id) = dismissed {
        jobs.list.retain(|running| running.id != id);
    }
}

fn items(action: &Action) -> (&[VPath], &'static str, &'static str) {
    match action {
        Action::Copy(transfer) => (&transfer.items, t().copying, icon::COPY),
        Action::Move(transfer) => (&transfer.items, t().moving, icon::ARROW_FAT_RIGHT),
        Action::Trash { items, .. } => (items, t().trashing, icon::TRASH),
        Action::Delete { items, .. } => (items, t().deleting, icon::TRASH),
    }
}

fn title(action: &Action) -> String {
    let (items, text, _) = items(action);
    let name = |path: &VPath| ferro_vfs::names::display(path.name().unwrap_or("/")).into_owned();
    let names: Vec<_> = items.iter().map(name).collect();
    fill(
        text,
        &[&describe(&names), &target(action).unwrap_or_default()],
    )
}

/// Draws one job. Returns whether the user has seen the result.
fn job(ui: &mut Ui, running: &Running) -> bool {
    let p = palette(ui);
    let Snapshot {
        state,
        paused,
        progress,
        ..
    } = running.job.snapshot();
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    ui.painter()
        .rect_filled(area, theme::PANE_RADIUS, p.surface);
    let inner = area.shrink2(vec2(14.0, 6.0));

    let glyph = Rect::from_min_size(inner.min, vec2(20.0, inner.height()));
    let symbol = items(&running.job.action).2;
    line(
        ui,
        glyph,
        symbol,
        FontId::proportional(18.0),
        p.accent_text,
        Align::Center,
    );

    let mut buttons = ui.new_child(
        UiBuilder::new()
            .max_rect(inner.with_min_x(inner.right() - 64.0))
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(running.id),
    );
    buttons.spacing_mut().item_spacing.x = 2.0;
    let mut dismissed = false;
    if running.skipped.is_some() {
        dismissed = icon_button(&mut buttons, icon::X, t().close, 28.0).clicked();
    } else {
        if icon_button(&mut buttons, icon::X, t().stop_job, 28.0).clicked() {
            running.job.cancel();
        }
        let (symbol, label) = if paused {
            (icon::PLAY, t().resume)
        } else {
            (icon::PAUSE, t().pause)
        };
        if icon_button(&mut buttons, symbol, label, 28.0).clicked() {
            running.job.set_paused(!paused);
        }
    }

    let text = Rect::from_min_max(inner.min + vec2(32.0, 0.0), inner.max - vec2(74.0, 0.0));
    let (first, second) = text.split_top_bottom_at_y(text.top() + 18.0);
    let what = if let Some(skipped) = running.skipped {
        fill(t().skipped, &[&skipped])
    } else {
        title(&running.job.action)
    };
    let small = FontId::proportional(12.0);
    let state_text = match state {
        _ if running.skipped.is_some() => String::new(),
        _ if paused => t().paused.to_owned(),
        State::Queued => t().queued.to_owned(),
        State::Scanning => t().scanning.to_owned(),
        State::Finishing => t().finishing.to_owned(),
        _ if progress.bytes_total > 0 => {
            let mut parts = vec![fill(
                t().of,
                &[
                    &format::size(progress.bytes_done),
                    &format::size(progress.bytes_total),
                ],
            )];
            if progress.speed >= 1.0 {
                parts.push(format!("{}/s", format::size(progress.speed as u64)));
            }
            if let Some(left) = progress.time_left() {
                parts.push(fill(t().time_left, &[&format::duration(left.as_secs())]));
            }
            if progress.is_checking {
                parts.insert(0, t().verifying.to_owned());
            }
            parts.join(" · ")
        }
        _ => fill(t().of, &[&progress.items_done, &progress.items_total]),
    };
    let info = line(ui, first, &state_text, small.clone(), p.dim, Align::Max);
    let first = first.with_max_x(info.left() - 12.0);
    line(ui, first, &what, theme::medium(13.0), p.text, Align::Min);

    if running.skipped.is_none() {
        let name = progress.current.as_ref().and_then(VPath::name);
        let name = ferro_vfs::names::display(name.unwrap_or_default()).into_owned();
        let (left, right) = second.split_left_right_at_fraction(0.38);
        line(ui, left, &name, small, p.faint, Align::Min);
        let bar = Rect::from_center_size(right.center(), vec2(right.width(), 5.0));
        ui.painter().rect_filled(bar, 2.5, p.raised);
        let part = progress.fraction().clamp(0.0, 1.0);
        let done = Rect::from_min_size(bar.min, vec2(bar.width() * part, bar.height()));
        ui.painter()
            .rect_filled(done, 2.5, if paused { p.faint } else { p.accent });
    }
    dismissed
}

enum Reply {
    Answer(Answer),
    Stop,
}

impl Leave for Reply {
    /// Escape decides nothing here, because every answer has consequences.
    fn leave() -> Option<Self> {
        None
    }
}

/// Asks what a job wants to know. Returns whether there was a question.
pub fn question(context: &Context, jobs: &mut Jobs) -> bool {
    let waiting = jobs.list.iter_mut().find_map(|running| {
        let question = running.job.snapshot().question?;
        Some((running, question))
    });
    let Some((running, question)) = waiting else {
        return false;
    };
    let id = Id::new(("question", running.id));
    let reply = match &question {
        Question::Exists {
            source,
            target,
            path,
            replaceable,
            resumable,
            suggestion,
        } => {
            let title = fill(t().exists_title, &[&format::name(target)]);
            let name = running.rename.get_or_insert_with(|| suggestion.clone());
            let for_all = &mut running.for_all;
            window(context, id, 560.0, &title, |ui| {
                note(ui, ferro_vfs::names::display(path.as_str()));
                versions(ui, source, target);
                if !replaceable {
                    note(ui, t().not_replaceable);
                }
                if !*for_all {
                    field(ui, id.with("name"), t().new_name, name, false, None);
                }
                ui.checkbox(for_all, t().for_all);
                ui.add_space(6.0);
                buttons(ui, |ui| {
                    let mut reply = None;
                    if *replaceable {
                        if primary_button(ui, t().overwrite, true).clicked() {
                            reply = Some(if *for_all {
                                Answer::OverwriteAll
                            } else {
                                Answer::Overwrite
                            });
                        }
                        if *for_all && ui.button(t().overwrite_older).clicked() {
                            reply = Some(Answer::OverwriteOlder);
                        }
                    }
                    if *resumable {
                        let (hint, answer) = if *for_all {
                            (t().add_missing_all_hint, Answer::ResumeAll)
                        } else {
                            (t().add_missing_hint, Answer::Resume)
                        };
                        if ui.button(t().add_missing).on_hover_text(hint).clicked() {
                            reply = Some(answer);
                        }
                    }
                    if ui.button(t().keep_both).clicked() {
                        reply = Some(if *for_all {
                            Answer::RenameAll
                        } else {
                            Answer::Rename(name.clone())
                        });
                    }
                    if ui.button(t().skip).clicked() {
                        reply = Some(if *for_all {
                            Answer::SkipAll
                        } else {
                            Answer::Skip
                        });
                    }
                    reply
                })
            })
        }
        Question::Replace {
            source,
            target,
            path,
            free,
            fits,
            direct,
        } => {
            let title = fill(t().replace_title, &[&format::name(target)]);
            let for_all = &mut running.for_all;
            window(context, id, 560.0, &title, |ui| {
                note(ui, ferro_vfs::names::display(path.as_str()));
                versions(ui, source, target);
                if let Some(free) = free.filter(|_| !fits) {
                    let sizes = [format::size(source.size), format::size(free)];
                    let text = fill(t().no_space_note, &[&sizes[0], &sizes[1]]);
                    super::complaint(ui, &text);
                }
                note(ui, t().safely_note);
                note(
                    ui,
                    match direct {
                        Direct::Possible => t().directly_note,
                        Direct::NoSpace => t().directly_no_space,
                        Direct::Unsafe => t().directly_unsafe,
                    },
                );
                ui.checkbox(for_all, t().for_all_such);
                buttons(ui, |ui| {
                    let choose = |one, all| Some(if *for_all { all } else { one });
                    let mut reply = None;
                    if primary_button(ui, t().safely, false).clicked() {
                        reply = choose(Answer::Safely, Answer::SafelyAll);
                    }
                    let is_possible = *direct == Direct::Possible;
                    if is_possible && ui.button(t().directly).clicked() {
                        reply = choose(Answer::Directly, Answer::DirectlyAll);
                    }
                    if !fits && ui.button(t().check_again).clicked() {
                        reply = Some(Answer::Retry);
                    }
                    if ui.button(t().skip).clicked() {
                        reply = choose(Answer::Skip, Answer::SkipAll);
                    }
                    reply
                })
            })
        }
        Question::Failed { path, error, done } => {
            let name = ferro_vfs::names::display(path.name().unwrap_or("/"));
            let for_all = &mut running.for_all;
            window(
                context,
                id,
                480.0,
                &fill(t().failed_title, &[&name]),
                |ui| {
                    super::complaint(ui, &format::error(error));
                    note(ui, ferro_vfs::names::display(path.as_str()));
                    if *done > 0 {
                        note(ui, fill(t().done_so_far, &[&format::size(*done)]));
                    }
                    ui.checkbox(for_all, t().skip_all);
                    buttons(ui, |ui| {
                        let mut reply = None;
                        if primary_button(ui, t().retry, false).clicked() {
                            reply = Some(Answer::Retry);
                        }
                        if ui.button(t().skip).clicked() {
                            reply = Some(if *for_all {
                                Answer::SkipAll
                            } else {
                                Answer::Skip
                            });
                        }
                        reply
                    })
                },
            )
        }
        Question::IntoItself { path } => {
            let name = ferro_vfs::names::display(path.name().unwrap_or("/"));
            window(
                context,
                id,
                460.0,
                &fill(t().into_itself_title, &[&name]),
                |ui| {
                    buttons(ui, |ui| {
                        ui.button(t().skip).clicked().then_some(Answer::Skip)
                    })
                },
            )
        }
        Question::NoSpace { needed, free } => {
            window(context, id, 460.0, t().no_space_title, |ui| {
                let sizes = [&format::size(*needed), &format::size(*free)];
                note(ui, fill(t().no_space_note, &[sizes[0], sizes[1]]));
                buttons(ui, |ui| {
                    ui.button(t().go_on).clicked().then_some(Answer::Retry)
                })
            })
        }
    };
    if let Some(reply) = reply {
        running.rename = None;
        running.for_all = false;
        match reply {
            Reply::Answer(answer) => running.job.answer(answer),
            Reply::Stop => running.job.cancel(),
        }
        context.request_repaint();
    }
    true
}

/// Lays out the answers, and the way out on the left.
fn buttons(ui: &mut Ui, answers: impl FnOnce(&mut Ui) -> Option<Answer>) -> Option<Reply> {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let stop = ui.button(t().stop_job).clicked().then_some(Reply::Stop);
        let layout = Layout::right_to_left(Align::Center);
        let answer = ui.with_layout(layout, answers).inner;
        answer.map(Reply::Answer).or(stop)
    })
    .inner
}

/// Compares what is there with what would replace it.
fn versions(ui: &mut Ui, source: &Entry, target: &Entry) {
    let p = palette(ui);
    let frame = Frame::new()
        .fill(p.raised)
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::symmetric(14, 10));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        Grid::new("versions")
            .num_columns(4)
            .spacing(Vec2::new(24.0, 6.0))
            .show(ui, |ui| {
                for (label, entry, other) in [
                    (t().existing, target, source),
                    (t().replacement, source, target),
                ] {
                    note(ui, label);
                    ui.label(if entry.kind.is_dir_like() {
                        t().folder.to_owned()
                    } else {
                        format::size(entry.size)
                    });
                    ui.label(entry.modified.map(format::time).unwrap_or_default());
                    if entry.modified > other.modified {
                        ui.label(RichText::new(t().newer).color(p.success).size(12.0));
                    }
                    ui.end_row();
                }
            });
    });
}
