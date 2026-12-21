//! Links that a click in a note may open.

/// Address to open for a link, or `None` if it is not a web page or an e-mail address. A note may come from someone
/// else: a link to a program (`cmd.exe`, `file:…`, `ms-settings:`…) must not run it with a single click.
pub fn safe_address(link: &str) -> Option<String> {
    let link = link.trim();
    let lowercase = link.to_ascii_lowercase();
    if ["https://", "http://", "mailto:"].iter().any(|scheme| lowercase.starts_with(scheme)) {
        return Some(encode(link));
    }
    // `[site](example.com)`: address without its scheme.
    let host = lowercase.split(['/', '?', '#']).next()?;
    let is_host = host.contains('.')
        && !host.starts_with('.')
        && host.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_'));
    is_host.then(|| encode(&format!("https://{link}")))
}

/// Encodes the characters that a web address never contains. Some browsers receive the address on a command line: a
/// quote or a space would let it add options.
fn encode(address: &str) -> String {
    let mut encoded = String::with_capacity(address.len());
    for c in address.chars() {
        if c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '\\' | '`' | '|' | '^') {
            let mut bytes = [0; 4];
            c.encode_utf8(&mut bytes).bytes().for_each(|byte| encoded.push_str(&format!("%{byte:02X}")));
        } else {
            encoded.push(c);
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_links_open() {
        for (link, expected) in [
            ("https://a.com/x", Some("https://a.com/x")),
            ("HTTP://A.COM", Some("HTTP://A.COM")),
            ("mailto:a@b.com", Some("mailto:a@b.com")),
            ("example.com/page", Some("https://example.com/page")),
            ("cmd.exe", Some("https://cmd.exe")),
            ("C:\\Windows\\cmd.exe", None),
            ("file:///C:/x.exe", None),
            ("javascript:alert(1)", None),
            ("ms-settings:", None),
            ("\\\\server\\x.exe", None),
            ("..\\x.bat", None),
            ("../x.sh", None),
            ("word", None),
            ("", None),
        ] {
            assert_eq!(safe_address(link).as_deref(), expected, "{link}");
        }
    }

    #[test]
    fn a_link_cannot_add_options_to_the_command_line_of_a_browser() {
        assert_eq!(
            safe_address("https://a.com/\" --run=\"x\ty").as_deref(),
            Some("https://a.com/%22%20--run=%22x%09y")
        );
    }
}
