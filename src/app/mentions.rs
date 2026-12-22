//! `[@Name](#agent/<id>)` tags: the user points this chat's agent at another open chat.
use super::*;

/// Why one session may message another outside its own family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Contact {
    /// The user tagged the target in this chat's composer.
    Tagged,
    /// The target was messaged by a chat the user tagged it from, so it may answer.
    Reply,
}

const NAME_CHARS: usize = 40;

/// Markdown link the composer renders as `@Name`. Link syntax in a chat title is dropped.
pub(super) fn tag(name: &str, id: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !matches!(c, '[' | ']' | '\\' | '`' | '<' | '>' | '*' | '_'))
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = clean.chars().take(NAME_CHARS).collect();
    if short.len() < clean.len() {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    let label = if short.is_empty() { id } else { &short };
    format!("[@{label}](#agent/{id})")
}

/// Byte range, label (with `@`) and agent ID of each tag.
fn parse(text: &str) -> Vec<(std::ops::Range<usize>, &str, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find("[@").map(|i| from + i) {
        from = start + 2;
        let Some(close) = text[from..].find(']').map(|i| from + i) else {
            break;
        };
        let rest = &text[close + 1..];
        let Some(end) = rest
            .starts_with("(#agent/")
            .then(|| rest.find(')'))
            .flatten()
        else {
            continue;
        };
        if let Some(id) = crate::markdown::parse_agent_link(&rest[1..end]) {
            out.push((start..close + 1 + end + 1, &text[start + 1..close], id));
            from = close + 1 + end + 1;
        }
    }
    out
}

/// Tags as plain `@Name`, for titles and one-line previews.
pub(super) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, label, _) in parse(text) {
        out.push_str(&text[from..range.start]);
        out.push_str(label);
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

impl Pui {
    /// Another chat that can receive a message now: running, or idle with its process released.
    fn taggable(&self, id: &str) -> bool {
        id != self.agents.active
            && self
                .agents
                .nodes
                .get(id)
                .is_some_and(|n| !n.stopped && !n.background && n.factory_owner.is_none())
            && (self.agents.idle.dormant.contains(id)
                || self
                    .agents
                    .parked
                    .get(id)
                    .is_some_and(|chat| chat.client.is_some()))
    }
    /// Open chats matching `query`, most recently active first: (id, name, detail).
    pub(super) fn tag_candidates(&self, query: &str) -> Vec<(String, String, String)> {
        // Agent IDs are local to a window; a mirrored chat runs in another one.
        if self.is_mirror() {
            return Vec::new();
        }
        let mut found: Vec<_> = self
            .agents
            .nodes
            .values()
            .filter(|n| self.taggable(&n.id))
            .filter_map(|n| {
                let name = n
                    .path
                    .as_deref()
                    .and_then(|p| self.chat_prefs(p))
                    .and_then(|meta| meta.title.clone())
                    .unwrap_or_else(|| n.name.clone());
                (name.to_lowercase().contains(query) || n.id == query).then(|| {
                    let detail = format!("{} · {}", n.status, sessions::project_name(&n.cwd));
                    (n.last_activity.max(n.created), n.id.clone(), name, detail)
                })
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        found
            .into_iter()
            .take(6)
            .map(|(_, id, name, detail)| (id, name, detail))
            .collect()
    }
    /// Call only with text the user sent from the composer. Quotes, agent output and host
    /// prompts must never grant contact with another chat.
    pub(super) fn grant_tagged(&mut self, draft: &str) {
        let source = self.agents.active.clone();
        let ids: Vec<String> = parse(draft)
            .into_iter()
            .filter(|(_, _, id)| self.taggable(id))
            .map(|(_, _, id)| id.to_owned())
            .collect();
        for id in ids {
            self.agents
                .contacts
                .insert((source.clone(), id), Contact::Tagged);
        }
    }
    pub(super) fn contact(&self, source: &str, target: &str) -> Option<Contact> {
        self.agents
            .contacts
            .get(&(source.to_owned(), target.to_owned()))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_roundtrip_and_titles_cannot_break_the_link() {
        let text = format!(
            "Ask {} then {}",
            tag("Fix [UI] `now`\nplease", "agent-5"),
            tag(&"界".repeat(60), "agent-6")
        );
        let ids: Vec<_> = parse(&text).into_iter().map(|(_, _, id)| id).collect();
        assert_eq!(ids, ["agent-5", "agent-6"]);
        assert!(plain(&text).starts_with("Ask @Fix UI now please then @界"));
        assert!(!plain(&text).contains("#agent"));
        assert_eq!(tag("[]", "agent-7"), "[@agent-7](#agent/agent-7)");
        for other in [
            "[@x](https://a.b)",
            "[@x]",
            "[@",
            "[x](#agent/agent-1)",
            "@agent-1",
        ] {
            assert!(parse(other).is_empty(), "{other}");
            assert_eq!(plain(other), other);
        }
    }
}
