//! The backend delivers repository changes once, including changes noticed
//! during a save. Reconcile every open tab, even those outside the active tree.
use super::{navigation::Panel, *};
use gpui_component::{button::*, v_flex, Disableable, Sizable};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct RepoSync {
    linked: HashMap<String, String>,
    refreshing: bool,
    again: bool,
    conflicts: HashMap<String, Option<String>>,
    loading: HashMap<String, String>,
}

impl RepoSync {
    pub(super) fn retire(&mut self, id: &str) {
        self.loading.remove(id);
        self.conflicts.insert(id.to_owned(), None);
    }

    pub(super) fn removed(&self, id: &str) -> bool {
        self.conflicts.get(id) == Some(&None)
    }

    pub(super) fn updating(&self, id: &str) -> bool {
        self.refreshing || self.loading.contains_key(id)
    }

    pub(super) fn forget(&mut self, id: &str) {
        self.conflicts.remove(id);
        self.loading.remove(id);
    }
}

#[derive(Debug, PartialEq)]
enum Reconcile {
    Current,
    Conflict,
    Reload,
    Close,
}

fn reconcile(current: Option<&str>, incoming: Option<&str>, dirty: bool) -> Reconcile {
    if incoming.is_some() && current == incoming {
        Reconcile::Current
    } else if dirty {
        Reconcile::Conflict
    } else if incoming.is_none() {
        Reconcile::Close
    } else {
        Reconcile::Reload
    }
}

impl Workspace {
    pub(super) fn watch_repositories(&self, w: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.refresh_repositories(w, cx);
            }
        })
        .detach();
    }

    // One initial refresh per set of checkouts, including newly relinked roots.
    pub(super) fn initial_refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let linked = self
            .catalog
            .collections
            .iter()
            .filter_map(|c| {
                c.repository
                    .as_ref()
                    .map(|repo| (c.id.clone(), repo.root.clone()))
            })
            .collect::<HashMap<_, _>>();
        if linked != self.sync.linked {
            self.sync.linked = linked;
            self.refresh_repositories(w, cx);
        }
    }

    pub(super) fn refresh_repositories(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sync.refreshing {
            self.sync.again = true;
            return;
        }
        let linked: Vec<_> = self
            .catalog
            .collections
            .iter()
            .filter(|c| c.repository.is_some())
            .cloned()
            .collect();
        if linked.is_empty() {
            return;
        }
        self.sync.refreshing = true;
        self.background(
            w,
            cx,
            move |s| Ok(col::refresh_repositories(linked, s)),
            |this, result, w, cx| {
                this.sync.refreshing = false;
                match result {
                    Ok(data) => this.apply_refresh(data, w, cx),
                    Err(error) => this.message = Some(error.to_string()),
                }
                if std::mem::take(&mut this.sync.again) {
                    this.refresh_repositories(w, cx);
                }
            },
        );
    }

    pub(super) fn apply_refresh(
        &mut self,
        data: col::RepositoryRefresh,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vars_changed = !data.changed_environment_ids.is_empty()
            || data
                .changed_variable_collection_ids
                .contains(&self.catalog.active);
        let catalog_changed = data.collections.is_some()
            || data.changed_collection_ids.contains(&self.catalog.active)
            || !data.changed_environment_ids.is_empty();
        let mut reload = vec![];
        let mut close = vec![];
        let mut active_conflict = false;
        for change in data.changed_requests {
            let id = change.request_id;
            let Some(i) = self.tabs.iter().position(|tab| tab.id == id) else {
                continue;
            };
            let tab = &self.tabs[i];
            let disposition = reconcile(
                tab.editor.read(cx).revision(),
                change.revision.as_deref(),
                tab.dirty || tab.saving,
            );
            self.sync.forget(&id);
            if matches!(&self.panel,Panel::Conflict(key) if *key==id) {
                self.panel = Panel::None;
            }
            match disposition {
                Reconcile::Current => {}
                Reconcile::Close => close.push(i),
                Reconcile::Conflict => {
                    self.sync.conflicts.insert(id, change.revision);
                    active_conflict |= self.active == Some(i);
                }
                Reconcile::Reload => {
                    let revision = change.revision.expect("existing request");
                    self.sync.loading.insert(id.clone(), revision.clone());
                    reload.push((id, revision));
                }
            }
        }
        close.sort_unstable();
        close.dedup();
        for index in close.into_iter().rev() {
            self.close(index, true, w, cx);
        }
        if !reload.is_empty() {
            self.background(
                w,
                cx,
                move |s| {
                    Ok(reload
                        .into_iter()
                        .map(|(id, revision)| {
                            let result = req::get_request(id.clone(), s);
                            (id, revision, result)
                        })
                        .collect::<Vec<_>>())
                },
                |this, loaded, w, cx| {
                    for (id, revision, result) in loaded {
                        // A second refresh, save or tab close retires this load.
                        if this.sync.loading.get(&id) != Some(&revision) {
                            continue;
                        }
                        this.sync.loading.remove(&id);
                        let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) else {
                            continue;
                        };
                        match result {
                            Ok(detail) if !tab.dirty && !tab.saving => {
                                tab.editor
                                    .update(cx, |editor, cx| editor.replace_request(detail, w, cx));
                            }
                            Ok(detail) => {
                                this.sync.conflicts.insert(id, detail.repository_revision);
                                this.show_conflict(cx);
                            }
                            Err(error) => this.message = Some(error.to_string()),
                        }
                    }
                    this.resolve(cx);
                },
            );
        }
        if vars_changed {
            self.clear_previews(cx);
            if let Some(vars) = &self.variables {
                vars.update(cx, |vars, cx| vars.refresh(cx));
            }
            self.resolve(cx);
        }
        if catalog_changed {
            self.reload(None, w, cx);
        }
        if active_conflict {
            self.show_conflict(cx);
        }
        cx.notify();
    }

    pub(super) fn has_conflict(&self, id: &str) -> bool {
        self.sync.conflicts.contains_key(id)
    }

    pub(super) fn show_conflict(&mut self, cx: &mut Context<Self>) {
        if self.variables.is_none() && matches!(self.panel, Panel::None) {
            if let Some(tab) = self.tab().filter(|tab| self.has_conflict(&tab.id)) {
                self.panel = Panel::Conflict(tab.id.clone());
                cx.notify();
            }
        }
    }

    pub(super) fn save_tab(
        &mut self,
        overwrite: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.active else { return };
        let tab = &mut self.tabs[i];
        if tab.saving {
            return;
        }
        if overwrite.is_none() && self.sync.conflicts.contains_key(&tab.id) {
            self.show_conflict(cx);
            return;
        }
        tab.saving = true;
        let editor = tab.editor.clone();
        let edit = tab.edit;
        let mut detail = editor.read(cx).detail(cx);
        if overwrite.is_some() {
            detail.repository_revision = overwrite;
        }
        self.background(
            w,
            cx,
            move |s| Ok(req::save_request(detail, s)),
            move |this, result, w, cx| {
                let index = this.tabs.iter().position(|t| t.editor == editor);
                if let Some(i) = index {
                    this.tabs[i].saving = false;
                }
                let refresh = match result {
                    Ok(req::SaveRequestResult::Saved { revision, refresh }) => {
                        if let Some(i) = index {
                            let tab = &mut this.tabs[i];
                            this.sync.forget(&tab.id);
                            editor.update(cx, |e, _| e.set_revision(revision));
                            if tab.edit == edit {
                                tab.dirty = false;
                            }
                            this.message = None;
                        }
                        this.reload(None, w, cx);
                        refresh
                    }
                    Ok(req::SaveRequestResult::Conflict { revision, refresh }) => {
                        if let Some(i) = index {
                            let tab = &mut this.tabs[i];
                            tab.dirty = true;
                            this.sync.conflicts.insert(tab.id.clone(), revision);
                            if this.active == Some(i) {
                                this.show_conflict(cx);
                            }
                        }
                        refresh
                    }
                    Ok(req::SaveRequestResult::Failed { message, refresh }) => {
                        this.message = Some(message);
                        Some(refresh)
                    }
                    Err(error) => {
                        this.message = Some(error.to_string());
                        this.refresh_repositories(w, cx);
                        None
                    }
                };
                if let Some(data) = refresh {
                    this.apply_refresh(data, w, cx);
                }
            },
        );
    }

    fn reload_conflict(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let Some(revision) = self.sync.conflicts.get(&id).cloned() else {
            return;
        };
        self.panel = Panel::None;
        let Some(revision) = revision else {
            self.close(i, true, w, cx);
            return;
        };
        let editor = self.tabs[i].editor.clone();
        let edit = self.tabs[i].edit;
        self.background(
            w,
            cx,
            move |s| Ok(req::get_request(id, s)?),
            move |this, detail, w, cx| {
                let Some(tab) = this.tabs.iter_mut().find(|t| t.editor == editor) else {
                    return;
                };
                if tab.edit != edit
                    || tab.saving
                    || this.sync.conflicts.get(&tab.id) != Some(&Some(revision))
                {
                    this.show_conflict(cx);
                    return;
                }
                this.sync.forget(&tab.id);
                editor.update(cx, |e, cx| e.replace_request(detail, w, cx));
                tab.dirty = false;
                this.resolve(cx);
            },
        );
    }

    fn save_copy(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tab.saving || tab.sending {
            return;
        }
        self.panel = Panel::None;
        tab.saving = true;
        let editor = tab.editor.clone();
        let edit = tab.edit;
        let detail = editor.read(cx).detail(cx);
        self.background(
            w,
            cx,
            move |state| {
                Ok(req::save_repository_request_as_new(detail, state)
                    .and_then(|created| req::get_request(created.request_id, state)))
            },
            move |this, result, w, cx| {
                let Some(index) = this.tabs.iter().position(|t| t.editor == editor) else {
                    return;
                };
                let tab = &mut this.tabs[index];
                tab.saving = false;
                match result {
                    Ok(saved) => {
                        this.sync.forget(&id);
                        tab.id = saved.id.clone();
                        tab.response = None;
                        if this.active == Some(index) {
                            this.viewer = None;
                        }
                        // Keystrokes during the save belong to the new copy.
                        let detail = if tab.edit == edit {
                            tab.dirty = false;
                            saved
                        } else {
                            RequestDetail {
                                id: saved.id,
                                repository_revision: saved.repository_revision,
                                ..editor.read(cx).detail(cx)
                            }
                        };
                        editor.update(cx, |e, cx| e.replace_request(detail, w, cx));
                        req::discard_responses(
                            DiscardResponsesInput {
                                request_ids: vec![id],
                            },
                            &this.state,
                        );
                        this.reload(None, w, cx);
                    }
                    Err(error) => this.message = Some(error.to_string()),
                }
            },
        );
    }

    pub(super) fn conflict_view(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(tab) = self.tab().filter(|tab| tab.id == id) else {
            return div().into_any_element();
        };
        let Some(revision) = self.sync.conflicts.get(id) else {
            return div().into_any_element();
        };
        let mut body=v_flex().gap_2().child(if revision.is_some(){
            "Your draft has unsaved edits. Reload the disk version, overwrite it with your draft, or keep both."
        }else{
            "This request was removed on disk. Save the draft as a new request or discard it."
        });
        if let Some(revision) = revision.clone() {
            body = body.child(
                Button::new("overwrite")
                    .small()
                    .outline()
                    .label("Overwrite disk with my edits")
                    .disabled(tab.saving)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.panel = Panel::None;
                        this.save_tab(Some(revision.clone()), w, cx);
                    })),
            );
        }
        let copy = id.to_owned();
        let reload = id.to_owned();
        body.child(
            Button::new("copy")
                .small()
                .primary()
                .label("Save as a new request")
                .disabled(tab.saving || tab.sending)
                .on_click(cx.listener(move |this, _, w, cx| this.save_copy(copy.clone(), w, cx))),
        )
        .child(
            Button::new("discard")
                .small()
                .danger()
                .label(if revision.is_some() {
                    "Discard edits and reload"
                } else {
                    "Discard draft and close"
                })
                .disabled(tab.saving)
                .on_click(
                    cx.listener(move |this, _, w, cx| this.reload_conflict(reload.clone(), w, cx)),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{reconcile, Reconcile};

    #[test]
    fn branch_changes_preserve_unsaved_edits_even_when_the_request_disappears() {
        assert_eq!(
            reconcile(Some("opened"), Some("other"), true),
            Reconcile::Conflict
        );
        assert_eq!(reconcile(Some("opened"), None, true), Reconcile::Conflict);
        assert_eq!(
            reconcile(Some("opened"), Some("opened"), true),
            Reconcile::Current
        );
    }

    #[test]
    fn clean_tabs_follow_external_edits_and_deletions() {
        assert_eq!(
            reconcile(Some("opened"), Some("other"), false),
            Reconcile::Reload
        );
        assert_eq!(reconcile(Some("opened"), None, false), Reconcile::Close);
    }
}
