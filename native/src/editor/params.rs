use conductor_lib::commands::models::{KeyValue, RequestDetail};
use std::collections::{HashMap, HashSet, VecDeque};

/// The resolver treats everything through the next `}}` as a variable name,
/// even if it includes URL delimiters. Keep the editor on that same grammar.
pub(super) fn template_parts(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        if let Some((literal, tail)) = rest.split_once("{{") {
            if let Some((name, after)) = tail.split_once("}}") {
                let variable = &rest[literal.len()..literal.len() + name.len() + 4];
                rest = after;
                return Some((literal, variable));
            }
        }
        Some((std::mem::take(&mut rest), ""))
    })
}

fn split_literal(text: &str, separator: char) -> impl Iterator<Item = &str> {
    let mut offset = 0;
    let mut start = 0;
    template_parts(text)
        .flat_map(move |(literal, variable)| {
            let base = offset;
            offset += literal.len() + variable.len();
            literal.match_indices(separator).map(move |(i, _)| base + i)
        })
        .chain(std::iter::once(text.len()))
        .map(move |end| {
            let piece = &text[start..end];
            start = end + separator.len_utf8();
            piece
        })
}

fn split_url(url: &str) -> (&str, &str, &str) {
    let main = split_literal(url, '#').next().unwrap();
    let path = split_literal(main, '?').next().unwrap();
    let tail = &main[path.len()..];
    (
        path,
        tail.strip_prefix('?').unwrap_or(""),
        &url[main.len()..],
    )
}

fn parse_part(part: &str) -> Option<KeyValue> {
    let mut encoded = String::new();
    let part = if part.contains("{{") {
        for (literal, variable) in template_parts(part) {
            encoded.push_str(literal);
            encoded.extend(form_urlencoded::byte_serialize(variable.as_bytes()));
        }
        encoded.as_str()
    } else {
        part
    };
    let (key, value) = form_urlencoded::parse(part.as_bytes()).next()?;
    (!key.is_empty()).then(|| KeyValue {
        key: key.into_owned(),
        value: value.into_owned(),
        enabled: true,
    })
}

fn valid_key(key: &str) -> bool {
    key.as_bytes()
        .first()
        .is_some_and(|first| *first == b'_' || first.is_ascii_alphabetic())
        && key.bytes().all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

fn path_keys(path: &str) -> impl Iterator<Item = &str> {
    let mut seen = HashSet::new();
    split_literal(path, '/').filter_map(move |segment| {
        let key = segment.strip_prefix(':')?;
        (valid_key(key) && seen.insert(key)).then_some(key)
    })
}

fn path_rows(path: &str, rows: &mut Vec<KeyValue>) -> bool {
    if path_keys(path).eq(rows.iter().map(|row| row.key.as_str())) {
        return false;
    }
    let mut previous: HashMap<_, _> = rows.drain(..).map(|row| (row.key.clone(), row)).collect();
    rows.extend(path_keys(path).map(|key| {
        previous.remove(key).unwrap_or_else(|| KeyValue {
            key: key.into(),
            value: String::new(),
            enabled: true,
        })
    }));
    true
}

fn with_query(path: &str, query: &str, fragment: &str) -> String {
    if query.is_empty() {
        format!("{path}{fragment}")
    } else {
        format!("{path}?{query}{fragment}")
    }
}

/// Postman includes disabled rows in its URL. Conductor only writes enabled
/// rows, so a saved disabled occurrence of a repeated key must not steal an
/// enabled occurrence on reopen. Never re-encode untouched URL components.
pub(super) fn load(request: &mut RequestDetail) {
    let (path, query, fragment) = split_url(&request.url);
    path_rows(path, &mut request.path_params);
    let mut by_key: HashMap<_, VecDeque<_>> = HashMap::new();
    let mut enabled: HashMap<_, usize> = HashMap::new();
    for (i, row) in request.query.iter().enumerate() {
        by_key.entry(&row.key).or_default().push_back(i);
        *enabled.entry(&row.key).or_default() += usize::from(row.enabled);
    }
    let entries: Vec<_> = split_literal(query, '&')
        .map(|part| (part, parse_part(part)))
        .collect();
    let mut counts = HashMap::new();
    for (_, row) in &entries {
        if let Some(row) = row {
            *counts.entry(row.key.as_str()).or_insert(0) += 1;
        }
    }
    for (key, indices) in &mut by_key {
        if counts.get(key.as_str()).copied().unwrap_or_default() <= enabled[key] {
            indices.retain(|i| request.query[*i].enabled);
        }
    }
    let mut kept = Vec::new();
    let mut rows = Vec::new();
    let mut matched = vec![false; request.query.len()];
    let mut removed = false;
    for (part, entry) in entries {
        if let Some(mut row) = entry {
            if let Some(i) = by_key.get_mut(&row.key).and_then(VecDeque::pop_front) {
                matched[i] = true;
                row.enabled = request.query[i].enabled;
            }
            if row.enabled {
                kept.push(part);
            } else {
                removed = true;
            }
            rows.push(row);
        } else if !part.is_empty() {
            kept.push(part);
        }
    }
    if removed {
        request.url = with_query(path, &kept.join("&"), fragment);
    }
    rows.extend(request.query.drain(..).enumerate().filter_map(|(i, row)| {
        (!matched[i] && (!row.enabled || row.key.is_empty())).then_some(row)
    }));
    request.query = rows;
}

/// Only invalidate input entities for tables the URL edit actually changed.
pub(super) fn edit_url(request: &mut RequestDetail, url: String) -> (bool, bool) {
    let (old_path, old_query, _) = split_url(&request.url);
    let (path, query, _) = split_url(&url);
    let path_changed = old_path != path && path_rows(path, &mut request.path_params);
    let query_changed = old_query != query;
    if query_changed {
        let mut rows: Vec<_> = split_literal(query, '&').filter_map(parse_part).collect();
        rows.extend(
            request
                .query
                .drain(..)
                .filter(|row| !row.enabled || row.key.is_empty()),
        );
        request.query = rows;
    }
    request.url = url;
    (path_changed, query_changed)
}

pub(super) fn write_query(request: &mut RequestDetail) {
    let (path, _, fragment) = split_url(&request.url);
    let mut query = String::new();
    for row in request
        .query
        .iter()
        .filter(|row| row.enabled && !row.key.is_empty())
    {
        if !query.is_empty() {
            query.push('&');
        }
        for (part, sep) in [(&row.key, ""), (&row.value, "=")] {
            query.push_str(sep);
            for (literal, variable) in template_parts(part) {
                query.extend(form_urlencoded::byte_serialize(literal.as_bytes()));
                query.push_str(variable);
            }
        }
    }
    request.url = with_query(path, &query, fragment);
}

/// Leave partial and colliding keys in the active field only. If a rename
/// from id2 to id3 passed through id in the URL, both segments would change.
pub(super) fn rename_path(request: &mut RequestDetail, i: usize, next: String) -> bool {
    if !valid_key(&next) || request.path_params.iter().any(|row| row.key == next) {
        return false;
    }
    request.url = change_path(&request.url, &request.path_params[i].key, Some(&next));
    request.path_params[i].key = next;
    true
}

/// Only edit complete segments. Query values, fragments and longer tokens
/// such as ':identifier' are unrelated to a row named 'id'.
pub(super) fn change_path(url: &str, key: &str, next: Option<&str>) -> String {
    let (path, _, _) = split_url(url);
    let mut parts = Vec::new();
    let renamed = next.map(|name| format!(":{name}"));
    for segment in split_literal(path, '/') {
        if segment.strip_prefix(':') == Some(key) {
            if let Some(value) = &renamed {
                parts.push(value.as_str());
            }
        } else {
            parts.push(segment);
        }
    }
    parts.join("/") + &url[path.len()..]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(key: &str, value: &str, enabled: bool) -> KeyValue {
        KeyValue {
            key: key.into(),
            value: value.into(),
            enabled,
        }
    }

    #[test]
    fn disabled_occurrences_survive_postman_load_edits_and_reopen() {
        let mut r = RequestDetail {
            url: "{{base}}/items?id=1&id=2&flag&token={{token}}#top".into(),
            query: vec![row("id", "1", false), row("id", "2", true)],
            ..Default::default()
        };
        load(&mut r);
        assert_eq!(r.url, "{{base}}/items?id=2&flag&token={{token}}#top");
        load(&mut r);
        assert_eq!(r.url, "{{base}}/items?id=2&flag&token={{token}}#top");
        edit_url(&mut r, "/test?id=2&id=3&q=a+b%26c#top".into());
        assert_eq!(r.query[2].value, "a b&c");
        assert_eq!(r.query[3].value, "1");
        assert!(!r.query[3].enabled);
        write_query(&mut r);
        assert_eq!(r.url, "/test?id=2&id=3&q=a+b%26c#top");
    }

    #[test]
    fn a_partial_rename_does_not_merge_other_path_parameters() {
        let mut r = RequestDetail {
            url: "{{host}}/orgs/:id/members/:id2".into(),
            path_params: vec![row("id", "org", true), row("id2", "member", true)],
            ..Default::default()
        };
        rename_path(&mut r, 1, "id".into());
        rename_path(&mut r, 1, "id3".into());
        assert_eq!(r.url, "{{host}}/orgs/:id/members/:id3");
        load(&mut r);
        assert_eq!(r.path_params[0].value, "org");
        assert_eq!(r.path_params[1].value, "member");
    }

    #[test]
    fn path_edits_do_not_rename_longer_keys_or_query_values() {
        let url = "http://localhost:80/{{v}}/:id/:identifier/:id?q=:id#frag";
        let mut r = RequestDetail {
            url: url.into(),
            path_params: vec![row("id", "1", false)],
            ..Default::default()
        };
        load(&mut r);
        assert_eq!(r.path_params.len(), 2);
        assert_eq!(r.path_params[0].value, "1");
        assert!(!r.path_params[0].enabled);
        assert_eq!(
            change_path(url, "id", Some("new")),
            "http://localhost:80/{{v}}/:new/:identifier/:new?q=:id#frag"
        );
        assert_eq!(
            change_path(url, "id", None),
            "http://localhost:80/{{v}}/:identifier?q=:id#frag"
        );
    }

    #[test]
    fn url_separators_in_postman_names_do_not_change_the_query() {
        let mut r = RequestDetail {
            url: "https://api.test/{{token?name}}?debug={{hidden}}&q={{a&b#c+d}}#top".into(),
            query: vec![row("debug", "{{hidden}}", false)],
            ..Default::default()
        };
        load(&mut r);
        assert_eq!(r.url, "https://api.test/{{token?name}}?q={{a&b#c+d}}#top");
        assert_eq!(r.query.len(), 2);
        assert_eq!(r.query[1].value, "{{a&b#c+d}}");
        edit_url(&mut r, "{{host?key}}/:id?q={{a&b#c+d}}#bottom".into());
        assert_eq!(r.path_params[0].key, "id");
        assert_eq!(r.query[1].value, "{{a&b#c+d}}");
        write_query(&mut r);
        assert_eq!(r.url, "{{host?key}}/:id?q={{a&b#c+d}}#bottom");
    }

    #[test]
    fn query_in_fragment_does_not_get_sent() {
        let mut r = RequestDetail {
            url: "{{url}}/health#next?token=hidden".into(),
            ..Default::default()
        };
        load(&mut r);
        assert!(r.query.is_empty());
        r.query.push(row("word", "é +?", true));
        write_query(&mut r);
        assert_eq!(r.url, "{{url}}/health?word=%C3%A9+%2B%3F#next?token=hidden");
    }
}
