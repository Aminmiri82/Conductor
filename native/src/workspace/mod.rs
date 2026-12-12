use crate::{
    editor::{Editor, EditorEvent},
    variables::{VariableEvent, Variables},
    viewer::Viewer,
};
use conductor_lib::{
    commands::{
        collections as col, models::*, requests as req, variables as vars, workspace_state::*,
    },
    AppState,
};
use gpui::*;
use gpui_component::{
    input::{Input, InputEvent, InputState},
    resizable::{h_resizable, resizable_panel, v_resizable},
    ActiveTheme, Theme, ThemeMode,
};
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc, time::Duration};

#[cfg(any(feature = "agent", feature = "perf-harness"))]
mod automation;
#[cfg(all(feature = "perf-harness", target_os = "macos"))]
mod bench;
mod drag;
mod environment;
mod menu;
mod navigation;
mod publish;
mod render;
mod search;
mod settings;
mod sync;
pub use menu::install;

struct Tab {
    id: String,
    collection: String,
    editor: Entity<Editor>,
    response: Option<SendRequestResult>,
    dirty: bool,
    edit: u64,
    saving: bool,
    sending: bool,
    _subscription: Subscription,
}
#[derive(Default)]
struct Catalog {
    collections: Vec<CollectionSummary>,
    active: String,
    environments: Vec<EnvironmentSummary>,
    tree: Vec<CollectionNode>,
}

pub struct Workspace {
    sync: sync::RepoSync,
    update: Option<crate::updater::Update>,
    updating: bool,
    update_status: String,
    state: Arc<AppState>,
    prefs: Value,
    catalog: Catalog,
    tabs: Vec<Tab>,
    active: Option<usize>,
    viewer: Option<Entity<Viewer>>,
    variables: Option<Entity<Variables>>,
    search: Entity<InputState>,
    candidates: Option<Vec<search::Candidate>>,
    rows: Vec<navigation::Row>,
    expanded: HashSet<String>,
    folder: Option<String>,
    sidebar: bool,
    sidebar_view: Entity<render::Sidebar>,
    panel: navigation::Panel,
    message: Option<String>,
    prompt: Option<Entity<InputState>>,
    #[cfg(target_os = "macos")]
    preparing: std::rc::Rc<std::cell::Cell<bool>>,
    preview: Option<Task<()>>,
    loaded: bool,
    load: u64,
    opening: u64,
    focus: FocusHandle,
    tab_scroll: ScrollHandle,
    writes: Option<tokio::task::JoinHandle<()>>,
    scroll: UniformListScrollHandle,
    _search: Subscription,
}

impl Workspace {
    pub fn new(state: Arc<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut prefs = get_workspace_state("workspace.ui".into(), &state)
            .ok()
            .flatten()
            .map(|v| v.0)
            .filter(Value::is_object)
            .unwrap_or(json!({}));
        for field in ["activeEnvironmentIds", "requestEditorTabs"] {
            if !prefs[field].is_object() {
                prefs[field] = json!({});
            }
        }
        settings::theme(&prefs, window, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find request   ⌘O"));
        let subscription = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.filter(cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(id) = this.rows.iter().find_map(|r| r.request.clone()) {
                        this.open(id, window, cx)
                    }
                }
                _ => {}
            },
        );
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            sync: Default::default(),
            update: None,
            updating: false,
            update_status: String::new(),
            state,
            prefs,
            catalog: Catalog::default(),
            tabs: vec![],
            active: None,
            viewer: None,
            variables: None,
            search,
            candidates: None,
            rows: vec![],
            expanded: HashSet::new(),
            folder: None,
            sidebar: true,
            sidebar_view: render::Sidebar::new(cx),
            panel: Default::default(),
            message: None,
            prompt: None,
            #[cfg(target_os = "macos")]
            preparing: Default::default(),
            preview: None,
            loaded: false,
            load: 0,
            opening: 0,
            focus,
            tab_scroll: Default::default(),
            writes: None,
            scroll: Default::default(),
            _search: subscription,
        };
        this.watch_repositories(window, cx);
        this.reload(
            this.prefs["activeCollectionId"].as_str().map(str::to_owned),
            window,
            cx,
        );
        this
    }

    fn background<T: Send + 'static>(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        job: impl FnOnce(&AppState) -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let state = self.state.clone();
        let task = tokio::task::spawn_blocking(move || job(&state));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update_in(cx, |this, w, cx| {
                match result {
                    Ok(data) => done(this, data, w, cx),
                    Err(e) => this.message = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn persist(&mut self, _cx: &mut Context<Self>) {
        let prefs = self.prefs.clone();
        let state = self.state.clone();
        let previous = self.writes.take();
        self.writes = Some(tokio::spawn(async move {
            if let Some(task) = previous {
                let _ = task.await;
            }
            match tokio::task::spawn_blocking(move || {
                set_workspace_state("workspace.ui".into(), FrontendJson(prefs), &state)
            })
            .await
            {
                Ok(Ok(())) => {}
                other => eprintln!("Could not save workspace state {other:?}"),
            }
        }));
    }
    fn env(&self) -> Option<String> {
        self.prefs["activeEnvironmentIds"][&self.catalog.active]
            .as_str()
            .filter(|id| {
                self.catalog
                    .environments
                    .iter()
                    .any(|e| e.id == *id && e.collection_id == self.catalog.active)
            })
            .map(str::to_owned)
    }
    fn tab(&self) -> Option<&Tab> {
        self.active.and_then(|i| self.tabs.get(i))
    }
    fn open(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        self.opening += 1;
        let token = self.opening;
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.select(i, w, cx);
            return;
        }
        self.background(
            w,
            cx,
            move |s| Ok(req::get_request(id, s)?),
            move |this, d, w, cx| {
                if token != this.opening {
                    return;
                }
                this.add_tab(d, w, cx);
            },
        );
    }
    fn add_tab(&mut self, d: RequestDetail, w: &mut Window, cx: &mut Context<Self>) {
        let id = d.id.clone();
        let collection = d.collection_id.clone();
        let editor = cx.new(|cx| Editor::new(d, w, cx));
        if let Some(mode) = self.prefs["urlDisplayMode"].as_str() {
            editor.update(cx, |e, cx| e.set_url_mode(mode, cx));
        }
        if let Some(panel) = self.prefs["requestEditorTabs"][&id].as_str() {
            editor.update(cx, |e, _| e.restore_panel(panel));
        }
        let subscription = cx.subscribe_in(&editor, w, |this, editor, ev: &EditorEvent, w, cx| {
            let Some(i) = this.tabs.iter().position(|t| t.editor == *editor) else {
                return;
            };
            match ev {
                EditorEvent::Panel(panel) => {
                    this.prefs["requestEditorTabs"][&this.tabs[i].id] = json!(panel);
                    this.persist(cx);
                }
                EditorEvent::TabLabel => cx.notify(),
                EditorEvent::Changed => {
                    let t = &mut this.tabs[i];
                    t.edit += 1;
                    if !t.dirty {
                        t.dirty = true;
                        cx.notify()
                    }
                    if Some(i) == this.active {
                        #[cfg(target_os = "macos")]
                        this.prepare_edit(w, cx);
                        this.resolve(cx)
                    }
                }
                EditorEvent::Send => this.send(w, cx),
                EditorEvent::Save => this.save(w, cx),
                EditorEvent::CopyCurl(values) => this.curl(*values, w, cx),
                EditorEvent::Variables => this.show_variables(w, cx),
            }
        });
        self.tabs.push(Tab {
            id,
            collection,
            editor,
            response: None,
            dirty: false,
            edit: 0,
            saving: false,
            sending: false,
            _subscription: subscription,
        });
        self.select(self.tabs.len() - 1, w, cx);
    }
    fn select(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.opening += 1;
        if self.active == Some(i) {
            self.reveal_active(cx);
            self.tab_scroll.scroll_to_item(i);
            cx.notify();
            return;
        }
        self.preview = None;
        self.active = Some(i);
        self.tab_scroll.scroll_to_item(i);
        self.panel = Default::default();
        self.message = None;
        self.show_conflict(cx);
        let t = &self.tabs[i];
        self.viewer = t
            .response
            .clone()
            .map(|r| cx.new(|cx| Viewer::new(r, self.state.clone(), w, cx)));
        if t.collection != self.catalog.active {
            self.reload(Some(t.collection.clone()), w, cx)
        } else {
            self.reveal_active(cx);
            self.resolve(cx)
        }
        cx.notify();
    }
    fn close(&mut self, i: usize, force: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !force && (self.tabs[i].sending || self.tabs[i].saving) {
            self.message = Some("Wait for the request to finish before closing it.".into());
            cx.notify();
            return;
        }
        if self.tabs[i].dirty && !force {
            self.panel(navigation::Panel::Discard(self.tabs[i].id.clone()), w, cx);
            cx.notify();
            return;
        }
        let tab = self.tabs.remove(i);
        self.sync.forget(&tab.id);
        req::discard_responses(
            DiscardResponsesInput {
                request_ids: vec![tab.id],
            },
            &self.state,
        );
        if self.active == Some(i) {
            self.active = None;
            self.viewer = None;
            if !self.tabs.is_empty() {
                self.select(i.min(self.tabs.len() - 1), w, cx)
            }
        } else if let Some(active) = self.active.as_mut().filter(|n| **n > i) {
            *active -= 1
        }
        cx.notify();
    }
    // On macOS GPUI presents a prepared scene at the next display tick.
    // Start layout after input events have flushed, while the CPU is awake.
    // Coalesce bursts and let the normal frame loop pick up later edits.
    #[cfg(target_os = "macos")]
    fn prepare_edit(&self, w: &Window, cx: &mut App) {
        if !w.is_window_active() || self.preparing.replace(true) {
            return;
        }
        let pending = self.preparing.clone();
        let reset = pending.clone();
        w.on_next_frame(move |_, _| reset.set(false));
        w.spawn(cx, async move |cx| {
            let _ = cx.update(|w, cx| {
                if pending.get() && w.is_window_active() {
                    w.draw(cx).clear();
                }
            });
        })
        .detach();
    }

    fn clear_previews(&mut self, cx: &mut Context<Self>) {
        self.preview = None;
        for t in &self.tabs {
            t.editor.update(cx, |e, cx| e.clear_preview(cx));
        }
    }
    fn resolve(&mut self, cx: &mut Context<Self>) {
        if self.environment_unavailable() {
            self.clear_previews(cx);
            return;
        }
        self.preview = None;
        let Some(t) = self.tab() else { return };
        let editor = t.editor.clone();
        let env = self.env();
        let state = self.state.clone();
        self.preview = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let detail = editor.read_with(cx, |e, cx| e.detail(cx));
            if let Ok(Ok(preview)) =
                tokio::task::spawn_blocking(move || req::resolve_request(detail, env, &state)).await
            {
                editor.update(cx, |e, cx| e.set_preview(preview, cx));
            }
        }));
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_tab(None, w, cx)
    }

    fn curl(&mut self, values: bool, w: &mut Window, cx: &mut Context<Self>) {
        if values && !self.can_send(cx) {
            return;
        }
        let Some(t) = self.tab() else { return };
        let d = t.editor.read(cx).detail(cx);
        let env = self.env();
        self.background(
            w,
            cx,
            move |s| Ok(req::request_as_curl(d, env, values, s)?),
            |this, text, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.message = Some("Copied cURL to clipboard".into());
            },
        );
    }
    fn send(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let environment_id = self.env();
        let Some(t) = self.active.map(|i| &mut self.tabs[i]) else {
            return;
        };
        if t.sending || self.catalog.active != t.collection {
            return;
        }
        t.sending = true;
        let editor = t.editor.clone();
        editor.update(cx, |e, cx| e.set_sending(true, cx));
        let request = editor.read(cx).detail(cx);
        let state = self.state.clone();
        self.message = None;
        let task = tokio::spawn(async move {
            req::send_request(
                SendRequestInput {
                    request,
                    environment_id,
                },
                &state,
            )
            .await
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| Ok(r?));
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(i) = this.tabs.iter().position(|t| t.editor == editor) else {
                    return;
                };
                this.tabs[i].sending = false;
                editor.update(cx, |e, cx| e.set_sending(false, cx));
                if editor.read(cx).revision().is_some() {
                    this.refresh_repositories(w, cx);
                }
                match result {
                    Ok(r) => {
                        if this.active == Some(i) {
                            this.viewer = Some(
                                cx.new(|cx| Viewer::new(r.clone(), this.state.clone(), w, cx)),
                            );
                            this.resolve(cx);
                        }
                        this.tabs[i].response = Some(r);
                    }
                    Err(e) => this.message = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn show_variables(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = &self.variables {
            v.update(cx, |v, cx| v.close(cx));
            return;
        }
        self.panel = Default::default();
        self.preview = None;
        let keys = self
            .tab()
            .map(|t| t.editor.read(cx).variable_keys())
            .unwrap_or_default();
        let entity = cx.new(|cx| {
            Variables::new(
                self.state.clone(),
                self.collection().cloned(),
                self.env(),
                w,
                cx,
            )
            .with_request_keys(keys)
        });
        cx.subscribe_in(&entity, w, |this, _, ev: &VariableEvent, w, cx| {
            match ev {
                VariableEvent::Close => {
                    this.variables = None;
                    this.clear_previews(cx);
                    this.resolve(cx);
                    this.show_conflict(cx);
                }
                VariableEvent::Refresh(data) => this.apply_refresh(data.clone(), w, cx),
                VariableEvent::Changed(env) => {
                    this.clear_previews(cx);
                    this.prefs["activeEnvironmentIds"][&this.catalog.active] = json!(env);
                    this.persist(cx);
                    this.reload(None, w, cx);
                }
            }
            cx.notify();
        })
        .detach();
        self.variables = Some(entity);
        cx.notify();
    }
}
