use regex::Regex;
use std::sync::LazyLock;

fn sensitive_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name != "SSH_AUTH_SOCK"
        && name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| {
                matches!(
                    word,
                    "TOKEN"
                        | "KEY"
                        | "SECRET"
                        | "PASS"
                        | "PASSWORD"
                        | "PASSWD"
                        | "PASSPHRASE"
                        | "CREDENTIAL"
                        | "CREDENTIALS"
                        | "AUTH"
                        | "COOKIE"
                )
            })
}

// Also used for setup errors that reach main before a step report exists.
pub fn redact(text: &str) -> String {
    static URL_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([A-Za-z][A-Za-z0-9+.\-]*://[^\s?#"']*)[?#][^\s"']*"#)
            .expect("URL query pattern")
    });
    static USERINFO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([A-Za-z][A-Za-z0-9+.\-]*://)[^/\s?#]*@").expect("URL authority pattern")
    });
    static SECRETS: LazyLock<Vec<String>> = LazyLock::new(|| {
        let mut values: Vec<_> = std::env::vars_os()
            .filter_map(|(name, value)| {
                sensitive_name(&name.to_string_lossy())
                    .then(|| value.into_string().ok())
                    .flatten()
                    .filter(|s| s.len() >= 8)
            })
            .collect();
        values.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        values.dedup();
        values
    });
    let text = USERINFO.replace_all(text, "${1}");
    let text = URL_SUFFIX.replace_all(&text, "${1}");
    let mut out = String::new();
    let mut copied = 0;
    for (start, _) in text.char_indices() {
        if start < copied {
            continue;
        }
        if let Some(secret) = SECRETS
            .iter()
            .find(|s| text[start..].starts_with(s.as_str()))
        {
            out.push_str(&text[copied..start]);
            out.push_str("[redacted]");
            copied = start + secret.len();
        }
    }
    out.push_str(&text[copied..]);
    out
}

pub fn diagnostic(text: &str) -> String {
    let redacted = redact(text);
    let excerpt = crate::log::prefix(&redacted, 512);
    if excerpt.len() == redacted.len() {
        redacted
    } else {
        format!("{excerpt}…")
    }
}
