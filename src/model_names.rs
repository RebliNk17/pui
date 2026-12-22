//! Readable model names. Gateways often report the raw ID as the name
//! (`claude-opus-5-6`); display only — requests and preferences keep the ID.

const CLAUDE_FAMILIES: &[&str] = &["Opus", "Sonnet", "Haiku", "Fable", "Mythos"];
const VENDORS: &[&str] = &[
    "us",
    "eu",
    "apac",
    "global",
    "anthropic",
    "amazon",
    "meta",
    "mistral",
    "cohere",
    "openai",
];

/// `name` is whatever the provider reported; it wins unless it is just the ID.
pub fn display(name: &str, id: &str) -> String {
    let name = name.trim();
    if !name.is_empty() && name != id {
        let short = name.strip_prefix("Claude ").filter(|rest| {
            CLAUDE_FAMILIES
                .iter()
                .any(|family| rest.starts_with(family))
        });
        return match name.strip_prefix("GPT-") {
            Some(rest) => format!("GPT {rest}"),
            None => short.unwrap_or(name).to_owned(),
        };
    }
    from_id(id)
}

/// Matches the readable name, the reported name, the ID, or the provider.
pub fn matches(model: &crate::protocol::Model, query: &str) -> bool {
    let hay = format!(
        "{} {} {} {} {} {}",
        display(&model.name, &model.id),
        model.id,
        model.name,
        model.provider,
        crate::accounts::display_provider(&model.provider),
        model.label.as_deref().unwrap_or_default()
    )
    .to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| hay.contains(word))
}

fn from_id(id: &str) -> String {
    if id.contains(' ') {
        return id.to_owned();
    }
    let mut slug = id.rsplit('/').next().unwrap_or(id);
    while let Some((vendor, rest)) = slug.split_once('.') {
        if !VENDORS.contains(&vendor) {
            break;
        }
        slug = rest;
    }
    let mut words: Vec<String> = Vec::new();
    let mut date = None;
    let mut joinable = false;
    for part in slug.split(['-', '_']).filter(|part| !part.is_empty()) {
        let digits = part.bytes().all(|b| b.is_ascii_digit());
        if digits && part.len() == 8 && part.starts_with("20") {
            date = Some(format!("{}-{}-{}", &part[..4], &part[4..6], &part[6..]));
            joinable = false;
            continue;
        }
        let version = digits && part.len() <= 2 && !part.starts_with('0');
        // `5-6` is a version, `08-2024` is not.
        if version
            && joinable
            && let Some(last) = words.last_mut()
        {
            last.push('.');
            last.push_str(part);
            joinable = false;
            continue;
        }
        joinable = version;
        words.push(word(part));
    }
    if words.len() > 1 && words[0] == "Claude" {
        words.remove(0);
        // Older IDs put the version first: `claude-4-5-haiku`.
        if words.len() > 1 && words[0].starts_with(|c: char| c.is_ascii_digit()) {
            words.swap(0, 1);
        }
    }
    let mut name = words.join(" ");
    if name.is_empty() {
        name = id.to_owned();
    }
    match date {
        Some(date) => format!("{name} ({date})"),
        None => name,
    }
}

fn word(part: &str) -> String {
    let lower = part.to_ascii_lowercase();
    match lower.as_str() {
        "gpt" | "glm" | "oss" | "tts" | "vl" | "ai" | "it" => return lower.to_uppercase(),
        "minimax" => return "MiniMax".into(),
        "deepseek" => return "DeepSeek".into(),
        // OpenAI writes these lowercase.
        "4o" | "o1" | "o3" | "o4" => return lower,
        _ => {}
    }
    // Some IDs join the version: `glm5`.
    if ["gpt", "glm"].iter().any(|family| {
        lower
            .strip_prefix(family)
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    }) {
        return lower.to_uppercase();
    }
    // `120b` is a parameter count.
    if let Some(count) = lower.strip_suffix('b')
        && !count.is_empty()
        && count.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return format!("{count}B");
    }
    let mut chars = part.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_ids_become_readable_and_real_names_are_kept() {
        for (id, expected) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-sonnet-5", "Sonnet 5"),
            ("claude-sonnet-4-5-20250929", "Sonnet 4.5 (2025-09-29)"),
            ("claude-4-5-haiku", "Haiku 4.5"),
            ("us.anthropic.claude-opus-4-5", "Opus 4.5"),
            ("anthropic/claude-opus-5.5", "Opus 5.5"),
            ("gpt-6.2-sol", "GPT 6.2 Sol"),
            ("gpt-6.2-astra-runtime", "GPT 6.2 Astra Runtime"),
            ("gpt-oss-120b", "GPT OSS 120B"),
            ("gpt-4o-mini", "GPT 4o Mini"),
            ("gemini-3.5-flash-lite", "Gemini 3.5 Flash Lite"),
            ("deepseek-v4.1-flash", "DeepSeek V4.1 Flash"),
            ("minimax-m2.5", "MiniMax M2.5"),
            ("command-r-08-2024", "Command R 08 2024"),
            ("glm-5.2", "GLM 5.2"),
            ("glm5", "GLM5"),
            ("standard", "Standard"),
            ("haip-claude", "Haip Claude"),
            ("claude", "Claude"),
            ("", ""),
        ] {
            assert_eq!(display(id, id), expected, "{id}");
            assert_eq!(display("", id), expected, "{id}");
        }
        assert_eq!(display("Claude Opus 5.5", "claude-opus-5-5"), "Opus 5.5");
        assert_eq!(display("GPT-6.1 Sol", "gpt-6.1-sol"), "GPT 6.1 Sol");
        assert_eq!(display("Claude Gateway", "x"), "Claude Gateway");
        assert_eq!(display("my-favourite", "x"), "my-favourite");
    }

    #[test]
    fn search_finds_a_model_by_readable_name_or_id() {
        let model = crate::protocol::Model {
            id: "claude-opus-5-6".into(),
            name: "claude-opus-5-6".into(),
            provider: "litellm".into(),
            ..Default::default()
        };
        for query in [
            "opus 5.6",
            "Opus 5",
            "claude-opus-5-6",
            "opus-5-6",
            "litellm opus",
            "",
        ] {
            assert!(matches(&model, query), "{query}");
        }
        assert!(!matches(&model, "opus 4.6"));
    }
}
