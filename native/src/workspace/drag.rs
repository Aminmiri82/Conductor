use super::*;
use navigation::Row;
#[derive(Clone)]
pub(super) struct TabDrag(pub String, pub String);
impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        label(&self.1, cx)
    }
}
impl Render for Row {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        label(&self.name, cx)
    }
}
fn label(text: &str, cx: &App) -> Div {
    div()
        .bg(cx.theme().popover)
        .text_color(cx.theme().foreground)
        .px_3()
        .py_1()
        .shadow_md()
        .rounded_md()
        .child(text.to_owned())
}
impl Workspace {
    pub(super) fn drop_tab(&mut self, source: &TabDrag, target: usize, cx: &mut Context<Self>) {
        let Some(from) = self.tabs.iter().position(|t| t.id == source.0) else {
            return;
        };
        if target == from {
            return;
        }
        let active = self.tab().map(|t| t.id.clone());
        let tab = self.tabs.remove(from);
        self.tabs.insert(target, tab);
        self.active = active.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        cx.notify();
    }
    pub(super) fn drop_row(
        &mut self,
        source: &Row,
        target: Option<&Row>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.is_some_and(|row| source.id == row.id) {
            return;
        }
        let (parent_id, position) = match target {
            Some(row) if row.request.is_none() => {
                self.expanded.insert(row.id.clone());
                (Some(row.id.clone()), i64::MAX)
            }
            Some(row) => (row.parent.clone(), row.position),
            None => (None, i64::MAX),
        };
        let input = MoveNodeInput {
            node_id: source.id.clone(),
            parent_id,
            position,
        };
        self.mutate(w, cx, move |s| Ok(col::move_node(input, s)?));
    }
}
