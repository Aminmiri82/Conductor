use super::*;

#[derive(Clone, Default)]
pub(super) enum Panel {
    #[default]
    None,
    Collections,
    Environments,
    Settings,
    Stats(String),
    Shortcuts,
    Manage,
    Node(String),
    Move(String),
    New,
    Rename,
    RenameFolder(String),
    Delete(String),
    DeleteCollection,
    Discard(String),
    Conflict(String),
    Quit,
    Publish(String, bool, Vec<RepositoryPublishScope>),
}
#[derive(Clone)]
pub(super) struct Row {
    pub position: i64,
    pub id: String,
    pub name: String,
    pub depth: usize,
    pub request: Option<String>,
    pub method: String,
    pub parent: Option<String>,
}
pub(super) fn flatten(
    tree: &[CollectionNode],
    depth: usize,
    expanded: Option<&HashSet<String>>,
    rows: &mut Vec<Row>,
) {
    for node in tree {
        let (request, method, children) = match &node.kind {
            CollectionNodeKind::Request { request_id, method } => {
                (Some(request_id.clone()), method.clone(), None)
            }
            CollectionNodeKind::Folder { children } => (None, String::new(), Some(children)),
        };
        rows.push(Row {
            position: node.position,
            id: node.id.clone(),
            name: node.name.clone(),
            depth,
            request,
            method,
            parent: node.parent_id.clone(),
        });
        if let Some(children) = children.filter(|_| expanded.is_none_or(|e| e.contains(&node.id))) {
            flatten(children, depth + 1, expanded, rows);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Pick {
    Import,
    Open,
    Create,
    Relink,
    Link,
    Copy,
}

impl Workspace {
    pub(super) fn collection(&self) -> Option<&CollectionSummary> {
        self.catalog
            .collections
            .iter()
            .find(|c| c.id == self.catalog.active)
    }
    pub(super) fn reload(
        &mut self,
        preferred: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load += 1;
        let token = self.load;
        let active = preferred.unwrap_or_else(|| self.catalog.active.clone());
        self.background(
            w,
            cx,
            move |s| {
                let collections = col::list_collections(s)?;
                let active = collections
                    .iter()
                    .find(|c| c.id == active)
                    .or(collections.first())
                    .map(|c| c.id.clone())
                    .unwrap_or_default();
                let tree = if active.is_empty() {
                    vec![]
                } else {
                    col::get_collection_tree(active.clone(), s)?
                };
                Ok(Catalog {
                    collections,
                    active,
                    tree,
                    environments: vars::list_environments(s)?,
                })
            },
            move |this, catalog, w, cx| {
                if token != this.load {
                    return;
                }
                let switched = catalog.active != this.catalog.active;
                if switched {
                    this.folder = None;
                    this.search.update(cx, |s, cx| s.set_value("", w, cx));
                    if this.tab().is_some_and(|t| t.collection != catalog.active) {
                        this.preview = None;
                        this.active = None;
                        this.viewer = None;
                    }
                    this.prefs["activeCollectionId"] = json!(catalog.active);
                    this.persist(cx);
                }
                this.loaded = true;
                this.candidates = None;
                this.catalog = catalog;
                this.initial_refresh(w, cx);
                this.filter(cx);
                if switched {
                    this.reveal_active(cx);
                }
                this.resolve(cx);
            },
        );
    }
    pub(super) fn reveal_active(&mut self, cx: &mut Context<Self>) {
        fn reveal(nodes: &[CollectionNode], id: &str, expanded: &mut HashSet<String>) -> bool {
            for node in nodes {
                match &node.kind {
                    CollectionNodeKind::Request { request_id, .. } if request_id == id => {
                        return true
                    }
                    CollectionNodeKind::Folder { children } if reveal(children, id, expanded) => {
                        expanded.insert(node.id.clone());
                        return true;
                    }
                    _ => {}
                }
            }
            false
        }
        let Some(active) = self.active else { return };
        let id = self.tabs[active].id.clone();
        let locate = |rows: &[Row]| {
            rows.iter()
                .position(|row| row.request.as_ref() == Some(&id))
        };
        let mut index = locate(&self.rows);
        if index.is_none()
            && self.search.read(cx).value().trim().is_empty()
            && reveal(&self.catalog.tree, &id, &mut self.expanded)
        {
            self.filter(cx);
            index = locate(&self.rows);
        }
        self.folder = index.and_then(|i| self.rows[i].parent.clone());
        if let Some(i) = index {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn filter(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        let query = self.search.read(cx).value().trim().to_lowercase();
        if query.is_empty() {
            flatten(&self.catalog.tree, 0, Some(&self.expanded), &mut self.rows);
        } else {
            let candidates = self
                .candidates
                .get_or_insert_with(|| search::index(&self.catalog.tree));
            search::search(candidates, &query, &mut self.rows);
        }
        cx.notify();
    }
    pub(super) fn choose_row(&mut self, row: Row, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = row.request {
            self.folder = row.parent;
            self.open(id, w, cx)
        } else {
            self.folder = if self.expanded.remove(&row.id) {
                row.parent
            } else {
                self.expanded.insert(row.id.clone());
                Some(row.id)
            };
            self.filter(cx);
        }
    }
    pub(super) fn panel(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        let initial = match &panel {
            Panel::New => Some(String::new()),
            Panel::Rename => self.collection().map(|c| c.name.clone()),
            Panel::RenameFolder(id) => self
                .rows
                .iter()
                .find(|r| &r.id == id)
                .map(|r| r.name.clone()),
            _ => None,
        };
        self.prompt = initial.map(|name| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("Name")
                    .default_value(name)
            });
            input.update(cx, |s, cx| s.focus(w, cx));
            input
        });
        if self.prompt.is_none() {
            self.focus.focus(w, cx);
        }
        self.panel = panel;
        cx.notify();
    }
    pub(super) fn create(&mut self, folder: bool, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.catalog.active.clone();
        if id.is_empty() {
            self.panel(Panel::New, w, cx);
            return;
        }
        let parent = self.folder.clone();
        let position = self
            .tab()
            .and_then(|t| {
                self.rows
                    .iter()
                    .find(|r| r.request.as_ref() == Some(&t.id) && r.parent == parent)
            })
            .map_or(i64::MAX, |r| r.position + 1);
        if let Some(p) = &parent {
            self.expanded.insert(p.clone());
        }
        self.panel = Panel::None;
        self.background(
            w,
            cx,
            move |s| {
                if folder {
                    Ok((
                        Some(col::create_folder(id, parent, position, s)?.node_id),
                        None,
                    ))
                } else {
                    Ok((
                        None,
                        Some(req::create_request(id, parent, position, s)?.request_id),
                    ))
                }
            },
            |this, (folder, id), w, cx| {
                this.reload(None, w, cx);
                if let Some(id) = id {
                    this.open(id, w, cx)
                }
                if let Some(folder) = folder {
                    this.folder = Some(folder.clone());
                    this.expanded.insert(folder.clone());
                    this.panel = Panel::RenameFolder(folder);
                    this.prompt =
                        Some(cx.new(|cx| InputState::new(w, cx).placeholder("New folder")));
                    this.prompt
                        .as_ref()
                        .unwrap()
                        .update(cx, |s, cx| s.focus(w, cx));
                }
            },
        );
    }
    pub(super) fn duplicate(&mut self, request_id: String, w: &mut Window, cx: &mut Context<Self>) {
        self.panel = Panel::None;
        self.background(
            w,
            cx,
            move |s| {
                Ok(req::duplicate_request(DuplicateRequestInput { request_id }, s)?.request_id)
            },
            |this, id, w, cx| {
                this.reload(None, w, cx);
                this.open(id, w, cx)
            },
        );
    }
    pub(super) fn commit_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.panel, Panel::Publish(..)) && !self.can_publish() {
            return;
        }
        let name = self
            .prompt
            .take()
            .map(|p| p.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let id = self.catalog.active.clone();
        let panel = std::mem::take(&mut self.panel);
        cx.notify();
        match panel {
            Panel::Quit => cx.quit(),
            Panel::Discard(key) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == key) {
                    self.close(i, true, w, cx)
                }
            }
            Panel::New => self.import(w, cx, move |s| Ok(col::create_collection(name, s)?)),
            Panel::Rename => self.mutate(w, cx, move |s| {
                col::rename_collection(id, name, s)?;
                Ok(())
            }),
            Panel::RenameFolder(key) => {
                if !name.is_empty() {
                    self.mutate(w, cx, move |s| Ok(col::rename_folder(key, name, s)?))
                }
            }
            Panel::DeleteCollection | Panel::Delete(_) => {
                let mut affected = HashSet::new();
                if let Panel::Delete(key) = &panel {
                    fn collect(
                        nodes: &[CollectionNode],
                        key: &str,
                        all: bool,
                        ids: &mut HashSet<String>,
                    ) {
                        for n in nodes {
                            let selected = all || n.id == key;
                            match &n.kind {
                                CollectionNodeKind::Request { request_id, .. } if selected => {
                                    ids.insert(request_id.clone());
                                }
                                CollectionNodeKind::Folder { children } => {
                                    collect(children, key, selected, ids)
                                }
                                _ => {}
                            }
                        }
                    }
                    collect(&self.catalog.tree, key, false, &mut affected);
                } else {
                    affected.extend(
                        self.tabs
                            .iter()
                            .filter(|t| t.collection == id)
                            .map(|t| t.id.clone()),
                    );
                }
                if self
                    .tabs
                    .iter()
                    .any(|t| affected.contains(&t.id) && (t.dirty || t.sending || t.saving))
                {
                    self.message =
                        Some("Save or close the affected requests before deleting.".into());
                    return;
                }
                self.background(
                    w,
                    cx,
                    move |s| {
                        if let Panel::Delete(key) = panel {
                            col::delete_node(key, s)?;
                        } else {
                            col::delete_collection(id, s)?;
                        }
                        Ok(())
                    },
                    move |this, (), w, cx| {
                        for i in (0..this.tabs.len()).rev() {
                            if affected.contains(&this.tabs[i].id) {
                                this.close(i, true, w, cx);
                            }
                        }
                        this.folder = None;
                        this.reload(None, w, cx)
                    },
                );
            }
            Panel::Publish(root, copy, preview) => {
                if !copy && !self.can_link(&id, cx) {
                    return;
                }
                let action = if copy {
                    RepositoryOpen::Copy {
                        source: id,
                        preview,
                    }
                } else {
                    RepositoryOpen::Link {
                        source: id,
                        preview,
                    }
                };
                self.import(w, cx, move |s| Ok(col::open_repository(root, action, s)?))
            }
            _ => {}
        }
    }
    pub(super) fn mutate(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
        job: impl FnOnce(&AppState) -> anyhow::Result<()> + Send + 'static,
    ) {
        self.background(w, cx, job, |this, (), w, cx| {
            this.panel = Panel::None;
            this.reload(None, w, cx)
        });
    }
    pub(super) fn import(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
        job: impl FnOnce(&AppState) -> anyhow::Result<ImportedCollection> + Send + 'static,
    ) {
        let source = self.catalog.active.clone();
        self.background(w, cx, job, move |this, data, w, cx| {
            this.adopt_collection(data, &source, w, cx)
        });
    }
    pub(super) fn pick(&mut self, pick: Pick, w: &mut Window, cx: &mut Context<Self>) {
        let files = matches!(pick, Pick::Import);
        let path = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: false,
            prompt: None,
        });
        let id = self.catalog.active.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = path.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let mut paths = match result {
                    Ok(Ok(Some(p))) => p,
                    Ok(Ok(None)) => return,
                    err => {
                        this.message = Some(format!("File picker failed {err:?}"));
                        cx.notify();
                        return;
                    }
                };
                let Some(path) = paths.pop() else { return };
                let root = path.to_string_lossy().into_owned();
                match pick {
                    Pick::Import => {
                        this.import(w, cx, move |s| Ok(col::import_postman_collection(root, s)?))
                    }
                    Pick::Open | Pick::Create => this.import(w, cx, move |s| {
                        Ok(col::open_repository(
                            root,
                            if matches!(pick, Pick::Open) {
                                RepositoryOpen::Open
                            } else {
                                RepositoryOpen::Create
                            },
                            s,
                        )?)
                    }),
                    Pick::Relink => this.mutate(w, cx, move |s| {
                        col::relink_repository(id, root, s)?;
                        Ok(())
                    }),
                    Pick::Link | Pick::Copy => this.background(
                        w,
                        cx,
                        move |s| Ok((col::preview_repository_publish(id.clone(), s)?, id)),
                        move |this, (preview, id), _, _| {
                            if this.catalog.active == id && matches!(this.panel, Panel::Manage) {
                                this.panel =
                                    Panel::Publish(root, matches!(pick, Pick::Copy), preview)
                            }
                        },
                    ),
                }
            });
        })
        .detach()
    }
    pub(super) fn export(&self, env: bool, w: &Window, cx: &mut Context<Self>) {
        let Some(collection) = self.collection() else {
            return;
        };
        let id = collection.id.clone();
        let path = cx.prompt_for_new_path(
            &dirs::home_dir().unwrap_or_default(),
            Some("collection.postman_collection.json"),
        );
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(path))) = path.await {
                let _ = this.update_in(cx, |this, w, cx| {
                    this.background(
                        w,
                        cx,
                        move |s| Ok(col::export_postman_collection(id, env, path, s)?),
                        |this, count, _, _| {
                            this.panel = Panel::None;
                            this.message =
                                Some(format!("Exported collection and {count} environments"));
                        },
                    )
                });
            }
        })
        .detach()
    }
}
