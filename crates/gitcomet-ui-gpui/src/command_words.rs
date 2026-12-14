//! Splitting a command line the user typed for an external tool.

/// The quote character a command opened and never closed.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct UnclosedQuote(pub(crate) char);

/// Words split on unquoted whitespace. A backslash escapes only a quote, a
/// backslash or whitespace, so a Windows path such as `C:\Tools\meld.exe`
/// stays whole.
pub(crate) fn split(raw: &str) -> Result<Vec<String>, UnclosedQuote> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut quoted = false;

    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && quote != Some('\'') {
            let next = chars.peek().copied();
            let after_next = chars.clone().nth(1);
            if let Some(next) = next {
                let quote_would_end_word = quote == Some(next)
                    && after_next.is_none_or(|after_quote| after_quote.is_whitespace());
                let unc_prefix = next == '\\' && (current.is_empty() || current.ends_with('='));
                if !unc_prefix
                    && !quote_would_end_word
                    && (next == '\\' || next == '\'' || next == '"' || next.is_whitespace())
                {
                    current.push(chars.next().expect("peeked escape"));
                    continue;
                }
            }
        }

        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '\'' || ch == '"' => {
                quoted = true;
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if quoted || !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                    quoted = false;
                }
            }
            None => current.push(ch),
        }
    }

    if let Some(q) = quote {
        return Err(UnclosedQuote(q));
    }
    if quoted || !current.is_empty() {
        words.push(current);
    }
    Ok(words)
}
