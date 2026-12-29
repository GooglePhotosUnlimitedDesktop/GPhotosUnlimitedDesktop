use crate::material::Button;
use crate::services::{self, Reading, Reload};
use crate::session::{Changed, session};
use crate::text;
use crate::widgets::{
    PAGE, Page, a_folder, card, choice, figure, figures, folder_options, inside, note, pick, setting, switch_setting, toggle,
};
use application::DownloadRequest;
use domain::{AccountId, Folder, MediaKind, OutputLayout, folders};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::*;
use rust_i18n::t;
use storage::MediaFilter;

/// Where downloads go and how they are organized.
pub struct DownloadForm {
    pub request: DownloadRequest,
}

impl DownloadForm {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let destination = std::env::home_dir().unwrap_or_default().join("Downloads");
        cx.new(|_| Self { request: DownloadRequest { destination, layout: OutputLayout::YearMonth, sidecar: false } })
    }
}

fn layout_name(layout: OutputLayout) -> String {
    match layout {
        OutputLayout::Flat => t!("downloads.flat"),
        OutputLayout::Year => t!("downloads.year"),
        OutputLayout::YearMonth => t!("downloads.year_month"),
        OutputLayout::Date => t!("downloads.date"),
        OutputLayout::Album => t!("downloads.by_album"),
        OutputLayout::Kind => t!("downloads.by_kind"),
        OutputLayout::Profile => t!("downloads.by_account"),
    }
    .into_owned()
}

impl Render for DownloadForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layouts = OutputLayout::ALL.into_iter().map(|layout| (layout, layout_name(layout))).collect();
        let (view, form) = (cx.entity().downgrade(), cx.entity().downgrade());
        let layout = choice("layout", &self.request.layout, layouts, move |layout, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.request.layout = layout;
                cx.notify();
            });
        });
        let sidecar = toggle("sidecar", self.request.sidecar, move |on, _, cx| {
            let _ = form.update(cx, |this, cx| {
                this.request.sidecar = on;
                cx.notify();
            });
        });
        let folder = Button::new("destination").label(t!("common.choose_folder").into_owned()).on_click(cx.listener(|_, _, window, cx| {
            pick(a_folder(), window, cx, |this, mut paths, _, cx| {
                if let Some(folder) = paths.pop() {
                    this.request.destination = folder;
                    cx.notify();
                }
            });
        }));
        v_flex()
            .child(setting(t!("downloads.destination"), self.request.destination.display().to_string(), folder, cx))
            .child(setting(t!("downloads.layout"), "", layout, cx))
            .child(switch_setting(t!("downloads.sidecar"), t!("downloads.sidecar_hint"), sidecar, cx))
    }
}

/// Reports how many downloads were queued.
pub fn announce_queued(count: usize, window: &mut Window, cx: &mut App) {
    let note = if count == 0 {
        Notification::warning(t!("downloads.nothing").into_owned())
    } else {
        Notification::success(text::counted(&t!("downloads.queued", n = text::count(count as u64))))
    };
    window.push_notification(note, cx);
}

pub struct Downloads {
    account: AccountId,
    filter: MediaFilter,
    matching: (u64, u64),
    years: Vec<i32>,
    folders: Vec<Folder>,
    folder: Option<String>,
    form: Entity<DownloadForm>,
    reload: Reload,
}

impl Downloads {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = account.clone();
        cx.subscribe_in(&session(cx), window, move |this, _, change, _, cx| {
            if *change == Changed::Library(own.clone()) {
                this.reload.want(cx);
            }
        })
        .detach();
        let form = DownloadForm::new(cx);
        Self {
            account,
            filter: MediaFilter::default(),
            matching: (0, 0),
            years: Vec::new(),
            folders: Vec::new(),
            folder: None,
            form,
            reload: Reload::wanted(),
        }
    }

    fn load(&mut self, reading: Reading, window: &mut Window, cx: &mut Context<Self>) {
        let (account, filter) = (self.account.clone(), self.filter.clone());
        let read = move |hub: &application::Hub| {
            let db = hub.db();
            Ok((filter.clone(), db.count_media(&account, &filter)?, db.years(&account)?, db.albums(&account)?))
        };
        services::read(window, cx, read, move |this, (filter, matching, years, albums), _, cx| {
            let _reading = reading;
            if filter == this.filter {
                (this.matching, this.years, this.folders) = (matching, years, folders(&albums));
            }
            cx.notify();
        });
    }

    fn change(view: &WeakEntity<Self>, cx: &mut App, change: impl FnOnce(&mut MediaFilter)) {
        let _ = view.update(cx, |this, cx| {
            change(&mut this.filter);
            this.reload.want(cx);
        });
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (account, filter, request) = (self.account.clone(), self.filter.clone(), self.form.read(cx).request.clone());
        services::read(
            window,
            cx,
            move |hub| hub.download_matching(&account, &filter, &request),
            |_, count, window, cx| {
                announce_queued(count, window, cx);
            },
        );
    }
}

impl Render for Downloads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(reading) = self.reload.begin() {
            self.load(reading, window, cx);
        }
        let everything = t!("common.everything").into_owned();
        let view = cx.entity().downgrade();
        let kinds = vec![
            (None, everything.clone()),
            (Some(MediaKind::Photo), t!("common.photos").into_owned()),
            (Some(MediaKind::Video), t!("common.videos").into_owned()),
        ];
        let kind = choice("kind", &self.filter.kind, kinds, move |kind, _, cx| Self::change(&view, cx, |f| f.kind = kind));
        let view = cx.entity().downgrade();
        let years =
            std::iter::once((None, everything.clone())).chain(self.years.iter().map(|year| (Some(*year), year.to_string()))).collect();
        let year = choice("year", &self.filter.year, years, move |year, _, cx| Self::change(&view, cx, |f| f.year = year));
        let view = cx.entity().downgrade();
        let album = choice("album", &self.folder, folder_options(&self.folders, everything), move |folder: Option<String>, _, cx| {
            let open = |this: &mut Self| {
                this.folder = folder;
                inside(&this.folders, this.folder.as_deref())
            };
            let collections = view.update(cx, |this, _| open(this)).unwrap_or_default();
            Self::change(&view, cx, |f| f.collections = collections);
        });
        let (charged_view, favorites_view) = (cx.entity().downgrade(), cx.entity().downgrade());
        let charged = toggle("charged", self.filter.charged, move |on, _, cx| Self::change(&charged_view, cx, |f| f.charged = on));
        let favorites =
            toggle("favorites", self.filter.favorites, move |on, _, cx| Self::change(&favorites_view, cx, |f| f.favorites = on));
        let (items, size) = self.matching;
        let what = card(t!("downloads.what"), cx)
            .gap_0()
            .child(setting(t!("downloads.kind"), "", kind, cx))
            .child(setting(t!("downloads.year_filter"), "", year, cx))
            .child(setting(t!("downloads.album"), "", album, cx))
            .child(switch_setting(t!("downloads.charged"), t!("downloads.charged_hint"), charged, cx))
            .child(switch_setting(t!("downloads.favorites"), "", favorites, cx));
        let numbers = figures().child(figure(text::count(items), t!("downloads.items"), cx)).child(figure(
            text::bytes(size),
            t!("downloads.size"),
            cx,
        ));
        let body = v_flex()
            .max_w(PAGE)
            .gap(px(24.))
            .child(what)
            .child(numbers)
            .child(card(t!("downloads.where"), cx).child(self.form.clone()))
            .child(note(t!("downloads.checked"), cx));
        let destination = self.form.read(cx).request.destination.clone();
        Page::scrolling(t!("nav.downloads"), body)
            .action(
                Button::new("open-destination")
                    .label(t!("common.open_folder").into_owned())
                    .on_click(move |_, _, cx| cx.open_with_system(&destination)),
            )
            .action(
                Button::new("start-download")
                    .primary()
                    .label(t!("downloads.start").into_owned())
                    .disabled(items == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            )
    }
}
