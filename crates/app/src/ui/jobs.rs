//! Progress and questions of jobs.

use super::{
    dialogs::{self, Leave, describe, field, window},
    icon_button, line, note, online, primary_button, settings_link,
};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    jobs::{Jobs, MOST, Running, target, time},
    theme::{self, palette},
};
use egui::{
    Align, Button, Context, FontId, Frame, Id, Label, Layout, Margin, Rect, RichText, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    jobs::{Action, Answer, Direct, Job, Question, Snapshot, State},
    parts::whole_name,
    sync::Side,
};
use ferro_vfs::{Entry, VPath};

const HEIGHT: f32 = 46.0;

const GAP: f32 = 4.0;

/// How many jobs the panes make room for, and how many lie over them.
fn counts(context: &Context, jobs: &Jobs) -> [usize; 2] {
    let now = time(context);
    let with_room = jobs.list.iter().filter(|running| running.has_room(now));
    let with_room = with_room.count();
    let over = jobs.list.len() - with_room;
    [
        with_room.min(MOST),
        over.min(MOST.saturating_sub(with_room)),
    ]
}

/// Height of the room that the panes make, 0 if there is nothing in it.
pub fn height(context: &Context, jobs: &Jobs) -> f32 {
    counts(context, jobs)[0] as f32 * (HEIGHT + GAP)
}

/// Height of everything that is shown.
pub fn whole_height(context: &Context, jobs: &Jobs) -> f32 {
    counts(context, jobs).iter().sum::<usize>() as f32 * (HEIGHT + GAP)
}

/// Shows the jobs that have not been there for long at the lower end of an area. The last one is
/// at the top, so that nothing jumps when they get room of their own.
pub fn show_over(ui: &mut Ui, area: Rect, jobs: &Jobs) {
    let now = time(ui.ctx());
    let [_, count] = counts(ui.ctx(), jobs);
    let over = jobs.list.iter().filter(|running| !running.has_room(now));
    let mut bottom = area.bottom();
    for running in over.take(count) {
        let place = Rect::from_min_max(
            egui::pos2(area.left(), bottom - HEIGHT),
            egui::pos2(area.right(), bottom),
        );
        bottom -= HEIGHT + GAP;
        let radius = theme::PANE_RADIUS;
        let shadow = ui.visuals().popup_shadow.as_shape(place, radius);
        ui.painter().add(shadow);
        let id = ui.id().with(("job", running.id));
        // The names below it get no clicks.
        ui.interact(place, id, Sense::click_and_drag());
        let mut inside = ui.new_child(UiBuilder::new().max_rect(place).id_salt(id));
        job(&mut inside, running);
        let border = Stroke::new(1.0_f32, palette(ui).border);
        ui.painter()
            .rect_stroke(place, radius, border, StrokeKind::Inside);
    }
}

/// Shows the jobs that the panes make room for.
pub fn show(ui: &mut Ui, jobs: &mut Jobs) {
    let now = time(ui.ctx());
    let mut dismissed = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            for running in jobs.list.iter().rev().filter(|job| job.has_room(now)) {
                if job(ui, running) {
                    dismissed = Some(running.id);
                }
            }
        });
    if let Some(id) = dismissed {
        jobs.list.retain(|running| running.id != id);
    }
}

/// The text for a job, and its picture.
fn kind(action: &Action) -> (&'static str, &'static str) {
    match action {
        Action::Copy(transfer) | Action::Move(transfer) if transfer.to.file().is_some() => {
            (t().packing, icon::BOX_ARROW_DOWN)
        }
        Action::Copy(_) => (t().copying, icon::COPY),
        Action::Move(_) => (t().moving, icon::ARROW_FAT_RIGHT),
        Action::Extract { .. } => (t().extracting, icon::BOX_ARROW_UP),
        Action::Check(_) => (t().testing, icon::SEAL_CHECK),
        Action::Sum { .. } => (t().summing, icon::HASH),
        Action::List(_) => (t().listing, icon::LIST_DASHES),
        Action::Verify(_) => (t().proving, icon::SHIELD_CHECK),
        Action::Split { .. } => (t().splitting, icon::ARROWS_SPLIT),
        Action::Combine { .. } => (t().combining, icon::ARROWS_MERGE),
        Action::Link { .. } => (t().linking, icon::LINK_SIMPLE),
        Action::Trash { .. } => (t().trashing, icon::TRASH),
        Action::Delete { .. } | Action::Purge(_) => (t().deleting, icon::TRASH),
        Action::Restore(_) => (t().restoring, icon::ARROW_COUNTER_CLOCKWISE),
        Action::Change { .. } => (t().changing, icon::SLIDERS_HORIZONTAL),
        Action::Sync { .. } => (t().syncing, icon::ARROWS_CLOCKWISE),
    }
}

/// The text for a job that has ended.
fn done(action: &Action) -> &'static str {
    match action {
        Action::Copy(transfer) | Action::Move(transfer) if transfer.to.file().is_some() => {
            t().packed
        }
        Action::Copy(_) => t().copied,
        Action::Move(_) => t().moved,
        Action::Extract { .. } => t().extracted,
        Action::Split { .. } => t().split_done,
        Action::Combine { .. } => t().combined,
        Action::Link { .. } => t().linked,
        Action::Trash { .. } => t().trashed,
        Action::Delete { .. } | Action::Purge(_) => t().deleted,
        Action::Restore(_) => t().restored,
        Action::Change { .. } => t().changed,
        // Something else tells how these have ended.
        Action::Check(_)
        | Action::Sum { .. }
        | Action::Verify(_)
        | Action::Sync { .. }
        | Action::List(_) => kind(action).0,
    }
}

/// What a job works on.
fn items(action: &Action) -> Vec<VPath> {
    match action {
        Action::Copy(transfer) | Action::Move(transfer) => transfer.items.clone(),
        Action::Trash { items, .. }
        | Action::Delete { items, .. }
        | Action::Change { items, .. }
        | Action::Link { items, .. }
        | Action::Sum { items, .. }
        | Action::Split { items, .. } => items.clone(),
        Action::Combine { items, .. } => {
            let whole = |path: &VPath| Some(path.parent()?.child(whole_name(path.name()?)?));
            let files = items.iter();
            files
                .map(|path| whole(path).unwrap_or_else(|| path.clone()))
                .collect()
        }
        Action::Extract { packages, .. } => {
            let files = packages.iter().filter_map(|package| package.top.file());
            files.map(|file| file.path).collect()
        }
        Action::Check(archives) => {
            let files = archives.iter().filter_map(Location::file);
            files.map(|file| file.path).collect()
        }
        Action::Restore(items) | Action::Purge(items) => {
            items.iter().map(|item| item.original.clone()).collect()
        }
        Action::Sync { .. } => Vec::new(),
        Action::List(list) => vec![list.to.path.clone()],
        Action::Verify(proofs) => {
            let files = proofs.iter();
            files.map(|proof| proof.file().path.clone()).collect()
        }
    }
}

fn title(action: &Action, is_over: bool) -> String {
    if let Action::Sync { plan, .. } = action {
        let places = Side::BOTH.map(|side| format::location(&plan.places[side]));
        return fill(kind(action).0, &[&places[0], &places[1]]);
    }
    let name = |path: &VPath| ferro_vfs::names::display(path.name().unwrap_or("/")).into_owned();
    let names: Vec<_> = items(action).iter().map(name).collect();
    let text = if is_over {
        done(action)
    } else {
        kind(action).0
    };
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
    let is_over = running.end.is_some();
    let skipped = running.end.as_ref().map(|end| end.skipped);
    let skipped = skipped.filter(|skipped| *skipped > 0);
    let is_complete = is_over && skipped.is_none();
    let (symbol, color) = match is_complete {
        true => (icon::CHECK_CIRCLE, p.success),
        false => (kind(&running.job.action).1, p.accent_text),
    };
    let font = FontId::proportional(18.0);
    line(ui, glyph, symbol, font, color, Align::Center);

    let mut buttons = ui.new_child(
        UiBuilder::new()
            .max_rect(inner.with_min_x(inner.right() - 64.0))
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(running.id),
    );
    buttons.spacing_mut().item_spacing.x = 2.0;
    let mut dismissed = false;
    if is_complete {
        // It goes away by itself.
    } else if is_over {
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
    let what = match skipped {
        Some(skipped) => fill(t().skipped, &[&skipped]),
        None => title(&running.job.action, is_over),
    };
    let small = FontId::proportional(12.0);
    let state_text = match state {
        _ if is_complete && progress.bytes_total > 0 => format::size(progress.bytes_total),
        _ if is_over => String::new(),
        _ if paused => t().paused.to_owned(),
        State::Gathering => t().gathering.to_owned(),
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

    if skipped.is_none() {
        let name = progress.current.as_ref().filter(|_| !is_over);
        let name = name.and_then(VPath::name);
        let name = ferro_vfs::names::display(name.unwrap_or_default()).into_owned();
        let (left, right) = second.split_left_right_at_fraction(0.38);
        line(ui, left, &name, small, p.faint, Align::Min);
        let bar = Rect::from_center_size(right.center(), vec2(right.width(), 5.0));
        ui.painter().rect_filled(bar, 2.5, p.raised);
        // Empty files and renaming have nothing to measure.
        let part = match is_over {
            true => 1.0,
            false => progress.fraction().clamp(0.0, 1.0),
        };
        let done = Rect::from_min_size(bar.min, vec2(bar.width() * part, bar.height()));
        let color = match (is_over, paused) {
            (true, _) => p.success,
            (false, true) => p.faint,
            (false, false) => p.accent,
        };
        ui.painter().rect_filled(done, 2.5, color);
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
pub fn question(context: &Context, jobs: &mut Jobs, acts: &mut Vec<Act>) -> bool {
    let waiting = jobs.list.iter_mut().find_map(|running| {
        let question = running.job.snapshot().question?;
        Some((running, question))
    });
    let Some((running, question)) = waiting else {
        return false;
    };
    let id = Id::new(("question", running.id));
    let job = &running.job;
    let reply = match &question {
        Question::Exists {
            source,
            original,
            target,
            path,
            replaceable,
            resumable,
            suggestion,
            taken,
        } => {
            let title = fill(t().exists_title, &[&format::name(target)]);
            let name = running.rename.get_or_insert_with(|| suggestion.clone());
            let for_all = &mut running.for_all;
            window(context, id, 560.0, &title, |ui| {
                versions(ui, job, (original, source), (path, target));
                if !replaceable {
                    note(ui, t().not_replaceable);
                }
                let mut problem = None;
                let mut submitted = false;
                if !*for_all {
                    submitted = field(ui, id.with("name"), t().new_name, name, false, None);
                    if !ferro_core::rename::is_valid(name) {
                        problem = Some(t().invalid_name);
                    } else if taken.has(name) {
                        problem = Some(t().name_taken);
                    }
                }
                if let Some(problem) = problem {
                    super::complaint(ui, problem);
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
                    let keep_both = Button::new(t().keep_both);
                    if ui.add_enabled(problem.is_none(), keep_both).clicked()
                        || (submitted && problem.is_none())
                    {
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
            original,
            target,
            path,
            free,
            fits,
            direct,
        } => {
            let title = fill(t().replace_title, &[&format::name(target)]);
            let for_all = &mut running.for_all;
            window(context, id, 560.0, &title, |ui| {
                versions(ui, job, (original, source), (path, target));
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
                    let shortage = error.shortage.as_deref();
                    jobs.is_put_off |= settings_link(ui, shortage, acts);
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
        Question::NoSpace(shortage) => window(context, id, 460.0, t().no_space_title, |ui| {
            note(ui, format::shortage(shortage));
            jobs.is_put_off |= settings_link(ui, Some(shortage), acts);
            buttons(ui, |ui| {
                ui.button(t().go_on).clicked().then_some(Answer::Retry)
            })
        }),
        Question::OnlineOnly(missing) => window(context, id, 480.0, t().online_only_title, |ui| {
            note(ui, online::question(*missing));
            buttons(ui, |ui| {
                let mut reply = None;
                if primary_button(ui, t().download_files, false).clicked() {
                    reply = Some(Answer::Retry);
                }
                if ui.button(t().leave_files_out).clicked() {
                    reply = Some(Answer::Skip);
                }
                reply
            })
        }),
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

/// Lays out the answers, the main one first, and the way out on the left.
fn buttons(ui: &mut Ui, answers: impl FnOnce(&mut Ui) -> Option<Answer>) -> Option<Reply> {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let stop = ui.button(t().stop_job).clicked().then_some(Reply::Stop);
        let row = ui.available_rect_before_wrap();
        let answer = dialogs::answers(ui, row, answers);
        answer.map(Reply::Answer).or(stop)
    })
    .inner
}

/// Shows what is there and what would replace it side by side.
fn versions(ui: &mut Ui, job: &Job, source: (&VPath, &Entry), target: (&VPath, &Entry)) {
    let (from, to) = match &job.action {
        Action::Copy(transfer) | Action::Move(transfer) => (&transfer.from, &transfer.to),
        Action::Extract { packages, to, .. } => {
            let package = job.snapshot().progress.package;
            (&packages[package].top.fs, to)
        }
        Action::Combine { fs, to, .. } => (fs, to),
        Action::Sync { plan, .. } => {
            let side = Side::BOTH[job.snapshot().progress.package];
            (&plan.places[side.other()].fs, &plan.places[side])
        }
        // Nothing is copied.
        _ => return,
    };
    let sides = [
        (t().existing, &to.fs, target, source.1),
        (t().replacement, from, source, target.1),
    ];
    ui.columns(2, |columns| {
        for (ui, (label, fs, (path, entry), other)) in columns.iter_mut().zip(sides) {
            let folder = path.parent().unwrap_or_else(VPath::root);
            let folder = format::location(&Location::new(fs.clone(), folder));
            version(ui, label, &folder, entry, other);
        }
    });
}

fn version(ui: &mut Ui, label: &str, folder: &str, entry: &Entry, other: &Entry) {
    let p = palette(ui);
    let frame = Frame::new()
        .fill(p.raised)
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::symmetric(14, 10));
    let value = |ui: &mut Ui, text: String, mark: Option<&str>| {
        ui.horizontal(|ui| {
            ui.label(text);
            if let Some(mark) = mark {
                ui.label(RichText::new(mark).color(p.success).size(12.0));
            }
        });
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        note(ui, label);
        ui.add(Label::new(folder).truncate());
        if entry.kind.is_dir_like() {
            value(ui, t().folder.to_owned(), None);
        } else {
            let is_larger = !other.kind.is_dir_like() && entry.size > other.size;
            value(
                ui,
                format::size(entry.size),
                is_larger.then_some(t().larger),
            );
        }
        let time = entry.modified.map(format::time).unwrap_or_default();
        let is_newer = entry.modified > other.modified;
        value(ui, time, is_newer.then_some(t().newer));
    });
}
