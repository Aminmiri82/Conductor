//! A branch change can temporarily remove a selected environment. Never
//! substitute broader defaults for a missing one during a send.
use super::*;
use std::collections::BTreeMap;

fn remap(
    prefs: &mut Value,
    source: &str,
    destination: &str,
    ids: &BTreeMap<String, String>,
) -> bool {
    let Some(mapped) = prefs["activeEnvironmentIds"][source]
        .as_str()
        .and_then(|id| ids.get(id))
    else {
        return false;
    };
    prefs["activeEnvironmentIds"][destination] = json!(mapped);
    true
}

impl Workspace {
    pub(super) fn environment_unavailable(&self) -> bool {
        self.prefs["activeEnvironmentIds"][&self.catalog.active].is_string() && self.env().is_none()
    }

    pub(super) fn can_send(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.tab() else { return false };
        let reason = if tab.collection != self.catalog.active {
            "Wait for the collection to finish opening."
        } else if self.environment_unavailable() {
            "The selected environment is missing. Choose another or explicitly select No environment."
        } else if self.sync.removed(&tab.id) {
            "The request was removed on disk. Save the draft as a new request to continue."
        } else if tab.editor.read(cx).revision().is_some() && self.sync.updating(&tab.id) {
            "The repository is refreshing. Review the request and try again."
        } else {
            return true;
        };
        self.message = Some(reason.into());
        cx.notify();
        false
    }

    pub(super) fn can_link(&mut self, source: &str, cx: &mut Context<Self>) -> bool {
        if self
            .tabs
            .iter()
            .any(|t| t.collection == source && (t.dirty || t.saving || t.sending))
        {
            self.message = Some(
                "Save or close this collection’s drafts and wait for pending sends before linking."
                    .into(),
            );
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn adopt_collection(
        &mut self,
        data: ImportedCollection,
        source: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel = Default::default();
        let id = data.collection_id;
        if remap(&mut self.prefs, source, &id, &data.environment_id_map) {
            self.persist(cx);
        }
        let was_linked = self
            .catalog
            .collections
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.repository.is_some());
        let linked = data
            .collections
            .iter()
            .find(|c| c.id == id)
            .is_some_and(|c| c.repository.is_some());
        if was_linked == Some(!linked) {
            self.opening += 1;
            self.folder = None;
            self.expanded.clear();
            // Linking rewrites request ids. Unlinking keeps them and drops
            // their revision requirement. Preserve typing during either job.
            for index in (0..self.tabs.len()).rev() {
                let t = &self.tabs[index];
                if t.collection != id {
                    continue;
                }
                if !linked {
                    self.sync.forget(&t.id);
                    t.editor.update(cx, |editor, _| editor.set_revision(None));
                } else if t.dirty || t.saving {
                    self.sync.retire(&t.id);
                } else {
                    if self.active == Some(index) {
                        self.active = None;
                        self.viewer = None;
                        self.preview = None;
                    }
                    self.close(index, true, w, cx);
                }
            }
            self.show_conflict(cx);
        }
        self.reload(Some(id), w, cx);
        if linked && was_linked == Some(true) {
            // Reopening an existing checkout can defer changes to an already
            // open tab even if its path has stayed the same.
            self.refresh_repositories(w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{json, remap, BTreeMap};

    #[test]
    fn copying_a_collection_selects_the_corresponding_environment_without_changing_the_source() {
        let mut prefs = json!({"activeEnvironmentIds":{"source":"local"}});
        let ids = BTreeMap::from([("local".into(), "linked".into())]);
        assert!(remap(&mut prefs, "source", "copy", &ids));
        assert_eq!(
            prefs["activeEnvironmentIds"],
            json!({"source":"local","copy":"linked"})
        );
    }

    #[test]
    fn a_missing_environment_is_not_silently_cleared_by_linking() {
        let mut prefs = json!({"activeEnvironmentIds":{"source":"local"}});
        assert!(!remap(&mut prefs, "source", "source", &BTreeMap::new()));
        assert_eq!(prefs["activeEnvironmentIds"]["source"], "local");
        let ids = BTreeMap::from([("local".into(), "linked".into())]);
        assert!(remap(&mut prefs, "source", "source", &ids));
        assert_eq!(prefs["activeEnvironmentIds"]["source"], "linked");
    }
}
