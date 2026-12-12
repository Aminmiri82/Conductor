use super::{navigation::Row, CollectionNode, CollectionNodeKind};
use std::cmp::Reverse;

/// Built lazily on the first query. Collapsed folders remain searchable.
pub(super) struct Candidate {
    row: Row,
    name: String,
    path: String,
}
pub(super) fn index(nodes: &[CollectionNode]) -> Vec<Candidate> {
    fn visit(nodes: &[CollectionNode], path: &str, out: &mut Vec<Candidate>) {
        for node in nodes {
            match &node.kind {
                CollectionNodeKind::Folder { children } => {
                    visit(children, &format!("{path}{} / ", node.name), out)
                }
                CollectionNodeKind::Request { request_id, method } => out.push(Candidate {
                    row: Row {
                        id: node.id.clone(),
                        name: node.name.clone(),
                        depth: 0,
                        position: node.position,
                        request: Some(request_id.clone()),
                        method: method.clone(),
                        parent: node.parent_id.clone(),
                    },
                    name: node.name.to_lowercase(),
                    path: format!("{method} {path}{}", node.name).to_lowercase(),
                }),
            }
        }
    }
    let mut result = vec![];
    visit(nodes, "", &mut result);
    result
}
fn word(text: &str, term: &str) -> usize {
    let mut inside = 0;
    for (pos, _) in text.match_indices(term) {
        if pos == 0 || !text.as_bytes()[pos - 1].is_ascii_alphanumeric() {
            return 2;
        }
        inside = 1;
    }
    inside
}
fn score(name: &str, path: &str, terms: &[&str]) -> usize {
    let mut result = 0;
    for term in terms {
        let points = if name.starts_with(term) {
            8
        } else {
            match word(name, term) {
                2 => 6,
                1 => 4,
                _ => word(path, term),
            }
        };
        if points == 0 {
            let mut chars = path.chars();
            return usize::from(
                terms
                    .iter()
                    .flat_map(|t| t.chars())
                    .all(|ch| chars.any(|c| c == ch)),
            );
        }
        result += points * 2;
    }
    result
}
pub(super) fn search(candidates: &[Candidate], query: &str, rows: &mut Vec<Row>) {
    let terms = query.split_whitespace().collect::<Vec<_>>();
    let mut matches = candidates
        .iter()
        .filter_map(|c| {
            let points = score(&c.name, &c.path, &terms);
            (points > 0).then_some((Reverse(points), c))
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|m| m.0);
    rows.extend(matches.into_iter().map(|(_, c)| c.row.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn word_matches_in_names_beat_folder_hits_and_fuzzy_matches() {
        let query = ["user"];
        let name = score("delete user", "delete users / delete user", &query);
        let folder = score("list members", "get users / list members", &query);
        let fuzzy = score("unseen records", "get unseen records", &query);
        assert!(name > folder && folder > fuzzy && fuzzy > 0);
    }
    #[test]
    fn method_and_name_can_satisfy_different_terms() {
        assert!(score("create order", "post create order", &["post", "order"]) > 0);
        assert_eq!(
            score("create order", "post create order", &["post", "user"]),
            0
        );
        assert!(score("create order", "post create order", &["crord"]) > 0);
    }
}
