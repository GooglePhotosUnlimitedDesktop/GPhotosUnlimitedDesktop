//! What shows that the copy of a recovered item is safe, asked from the server
//! while the user looks.

use crate::catalog::{THUMBNAIL_SIZE, format_of};
use crate::material::Button;
use crate::pages::recovery::{check_text, check_tone};
use crate::services;
use crate::text;
use crate::widgets::{Tone, note, notice, status};
use application::CopyProof;
use domain::{AccountId, QuotaCheck, Verdict};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::sync::Arc;

pub struct Proof {
    item: i64,
    checking: bool,
    /// The last answer, or why there is none.
    answer: Option<Result<CopyProof, String>>,
    /// The old item and the copy, as Google shows them.
    pictures: [Option<Arc<Image>>; 2],
}

pub fn show(item: i64, name: String, window: &mut Window, cx: &mut App) {
    let proof = cx.new(|cx| {
        cx.on_release(|this: &mut Proof, cx| this.pictures.iter_mut().filter_map(Option::take).for_each(|image| image.remove_asset(cx)))
            .detach();
        let mut proof = Proof { item, checking: false, answer: None, pictures: [None, None] };
        proof.check(window, cx);
        proof
    });
    window.open_sheet(cx, move |sheet, _, _| sheet.title(name.clone()).size(px(440.)).child(proof.clone()));
}

impl Proof {
    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.checking = true;
        cx.notify();
        let item = self.item;
        services::run(
            window,
            cx,
            move |hub| async move { hub.recovery_proof(item).await },
            |this, answer, window, cx| {
                this.checking = false;
                if let Ok(proof) = &answer {
                    let item = &proof.stored.item;
                    let keys = [Some(item.original.media_key.clone()), item.new_media_key.clone()];
                    let account = proof.stored.account.clone();
                    for (side, key) in keys.into_iter().enumerate() {
                        if let Some(key) = key.filter(|_| this.pictures[side].is_none()) {
                            Self::fetch(side, account.clone(), key, window, cx);
                        }
                    }
                }
                this.answer = Some(answer.map_err(|error| text::code(error.code())));
                cx.notify();
            },
        );
    }

    fn fetch(side: usize, account: AccountId, key: String, window: &mut Window, cx: &mut Context<Self>) {
        services::run(
            window,
            cx,
            move |hub| async move { hub.thumbnail(&account, &key, THUMBNAIL_SIZE).await },
            move |this, bytes, _, cx| {
                let picture = bytes.ok().and_then(|bytes| Some(Image::from_bytes(format_of(&bytes)?, bytes.to_vec())));
                this.pictures[side] = picture.map(Arc::new);
                cx.notify();
            },
        );
    }

    fn picture(&self, side: usize, name: String, cx: &App) -> Div {
        let empty = || h_flex().size_full().justify_center().child(Icon::new(IconName::Image).text_color(cx.theme().muted_foreground));
        let shown = match &self.pictures[side] {
            Some(image) => img(image.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            None => empty().into_any_element(),
        };
        let frame = div().w_full().h(px(150.)).rounded(cx.theme().radius).overflow_hidden().bg(cx.theme().muted).child(shown);
        v_flex().flex_1().min_w_0().gap(px(4.)).child(frame).child(note(name, cx))
    }
}

/// The conclusion, before the reasons.
fn conclusion(proof: &CopyProof) -> (Tone, String) {
    let (tone, words) = match proof.now.map(|check| check.verdict) {
        _ if proof.holds() => (Tone::Good, t!("proof.holds")),
        None => (Tone::Plain, t!("proof.no_copy")),
        Some(Verdict::ConfirmedFree) => (Tone::Warning, t!("proof.unfinished")),
        Some(_) => (Tone::Problem, t!("proof.not_confirmed")),
    };
    (tone, words.into_owned())
}

fn reasons(proof: &CopyProof) -> Vec<(Tone, String)> {
    let item = &proof.stored.item;
    let known = |yes: bool, good: &str, open: &str| {
        let (tone, key) = if yes { (Tone::Good, good) } else { (Tone::Plain, open) };
        (tone, text::dynamic("proof", key))
    };
    let check = |name: &str, check: Option<QuotaCheck>| {
        let when = check.map(|check| format!(" ({})", text::date_time(check.at_ms))).unwrap_or_default();
        (check_tone(check), format!("{}: {}{when}", text::dynamic("proof", name), check_text(check)))
    };
    let downloaded = if item.served.is_some() { "downloaded_compressed" } else { "downloaded" };
    let mut lines = vec![known(item.copy_sha1_hex.is_some(), downloaded, "not_downloaded")];
    if let Some(now) = proof.now {
        let there = !matches!(now.verdict, Verdict::NotIndexed | Verdict::Unavailable | Verdict::Ambiguous);
        let words = if there { t!("proof.there", at = text::date_time(now.at_ms)) } else { t!("proof.not_there") };
        lines.push((if there { Tone::Good } else { Tone::Problem }, words.into_owned()));
        lines.push(known(item.deep_verified, "compared", "not_compared"));
        lines.push(check("first", item.first_check));
        // A mode with fewer checks does not lack this one.
        if item.options.checks > 1 || item.second_check.is_some() {
            lines.push(check("second", item.second_check));
        }
        lines.push(check("now", proof.now));
        let mut missing: Vec<_> = proof.gaps.iter().map(|gap| text::dynamic("proof_gap", gap)).collect();
        missing.extend(proof.missing_albums.iter().map(|title| t!("proof.album", title = title).into_owned()));
        lines.push(if missing.is_empty() && proof.copy.is_some() {
            (Tone::Good, t!("proof.kept").into_owned())
        } else if proof.copy.is_some() {
            (Tone::Warning, t!("proof.lacks", what = missing.join(", ")).into_owned())
        } else {
            (Tone::Plain, t!("proof.kept_unknown").into_owned())
        });
    }
    let place = match &proof.original {
        Some(item) if item.is_trashed() => t!("proof.old_in_trash"),
        Some(_) => t!("proof.old_in_library"),
        None => t!("proof.old_gone"),
    };
    if let Some(file) = &item.kept_file {
        lines.push((Tone::Good, t!("proof.kept_file", file = file.display()).into_owned()));
    }
    lines.push((Tone::Plain, place.into_owned()));
    lines
}

impl Render for Proof {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, answer) = match &self.answer {
            None => ("proof-loading", vec![note(t!("proof.asking"), cx)]),
            Some(Err(why)) => ("proof-unanswered", vec![notice(Tone::Warning, t!("proof.unanswered", why = why), cx)]),
            Some(Ok(proof)) => {
                let (tone, words) = conclusion(proof);
                let lines = reasons(proof).into_iter().map(|(tone, words)| status(tone, words, cx).text_size(px(14.)));
                let pictures = h_flex()
                    .items_start()
                    .gap(px(12.))
                    .child(self.picture(0, t!("proof.old").into_owned(), cx))
                    .when(proof.now.is_some(), |this| this.child(self.picture(1, t!("proof.copy").into_owned(), cx)));
                let id = if proof.holds() { "proof-holds" } else { "proof-open" };
                (id, vec![notice(tone, words, cx), pictures, v_flex().gap(px(8.)).children(lines)])
            }
        };
        v_flex()
            .gap(px(16.))
            .child(v_flex().id(id).test_support().gap(px(16.)).children(answer))
            .child(
                h_flex().child(
                    Button::new("check-again")
                        .small()
                        .label(t!("proof.check_again").into_owned())
                        .loading(self.checking)
                        .disabled(self.checking)
                        .on_click(cx.listener(|this, _, window, cx| this.check(window, cx))),
                ),
            )
            .child(note(t!("proof.how"), cx))
    }
}
