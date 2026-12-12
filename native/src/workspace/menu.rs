use super::*;
use navigation::Panel;
actions!(
    conductor,
    [
        NewRequest,
        NewFolder,
        Open,
        Save,
        Duplicate,
        Send,
        Close,
        ToggleSidebar,
        FocusUrl,
        Settings,
        CheckUpdates,
        Find,
        Quit
    ]
);

pub fn install(view: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    #[cfg(all(feature = "perf-harness", target_os = "macos"))]
    bench::install(view, window, cx);
    #[cfg(any(feature = "agent", feature = "perf-harness"))]
    automation::start(view, window, cx).expect("start isolated control channel");
    macro_rules! command {
        ($action:ident,$key:literal,$label:literal) => {{
            let weak = view.downgrade();
            let handle = window.window_handle();
            cx.on_action(move |_: &$action, cx| {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| this.command($key, w, cx));
                    });
                });
            });
            cx.bind_keys([KeyBinding::new(concat!("secondary-", $key), $action, None)]);
            MenuItem::action($label, $action)
        }};
    }
    let app = Menu::new("Conductor").items([
        command!(Settings, ",", "Settings…"),
        command!(CheckUpdates, "shift-u", "Check for Updates…"),
        MenuItem::separator(),
        command!(Quit, "q", "Quit Conductor"),
    ]);
    let file = Menu::new("File").items([
        command!(NewRequest, "n", "New Request"),
        command!(NewFolder, "shift-n", "New Folder"),
        command!(Open, "o", "Open Request…"),
        command!(Duplicate, "d", "Duplicate Request"),
        command!(Save, "s", "Save Request"),
        command!(Send, "enter", "Send Request"),
        command!(Close, "w", "Close Tab"),
    ]);
    let view_menu = Menu::new("View").items([
        command!(ToggleSidebar, "b", "Toggle Sidebar"),
        command!(FocusUrl, "l", "Focus URL"),
        command!(Find, "f", "Find in Response"),
    ]);
    cx.set_menus([app, file, view_menu]);
    let view = view.downgrade();
    window.on_window_should_close(cx, move |w, cx| {
        view.update(cx, |this, cx| {
            if this.unsaved(cx) {
                this.panel(Panel::Quit, w, cx);
                false
            } else {
                true
            }
        })
        .unwrap_or(true)
    });
}
impl Workspace {
    fn unsaved(&self, cx: &App) -> bool {
        self.tabs.iter().any(|t| t.dirty || t.saving)
            || self
                .variables
                .as_ref()
                .is_some_and(|v| v.read(cx).has_pending_edits())
    }
    pub(super) fn key(&mut self, ev: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = &ev.keystroke.key;
        let mods = &ev.keystroke.modifiers;
        if key == "escape" && !matches!(self.panel, Panel::None) {
            self.panel(Panel::None, w, cx);
        } else if key == "enter" && self.prompt.is_some() {
            self.commit_panel(w, cx);
        } else if (mods.platform || mods.control) && key == "enter" && self.variables.is_none() {
            self.command("enter", w, cx);
        } else {
            return;
        }
        w.prevent_default();
        cx.stop_propagation();
    }
    fn command(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if key == "q" {
            if self.unsaved(cx) {
                self.panel(Panel::Quit, w, cx)
            } else {
                cx.quit()
            }
            return;
        }
        if self.variables.is_some() {
            if key == "w" {
                self.show_variables(w, cx)
            }
            return;
        }
        if !matches!(self.panel, Panel::None) {
            if key == "w" {
                self.panel(Panel::None, w, cx)
            }
            return;
        }
        match key {
            "n" | "shift-n" => self.create(key == "shift-n", w, cx),
            "s" => self.save(w, cx),
            "enter" => self.send(w, cx),
            "w" => {
                if let Some(i) = self.active {
                    self.close(i, false, w, cx)
                }
            }
            "d" => {
                if let Some(t) = self.tab() {
                    self.duplicate(t.id.clone(), w, cx)
                }
            }
            "l" => {
                if let Some(t) = self.tab() {
                    t.editor.update(cx, |e, cx| e.focus_url(w, cx))
                }
            }
            "f" => {
                if let Some(v) = &self.viewer {
                    v.update(cx, |v, cx| v.find(w, cx));
                }
            }
            "b" => self.sidebar = !self.sidebar,
            "o" => {
                self.sidebar = true;
                self.search.update(cx, |s, cx| s.focus(w, cx));
            }
            "shift-u" => {
                self.panel(Panel::Settings, w, cx);
                self.updates(false, w, cx);
            }
            "," => self.panel(Panel::Settings, w, cx),
            _ => {}
        }
        cx.notify();
    }
}
