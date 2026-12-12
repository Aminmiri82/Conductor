use super::{
    document::{Document, Token},
    ordered, Page, ResponseBodyFormat, Viewer,
};
use gpui::{
    combine_highlights, div, prelude::*, px, rgb, uniform_list, Context, HighlightStyle, Hsla,
    MouseButton, MouseDownEvent, MouseMoveEvent, ScrollStrategy, StyledText,
};
use gpui_component::{scroll::Scrollbar, ActiveTheme};
use std::ops::Range;

const LINE_HEIGHT: f32 = 20.;
const GUTTER: f32 = 78.;

impl Viewer {
    pub(super) fn list(&self, doc: &Document, cx: &mut Context<Self>) -> impl IntoElement {
        let list = uniform_list(
            "response-lines",
            self.rows.len(doc),
            cx.processor(|this, visible: Range<usize>, _, cx| {
                let Some(doc) = &this.document else {
                    return Vec::new();
                };
                visible.map(|row| this.render_row(doc, row, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .font_family(cx.theme().mono_font_family.clone())
        .line_height(px(LINE_HEIGHT));
        let current = self.columns;
        let entity = cx.weak_entity();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(list)
            .child(Scrollbar::vertical(&self.scroll))
            .on_children_prepainted(move |children, window, _| {
                let Some(list) = children.first() else { return };
                let columns =
                    ((f32::from(list.size.width) - GUTTER - 24.) / 7.5).clamp(8., 512.) as usize;
                if columns != current {
                    let entity = entity.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            if this.columns != columns {
                                this.columns = columns;
                                this.reflow(None, cx);
                            }
                        });
                    });
                }
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
    }

    pub(super) fn reflow(&mut self, reveal: Option<usize>, cx: &mut Context<Self>) {
        let Some(doc) = self.document.clone() else {
            return;
        };
        let columns = self.columns;
        let folds = self.folds.clone();
        let layout = cx.background_spawn(async move { doc.rows(columns, &folds) });
        self.reflow_task = Some(cx.spawn(async move |this, cx| {
            let rows = layout.await;
            let _ = this.update(cx, |this, cx| {
                let Some(doc) = &this.document else { return };
                let y = this.scroll.0.borrow().base_handle.offset().y;
                let top = (-f32::from(y) / LINE_HEIGHT) as usize;
                let top = top.min(this.rows.len(doc) - 1);
                let anchor = reveal.unwrap_or_else(|| this.rows.row(doc, top).1.start);
                let strategy = if reveal.is_some() {
                    ScrollStrategy::Center
                } else {
                    ScrollStrategy::Top
                };
                this.scroll
                    .scroll_to_item_strict(rows.row_at(doc, anchor), strategy);
                this.rows = rows;
                cx.notify();
            });
        }));
    }

    fn toggle(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else { return };
        if self.folds.remove(&line).is_none() {
            if let Some(close) = doc.closing_line(line) {
                self.folds.insert(line, close);
            }
        }
        self.reflow(None, cx);
    }

    fn render_row(&self, doc: &Document, row: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let (line, bytes) = self.rows.row(doc, row);
        let source = doc.line(line);
        let whole = doc.line_range(line);
        let first = bytes.start == whole.start;
        let json = self.page == Page::Body && self.result.body_format == ResponseBodyFormat::Json;
        let foldable = json && first && source.ends_with(['[', '{']);
        let theme = cx.theme();
        let folded = self.folds.contains_key(&line);
        let marker = if folded { "▸" } else { "▾" };
        let mut gutter = div()
            .id(("line", row))
            .flex_none()
            .w(px(GUTTER))
            .h_full()
            .pr_2()
            .flex()
            .items_center()
            .justify_end()
            .text_color(theme.muted_foreground)
            .border_r_1()
            .border_color(theme.border)
            .when(first, |el| el.child((line + 1).to_string()))
            .child(
                div()
                    .w(px(16.))
                    .text_right()
                    .when(foldable, |d| d.child(marker)),
            );
        if foldable {
            gutter = gutter
                .cursor_pointer()
                .hover(|s| s.bg(theme.muted))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(line, cx)));
        }

        let syntax = json
            .then(|| doc.tokens(line))
            .into_iter()
            .flatten()
            .filter_map(|(range, token)| {
                let range = whole.start + range.start..whole.start + range.end;
                let color = token_color(token, theme.is_dark());
                Some((clip(range, &bytes)?, HighlightStyle::color(color)))
            });
        let hits = self.search.iter().flat_map(|search| {
            search.matches(&doc.text, bytes.clone()).filter_map(|hit| {
                let color = if hit == search.active {
                    theme.warning.opacity(0.65)
                } else {
                    theme.warning.opacity(0.24)
                };
                Some((clip(hit, &bytes)?, background(color)))
            })
        });
        let selected = self
            .selection
            .as_ref()
            .and_then(|sel| clip(ordered(sel), &bytes))
            .map(|r| (r, background(theme.selection)));
        let brackets = self
            .brackets
            .filter(|_| self.selection.as_ref().is_some_and(|s| s.start == s.end))
            .into_iter()
            .flatten()
            .filter_map(|index| {
                Some((clip(index..index + 1, &bytes)?, background(theme.selection)))
            });
        let text = StyledText::new(doc.text[bytes.clone()].to_owned()).with_highlights(
            combine_highlights(syntax, hits.chain(selected).chain(brackets)),
        );
        let layout = text.layout().clone();
        let drag_layout = layout.clone();
        let start = bytes.start;
        let end = bytes.end;
        let content = div()
            .flex_1()
            .h_full()
            .min_w_0()
            .ml_2()
            .whitespace_nowrap()
            .cursor_text()
            .flex()
            .items_center()
            .child(text)
            .when(folded && end == whole.end, |el| {
                el.child(
                    div()
                        .ml_1()
                        .px_1()
                        .rounded_sm()
                        .bg(theme.muted)
                        .text_color(theme.muted_foreground)
                        .child(if source.ends_with('[') {
                            "… ]"
                        } else {
                            "… }"
                        }),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    let offset = layout
                        .index_for_position(event.position)
                        .unwrap_or_else(|i| i);
                    let pos = (start + offset).min(end);
                    this.selection = if event.click_count > 1 {
                        Some(whole.clone())
                    } else if event.modifiers.shift {
                        Some(this.selection.as_ref().map_or(pos, |s| s.start)..pos)
                    } else {
                        Some(pos..pos)
                    };
                    this.brackets = if json && event.click_count == 1 {
                        this.document.as_ref().and_then(|doc| doc.bracket_pair(pos))
                    } else {
                        None
                    };
                    this.dragging = event.click_count == 1;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if !this.dragging || !event.dragging() {
                    return;
                }
                let offset = drag_layout
                    .index_for_position(event.position)
                    .unwrap_or_else(|i| i);
                if let Some(selection) = &mut this.selection {
                    let pos = (start + offset).min(end);
                    if selection.end != pos {
                        selection.end = pos;
                        cx.notify();
                    }
                }
            }));
        div()
            .h(px(LINE_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .child(gutter)
            .child(content)
    }
}

fn clip(range: Range<usize>, row: &Range<usize>) -> Option<Range<usize>> {
    let start = range.start.max(row.start);
    let end = range.end.min(row.end);
    (start < end).then(|| start - row.start..end - row.start)
}

fn background(color: Hsla) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(color),
        ..Default::default()
    }
}

fn token_color(token: Token, dark: bool) -> Hsla {
    let (dark_color, light_color) = match token {
        Token::Key => (0xddd6fe, 0x6941a5),
        Token::String => (0x6ee7b7, 0x08714e),
        Token::Number => (0x7dd3fc, 0x0369a1),
        Token::Keyword => (0xfcd34d, 0x99520b),
    };
    rgb(if dark { dark_color } else { light_color }).into()
}
