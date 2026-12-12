use regex::Regex;
use std::sync::LazyLock;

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
                let name = name.to_string_lossy().to_ascii_uppercase();
                let sensitive = [
                    "TOKEN",
                    "KEY",
                    "SECRET",
                    "PASS",
                    "CREDENTIAL",
                    "AUTH",
                    "COOKIE",
                ]
                .iter()
                .any(|part| name.contains(part));
                sensitive
                    .then(|| value.into_string().ok())
                    .flatten()
                    .filter(|s| !s.is_empty())
            })
            .collect();
        values.sort_by_key(|s| std::cmp::Reverse(s.len()));
        values.dedup();
        values
    });
    let mut text = USERINFO.replace_all(text, "${1}").into_owned();
    text = URL_SUFFIX.replace_all(&text, "${1}").into_owned();
    for secret in SECRETS.iter() {
        text = text.replace(secret, "[redacted]");
    }
    text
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
