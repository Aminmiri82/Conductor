mod document;
mod lines;
mod search;

use conductor_lib::{
    commands::{
        models::{
            GetResponseBodyInput, ResponseBodyFormat, SaveResponseBodyInput, SendRequestResult,
        },
        requests::{get_response_body, save_response_body},
    },
    AppState,
};
use document::{Document, Folds, Rows};
use gpui::{
    div, prelude::*, px, App, ClipboardItem, Context, Entity, FocusHandle, KeyDownEvent, Render,
    ScrollStrategy, SharedString, Task, UniformListScrollHandle, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    ActiveTheme, IconName, Selectable, Sizable,
};
use search::Search;
use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc, time::Duration};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Page {
    Body,
    Headers,
    Variables,
}

pub struct Viewer {
    state: Arc<AppState>,
    result: SendRequestResult,
    page: Page,
    document: Option<Arc<Document>>,
    rows: Rows,
    columns: usize,
    folds: Folds,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    selection: Option<Range<usize>>,
    brackets: Option<[usize; 2]>,
    dragging: bool,
    query: Entity<InputState>,
    finding: bool,
    search: Option<Search>,
    error: Option<String>,
    load_task: Option<Task<()>>,
    search_task: Option<Task<()>>,
    release_task: Option<Task<()>>,
    reflow_task: Option<Task<()>>,
}

impl Viewer {
    pub fn new(
        result: SendRequestResult,
        state: Arc<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find in response"));
        cx.subscribe(&query, |this, _, event, cx| match event {
            InputEvent::Change => this.search(cx),
            InputEvent::PressEnter { shift, .. } => this.step(*shift, cx),
            _ => {}
        })
        .detach();
        cx.observe_window_activation(window, Self::activation_changed)
            .detach();
        let mut viewer = Self {
            state,
            result,
            page: Page::Body,
            document: None,
            rows: Rows::default(),
            columns: 100,
            folds: Folds::new(),
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            selection: None,
            brackets: None,
            dragging: false,
            query,
            finding: false,
            search: None,
            error: None,
            load_task: None,
            search_task: None,
            release_task: None,
            reflow_task: None,
        };
        viewer.load(cx);
        if !window.is_window_active() {
            viewer.activation_changed(window, cx);
        }
        viewer
    }

    pub fn ready(&self) -> bool {
        self.document.is_some() || self.binary()
    }

    fn binary(&self) -> bool {
        self.page == Page::Body && self.result.body_format == ResponseBodyFormat::Binary
    }

    fn clear_document(&mut self) {
        self.load_task = None;
        self.search_task = None;
        self.reflow_task = None;
        self.search = None;
        self.document = None;
        self.rows = Rows::default();
    }

    fn activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_task = None;
        if window.is_window_active() {
            if !self.ready() && self.load_task.is_none() {
                self.load(cx);
            }
        } else {
            // On macOS, fully hidden windows stop receiving display ticks.
            // Keep a visible response readable even if another app has focus.
            self.release_task = Some(cx.spawn_in(window, async |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let visible = Rc::new(Cell::new(false));
                let tick = visible.clone();
                let viewer = this.clone();
                cx.on_next_frame(move |_, cx| {
                    tick.set(true);
                    let _ = viewer.update(cx, |this, cx| {
                        if !this.ready() && this.load_task.is_none() && this.error.is_none() {
                            this.load(cx);
                        }
                    });
                });
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if !visible.get() {
                    let _ = this.update(cx, |this, _| this.clear_document());
                }
            }));
        }
    }

    fn change_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.clear_document();
        self.page = page;
        self.scroll = UniformListScrollHandle::new();
        self.folds.clear();
        self.selection = None;
        self.brackets = None;
        self.finding = false;
        self.error = None;
        self.load(cx);
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.binary() {
            return;
        }
        let state = self.state.clone();
        let history_id = self.result.history_id.clone();
        let text = match self.page {
            Page::Body => None,
            Page::Headers => Some(
                self.result
                    .headers
                    .iter()
                    .map(|h| format!("{}: {}", h.key, h.value))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Page::Variables => Some(
                self.result
                    .variable_warnings
                    .iter()
                    .map(|message| format!("Warning: {message}"))
                    .chain(
                        self.result
                            .updated_variables
                            .iter()
                            .map(|v| format!("Saved: {}", v.key)),
                    )
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        };
        let columns = self.columns;
        let folds = self.folds.clone();
        let read = cx.background_spawn(async move {
            let text = match text {
                Some(text) => text,
                None => String::from_utf8(get_response_body(
                    GetResponseBodyInput { history_id },
                    &state,
                )?)
                .map_err(|err| err.utf8_error())?,
            };
            let doc = Document::new(text);
            let rows = doc.rows(columns, &folds);
            anyhow::Ok((Arc::new(doc), rows))
        });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let loaded = read.await;
            let _ = this.update(cx, |this, cx| {
                this.load_task = None;
                match loaded {
                    Ok((doc, rows)) => {
                        this.document = Some(doc);
                        this.rows = rows;
                        this.search(cx);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.binary() {
            return;
        }
        self.finding = true;
        self.query.update(cx, |input, cx| input.focus(window, cx));
        self.search(cx);
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = false;
        self.search = None;
        self.search_task = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.search_task = None;
        self.search = None;
        cx.notify();
        let query = self.query.read(cx).value();
        if !self.finding || query.is_empty() {
            return;
        }
        let Some(doc) = self.document.clone() else {
            return;
        };
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(75))
                .await;
            let matches = cx
                .background_spawn(async move { Search::new(&doc.text, &query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.search_task = None;
                match matches {
                    Ok(matches) => {
                        this.search = Some(matches);
                        this.reveal(cx);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if let (Some(doc), Some(search)) = (&self.document, &mut self.search) {
            search.advance(&doc.text, backwards);
            self.reveal(cx);
            cx.notify();
        }
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        let (Some(doc), Some(search)) = (&self.document, &self.search) else {
            return;
        };
        if search.count == 0 {
            return;
        }
        let byte = search.active.start;
        let line = doc.line_at(byte);
        let before = self.folds.len();
        self.folds
            .retain(|&start, end| line <= start || line > *end);
        if self.folds.len() != before {
            self.reflow(Some(byte), cx);
        } else {
            self.scroll
                .scroll_to_item(self.rows.row_at(doc, byte), ScrollStrategy::Center);
        }
    }

    fn copy(&self, cx: &mut App) {
        if let Some(doc) = self.document.as_ref() {
            let text = match self.selection.as_ref() {
                Some(range) if range.start != range.end => &doc.text[ordered(range)],
                _ => &doc.text,
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn download(&self, cx: &mut Context<Self>) {
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let prompt = cx.prompt_for_new_path(&dir, Some(&self.result.download_file_name));
        let state = self.state.clone();
        let history_id = self.result.history_id.clone();
        cx.spawn(async move |this, cx| {
            let result = async {
                if let Some(path) = prompt.await?? {
                    let path = path
                        .into_os_string()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("The destination path must be valid UTF-8"))?;
                    cx.background_spawn(async move {
                        save_response_body(SaveResponseBodyInput { history_id, path }, &state)
                    })
                    .await?;
                }
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.key == "escape" && self.finding {
            self.close_find(window, cx);
        } else if key.modifiers.secondary() && self.focus.is_focused(window) {
            match key.key.as_str() {
                "a" => self.selection = self.document.as_ref().map(|doc| 0..doc.text.len()),
                "c" => self.copy(cx),
                "f" => self.find(window, cx),
                "g" => self.step(key.modifiers.shift, cx),
                _ => return,
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &self.result;
        let theme = cx.theme();
        let status_color = match r.status_code {
            500.. => theme.danger,
            400.. => theme.warning,
            300.. => theme.info,
            _ => theme.success,
        };
        let tab = |id, page, label| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .selected(page == self.page)
                .on_click(cx.listener(move |this, _, _, cx| this.change_page(page, cx)))
        };
        let updates = r.updated_variables.len();
        let warnings = r.variable_warnings.len();
        div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .min_h(px(36.))
            .py_1()
            .px_2()
            .gap_1()
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border)
            .child(tab("response-body", Page::Body, "Body".to_string()))
            .child(tab(
                "response-headers",
                Page::Headers,
                format!("Headers · {}", r.headers.len()),
            ))
            .when(updates + warnings > 0, |row| {
                let label = if warnings > 0 {
                    format!("⚠ {warnings} · {updates} saved")
                } else {
                    format!("{updates} saved")
                };
                row.child(tab("response-variables", Page::Variables, label))
            })
            .child(
                div()
                    .ml_2()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(status_color)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(r.status_code.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(105.))
                    .truncate()
                    .ml_1()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "{} ms   ·   {}",
                        r.duration_ms,
                        format_bytes(r.body_bytes)
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .ml_auto()
                    .when(!self.binary(), |row| {
                        row.child(
                            Button::new("response-find")
                                .ghost()
                                .small()
                                .icon(IconName::Search)
                                .tooltip("Find in response")
                                .on_click(cx.listener(|this, _, w, cx| this.find(w, cx))),
                        )
                        .child(
                            Button::new("response-copy")
                                .ghost()
                                .small()
                                .icon(IconName::Copy)
                                .tooltip("Copy selection or entire view")
                                .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                        )
                    })
                    .child(
                        Button::new("response-save")
                            .ghost()
                            .small()
                            .label("Download")
                            .tooltip("Save response body")
                            .on_click(cx.listener(|this, _, _, cx| this.download(cx))),
                    ),
            )
    }

    fn search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = match &self.search {
            Some(search) if search.count > 0 => {
                format!("{} / {}", search.current + 1, search.count)
            }
            Some(_) => "No matches".to_owned(),
            None if self.search_task.is_some() => "…".to_owned(),
            _ => String::new(),
        };
        div()
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.query).small()),
            )
            .child(
                div()
                    .mx_1()
                    .text_color(cx.theme().muted_foreground)
                    .child(count),
            )
            .child(
                Button::new("find-prev")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowUp)
                    .tooltip("Previous match")
                    .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
            )
            .child(
                Button::new("find-next")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowDown)
                    .tooltip("Next match")
                    .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
            )
            .child(
                Button::new("find-close")
                    .ghost()
                    .small()
                    .label("×")
                    .tooltip("Close search")
                    .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
            )
    }
}

impl Render for Viewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .id("response")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_size(px(12.))
            .text_color(cx.theme().foreground)
            .child(self.toolbar(cx));
        if self.finding {
            root = root.child(self.search_bar(cx));
        }
        if let Some(error) = &self.error {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if let Some(doc) = &self.document {
            if !doc.text.is_empty() {
                return root.child(self.list(doc, cx));
            }
        }
        let message = if self.binary() {
            let mime = self.result.body_content_type.as_deref().unwrap_or("binary");
            format!(
                "Binary response ({mime}). Use Download to save {}.",
                self.result.download_file_name
            )
        } else if self.document.is_some() {
            if self.page == Page::Headers {
                "No headers".into()
            } else {
                "Empty response body".into()
            }
        } else if self.error.is_some() {
            String::new()
        } else {
            "Loading response…".into()
        };
        root.child(
            div()
                .p_4()
                .text_color(cx.theme().muted_foreground)
                .child(message),
        )
    }
}

fn ordered(range: &Range<usize>) -> Range<usize> {
    range.start.min(range.end)..range.start.max(range.end)
}

fn format_bytes(bytes: usize) -> SharedString {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
    .into()
}
