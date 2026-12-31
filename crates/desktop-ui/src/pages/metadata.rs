use crate::grid::{Fit, Grid, Order, View, table};
use crate::material::{Button, dialog_actions, dialog_surface, dialog_title, text_field};
use crate::pages::duplicates::follow;
use crate::services;
use crate::text;
use crate::widgets::{Page, Tone, a_folder, announce_saved, choice, empty, note, pick, rest, save_as, setting, some_files, status, tight};
use application::{CorrectionPlan, HubError, Progress};
use chrono::NaiveDateTime;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, TableState};
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use media_engine::{Correction, LocalMetadata, Privacy, audit};
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Metadata {
    reading: Option<Arc<Progress>>,
    files: Entity<TableState<Grid<LocalMetadata>>>,
}

fn issues(row: &LocalMetadata) -> String {
    audit(row).into_iter().map(text::code).collect::<Vec<_>>().join("; ")
}

fn when(at: Option<NaiveDateTime>) -> String {
    at.map(|at| text::capture_date(at.and_utc().timestamp_millis(), 0)).unwrap_or_default()
}

fn view() -> View<LocalMetadata> {
    let column = |key: &'static str, width: f32| Column::new(key, text::dynamic("column", key)).width(px(width)).sortable();
    View {
        columns: vec![
            column("name", 180.),
            column("taken", 140.),
            column("issues", 200.),
            column("camera", 180.),
            column("place", 160.),
            column("dimensions", 110.),
            column("size", 90.),
            column("folder", 200.),
        ],
        fit: Fit { wide: &[0, 2, 7], leave: &[4, 5, 3, 7, 6, 1, 2], stay: &[], named: &[] },
        key: |row| row.path.to_string_lossy().into_owned(),
        text: |row, column| match column {
            0 => row.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            1 => when(row.taken_at),
            2 => issues(row),
            3 => [row.camera_make.as_deref(), row.camera_model.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "),
            4 => row.latitude.zip(row.longitude).map(|(a, b)| format!("{a:.5}, {b:.5}")).unwrap_or_default(),
            5 => row.width.zip(row.height).map(|(w, h)| format!("{w} × {h}")).unwrap_or_default(),
            6 => text::bytes(row.size),
            _ => row.path.parent().map(|folder| folder.display().to_string()).unwrap_or_default(),
        },
        order: Some(|row, column| match column {
            0 => Order::Text(row.path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default()),
            1 => Order::Number(row.taken_at.map_or(i64::MIN, |at| at.and_utc().timestamp())),
            2 => Order::Text(issues(row)),
            3 => Order::Text(row.camera_model.clone().unwrap_or_default()),
            4 => Order::Number(row.latitude.map_or(i64::MIN, |a| (a * 1e5) as i64)),
            5 => Order::Number(i64::from(row.width.unwrap_or(0)) * i64::from(row.height.unwrap_or(0))),
            6 => Order::Number(row.size as i64),
            _ => Order::Text(row.path.to_string_lossy().to_lowercase()),
        }),
        mark: None,
        draw: Some(|row, column, _, cx| {
            let words = Some(issues(row)).filter(|words| column == 2 && !words.is_empty())?;
            let icon = Icon::new(Tone::Warning.icon()).small().text_color(Tone::Warning.color(cx));
            Some(h_flex().gap(px(4.)).child(icon).child(div().truncate().child(words)).into_any_element())
        }),
    }
}

impl Metadata {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, _| {
            if let Some(progress) = &this.reading {
                progress.stop();
            }
        })
        .detach();
        let files = Grid::new(view(), "").checkable().menu(|row: &LocalMetadata, menu, _, _| {
            let (open, reveal) = (row.path.clone(), row.path.clone());
            menu.item(
                gpui_kit::component::menu::PopupMenuItem::new(t!("common.open").into_owned())
                    .on_click(move |_, _, cx| cx.open_with_system(&open)),
            )
            .item(
                gpui_kit::component::menu::PopupMenuItem::new(t!("common.open_folder").into_owned())
                    .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
            )
        });
        Self { reading: None, files: files.build(window, cx) }
    }

    fn read(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let progress = Arc::new(Progress::default());
        self.reading = Some(progress.clone());
        follow(&progress, window, cx);
        services::run(
            window,
            cx,
            |hub| async move { hub.read_local_metadata(paths, progress).await },
            |this, result, window, cx| {
                this.reading = None;
                match result {
                    Ok(rows) => this.files.update(cx, |grid, cx| {
                        grid.delegate_mut().set_rows(rows);
                        cx.notify();
                    }),
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn chosen(&self, cx: &App) -> Vec<PathBuf> {
        self.files.read(cx).delegate().checked_rows().map(|row| row.path.clone()).collect()
    }

    fn report(written: usize, refused: Vec<(PathBuf, &'static str)>, window: &mut Window, cx: &mut App) {
        let done = text::counted(&t!("metadata.written", n = text::count(written as u64)));
        if refused.is_empty() {
            return window.push_notification(Notification::success(done), cx);
        }
        window.open_dialog(cx, move |dialog, _, cx| {
            let rows = refused
                .iter()
                .take(200)
                .map(|(path, code)| v_flex().child(div().truncate().child(path.display().to_string())).child(note(text::code(code), cx)));
            let list = v_flex().id("refused").gap(px(8.)).max_h(px(360.)).overflow_y_scroll().children(rows);
            let summary = status(
                Tone::Warning,
                format!("{done} {}", text::counted(&t!("metadata.refused", n = text::count(refused.len() as u64)))),
                cx,
            );
            dialog_surface(dialog, cx)
                .title(dialog_title(t!("metadata.result").into_owned()))
                .w(px(560.))
                .child(v_flex().gap(px(12.)).child(summary).child(list))
        });
    }

    fn write(&mut self, plan: CorrectionPlan, window: &mut Window, cx: &mut Context<Self>) {
        pick(a_folder(), window, cx, move |this, mut folders, window, cx| {
            let (Some(folder), files) = (folders.pop(), this.chosen(cx)) else { return };
            services::run(
                window,
                cx,
                |hub| async move { hub.write_corrections(files, folder, plan).await },
                |_, result, window, cx| match result {
                    Ok(outcome) => Self::report(outcome.written.len(), outcome.refused, window, cx),
                    Err(error) => services::show_error(&error, window, cx),
                },
            );
        });
    }

    fn share(&mut self, privacy: Privacy, window: &mut Window, cx: &mut Context<Self>) {
        pick(a_folder(), window, cx, move |this, mut folders, window, cx| {
            let (Some(folder), files) = (folders.pop(), this.chosen(cx)) else { return };
            services::run(
                window,
                cx,
                |hub| async move { hub.share_copies(files, folder, privacy).await },
                |_, result, window, cx| match result {
                    Ok(outcome) => Self::report(outcome.written.len(), outcome.refused, window, cx),
                    Err(error) => services::show_error(&error, window, cx),
                },
            );
        });
    }

    fn ask_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|_| ShareForm { privacy: Privacy::default() });
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (chosen, view) = (form.clone(), view.clone());
            dialog_surface(dialog, cx)
                .title(dialog_title(t!("metadata.share").into_owned()))
                .w(px(560.))
                .child(form.clone())
                .footer(dialog_actions(t!("metadata.write").into_owned(), false))
                .on_ok(move |_, window, cx| {
                    let privacy = chosen.read(cx).privacy;
                    let _ = view.update(cx, |this, cx| this.share(privacy, window, cx));
                    true
                })
        });
    }

    fn ask_correction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| CorrectionForm::new(window, cx));
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (chosen, view) = (form.clone(), view.clone());
            dialog_surface(dialog, cx)
                .title(dialog_title(t!("metadata.correct").into_owned()))
                .w(px(560.))
                .child(form.clone())
                .footer(dialog_actions(t!("metadata.write").into_owned(), false))
                .on_ok(move |_, window, cx| match chosen.read(cx).plan(cx) {
                    Ok(plan) => {
                        let _ = view.update(cx, |this, cx| this.write(plan, window, cx));
                        true
                    }
                    Err(code) => {
                        services::show_error(&HubError::Refused(code), window, cx);
                        false
                    }
                })
        });
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        save_as("metadata.csv", window, cx, |this, path, window, cx| {
            let rows = this.files.read(cx).delegate().rows().to_vec();
            services::read(
                window,
                cx,
                move |hub| hub.export_metadata(&rows, &path).map(|()| path),
                |_, path, window, cx| announce_saved(&path, window, cx),
            );
        });
    }
}

impl Render for Metadata {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.files.read(cx).delegate();
        let (total, chosen) = (rows.rows().len(), rows.checked_count());
        let body = if let Some(progress) = &self.reading {
            let (done, all) = progress.read();
            let stop = progress.clone();
            h_flex()
                .px(px(24.))
                .py(px(16.))
                .gap(px(12.))
                .child(note(t!("duplicates.looking", done = text::count(done as u64), total = text::count(all as u64)), cx))
                .child(Button::new("stop").small().label(t!("common.stop").into_owned()).on_click(move |_, _, _| stop.stop()))
                .into_any_element()
        } else if total == 0 {
            empty(IconName::Tags, t!("metadata.start"), t!("metadata.start_hint"), cx).into_any_element()
        } else {
            let button = |name: &'static str| Button::new(name).small().label(text::dynamic("metadata", name));
            let bar = h_flex()
                .px(px(24.))
                .py(px(8.))
                .flex_wrap()
                .gap_x(px(8.))
                .gap_y(px(16.))
                .child(div().flex_1().min_w(px(160.)).child(note(
                    text::counted(&t!("metadata.count", n = text::count(total as u64), chosen = text::count(chosen as u64))),
                    cx,
                )))
                .child(button("select_issues").ghost().on_click(cx.listener(|this, _, _, cx| {
                    this.files.update(cx, |grid, cx| {
                        grid.delegate_mut().check_where(|row| !audit(row).is_empty());
                        cx.notify();
                    });
                })))
                .child(button("correct").disabled(chosen == 0).on_click(cx.listener(|this, _, window, cx| this.ask_correction(window, cx))))
                .child(button("share").disabled(chosen == 0).on_click(cx.listener(|this, _, window, cx| this.ask_share(window, cx))))
                .child(button("export").on_click(cx.listener(|this, _, window, cx| this.export(window, cx))));
            v_flex()
                .map(|this| if tight(window) { this.w_full() } else { this.size_full() })
                .child(bar)
                .child(rest(window).child(table(&self.files, cx)))
                .into_any_element()
        };
        let busy = self.reading.is_some();
        Page::filled(t!("nav.metadata"), body)
            .hint(t!("metadata.hint"))
            .action(Button::new("add-files").label(t!("upload.add_files").into_owned()).disabled(busy).on_click(cx.listener(
                |_, _, window, cx| {
                    pick(some_files(), window, cx, |this, paths, window, cx| this.read(paths, window, cx));
                },
            )))
            .action(Button::new("add-folder").label(t!("upload.add_folder").into_owned()).disabled(busy).on_click(cx.listener(
                |_, _, window, cx| {
                    pick(a_folder(), window, cx, |this, paths, window, cx| this.read(paths, window, cx));
                },
            )))
    }
}

struct ShareForm {
    privacy: Privacy,
}

impl Render for ShareForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = vec![
            (Privacy::Everything, t!("metadata.privacy_everything").into_owned()),
            (Privacy::LocationAndCamera, t!("metadata.privacy_camera").into_owned()),
            (Privacy::Location, t!("metadata.privacy_location").into_owned()),
        ];
        let view = cx.entity().downgrade();
        let privacy = choice("privacy", &self.privacy, options, move |privacy, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.privacy = privacy;
                cx.notify();
            });
        });
        v_flex().gap(px(8.)).child(setting(t!("metadata.remove"), "", privacy, cx)).child(note(t!("metadata.share_hint"), cx))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Takeout,
    FileName,
    Shift,
    Typed,
}

struct CorrectionForm {
    source: Source,
    minutes: Entity<InputState>,
    date: Entity<InputState>,
    place: Entity<InputState>,
}

fn typed_date(text: &str) -> Result<Option<NaiveDateTime>, &'static str> {
    if text.is_empty() {
        return Ok(None);
    }
    let formats = ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%d/%m/%Y %H:%M"];
    formats.iter().find_map(|format| NaiveDateTime::parse_from_str(text, format).ok()).map(Some).ok_or("invalid_date")
}

/// "-23.55052, -46.63331", the way maps show a place.
fn typed_place(text: &str) -> Result<Option<(f64, f64)>, &'static str> {
    if text.is_empty() {
        return Ok(None);
    }
    let parts = text.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)));
    parts.filter(|(a, b)| a.abs() <= 90. && b.abs() <= 180.).map(Some).ok_or("invalid_place")
}

impl CorrectionForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |placeholder: &str| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_owned()));
        Self { source: Source::Takeout, minutes: field("-60"), date: field("2026-12-31 18:30"), place: field("-23.55052, -46.63331") }
    }

    fn plan(&self, cx: &App) -> Result<CorrectionPlan, &'static str> {
        let typed = |state: &Entity<InputState>| state.read(cx).value().trim().to_owned();
        Ok(match self.source {
            Source::Takeout => CorrectionPlan::Takeout,
            Source::FileName => CorrectionPlan::DateFromName,
            Source::Shift => CorrectionPlan::ShiftMinutes(
                typed(&self.minutes).parse().ok().filter(|n: &i64| *n != 0 && n.abs() < 100_000_000).ok_or("invalid_number")?,
            ),
            Source::Typed => {
                let fix = Correction { taken_at: typed_date(&typed(&self.date))?, location: typed_place(&typed(&self.place))? };
                if fix.taken_at.is_none() && fix.location.is_none() {
                    return Err("invalid_date");
                }
                CorrectionPlan::Fixed(fix)
            }
        })
    }
}

impl Render for CorrectionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = vec![
            (Source::Takeout, t!("metadata.from_takeout").into_owned()),
            (Source::FileName, t!("metadata.from_name").into_owned()),
            (Source::Shift, t!("metadata.shift").into_owned()),
            (Source::Typed, t!("metadata.typed").into_owned()),
        ];
        let view = cx.entity().downgrade();
        let source = choice("source", &self.source, options, move |source, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.source = source;
                cx.notify();
            });
        });
        let wide = |state: &Entity<InputState>| div().w(px(230.)).max_w_full().child(text_field(state));
        v_flex()
            .gap(px(4.))
            .child(setting(t!("metadata.source"), "", source, cx))
            .when(self.source == Source::Shift, |this| {
                this.child(setting(t!("metadata.minutes"), t!("metadata.minutes_hint"), wide(&self.minutes), cx))
            })
            .when(self.source == Source::Typed, |this| {
                this.child(setting(t!("metadata.date"), "", wide(&self.date), cx)).child(setting(
                    t!("metadata.place"),
                    t!("metadata.place_hint"),
                    wide(&self.place),
                    cx,
                ))
            })
            .child(note(t!("metadata.correct_hint"), cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{typed_date, typed_place};

    #[test]
    fn typed_values_are_checked() {
        assert_eq!(typed_place("-23.5, -46.6"), Ok(Some((-23.5, -46.6))));
        assert_eq!(typed_place("91, 0"), Err("invalid_place"));
        assert_eq!(typed_date("2026-01-02 03:04"), typed_date("02/01/2026 03:04"));
        assert_eq!(typed_date("soon"), Err("invalid_date"));
    }
}
