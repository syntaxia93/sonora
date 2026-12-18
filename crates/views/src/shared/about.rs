use std::ops::Range;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{App, Entity, FontStyle, HighlightStyle, Pixels, SharedString, StyledText, div, px};
use i18n::t;
use router::{Destination, navigate};
use ui::{ActiveTheme as _, Button, Modal, Scrollbar, Scroller};

use crate::shared::effects;

const DIALOG: f32 = 4.5;
const BIO_HEIGHT: Pixels = px(360.);
const FADE: Pixels = px(64.);

pub(crate) fn about_modal(
    name: SharedString,
    biography: Option<String>,
    artist: Option<SharedString>,
    bar: &Entity<Scrollbar>,
    cx: &App,
) -> Modal {
    let theme = *cx.theme();
    let biography = biography.filter(|biography| !biography.is_empty());

    Modal::new("artist-about-dialog", t!("artist-about"))
        .w(theme.metrics.cover * DIALOG)
        .detail(name)
        .map(|modal| match biography {
            Some(biography) => {
                let overflows = bar.read(cx).scroll().max_offset().y > Pixels::ZERO;
                let tail = FADE * 0.75;

                modal.child(
                    div()
                        .relative()
                        .max_h(BIO_HEIGHT)
                        .min_h_0()
                        .text_color(theme.muted_foreground)
                        .child(
                            div()
                                .invisible()
                                .when(overflows, |this| this.pb(tail))
                                .child(bio_text(&biography)),
                        )
                        .child(
                            div()
                                .id("artist-about-bio-text")
                                .role(Role::Paragraph)
                                .aria_label(rich(&biography).0)
                                .absolute()
                                .inset_0()
                                .child(
                                    Scroller::new("artist-about-bio", bar)
                                        .when(overflows, |this| this.pb(tail))
                                        .when(overflows && effects(), |this| {
                                            this.fade_edges(px(0.), FADE)
                                        })
                                        .child(bio_text(&biography)),
                                ),
                        ),
                )
            }
            None => modal.child(
                div()
                    .id("artist-about-bio-text")
                    .role(Role::Paragraph)
                    .aria_label(t!("artist-about-fallback"))
                    .text_color(theme.muted_foreground)
                    .child(t!("artist-about-fallback")),
            ),
        })
        .when_some(artist, |modal, artist| {
            modal.action(
                Button::new("artist-about-open")
                    .label(t!("artist-about-open"))
                    .outline()
                    .on_click(move |_, _, cx| {
                        navigate(Destination::Artist(artist.clone()), cx);
                    }),
            )
        })
}

pub(crate) fn blurb(biography: Option<String>) -> SharedString {
    biography
        .filter(|biography| !biography.is_empty())
        .map(|biography| rich(&biography).0)
        .unwrap_or_else(|| t!("artist-about-fallback"))
}

/// Apple's biographies mark titles with `<i>` italics, in either case. Strips the tags and
/// returns the plain text with the byte ranges to draw slanted, for `bio_text`. A tag without
/// its partner, or one this does not know, is dropped rather than shown.
fn rich(biography: &str) -> (SharedString, Vec<Range<usize>>) {
    let mut plain = String::with_capacity(biography.len());
    let mut italics = Vec::new();
    let mut rest = biography;
    let mut open: Option<usize> = None;
    while let Some(at) = rest.find('<') {
        plain.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(end) = after.find('>') else {
            plain.push_str(after);
            break;
        };
        match &after[..=end] {
            "<i>" | "<I>" => open = Some(plain.len()),
            "</i>" | "</I>" => {
                if let Some(start) = open.take()
                    && start < plain.len()
                {
                    italics.push(start..plain.len());
                }
            }
            _ => {}
        }
        rest = &after[end + 1..];
    }
    plain.push_str(rest);
    (SharedString::from(plain), italics)
}

/// A biography with its `<i>` titles drawn slanted, in the style around it.
fn bio_text(biography: &str) -> StyledText {
    let (plain, italics) = rich(biography);
    StyledText::new(plain).with_highlights(italics.into_iter().map(|range| {
        (
            range,
            HighlightStyle {
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            },
        )
    }))
}
