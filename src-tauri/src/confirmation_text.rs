use std::fmt::Write;

pub(crate) fn confirmation_field(value: &str) -> String {
    if value
        .bytes()
        .all(|byte| byte.is_ascii_graphic() || byte == b' ')
    {
        return value.to_owned();
    }

    // Preserve familiar letters while exposing controls, spacing, and
    // invisible placeholders. The separate escaped spelling distinguishes
    // every Unicode sequence, including visually identical letter forms.
    let mut readable = String::new();
    for character in value.chars() {
        let invisible_letter =
            matches!(character, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}');
        if character.is_ascii_graphic()
            || character == ' '
            || (character.is_alphanumeric() && !invisible_letter)
        {
            readable.push(character);
        } else {
            write!(readable, "[U+{:04X}]", u32::from(character))
                .expect("writing to a String cannot fail");
        }
    }
    format!(
        "\u{2066}{readable}\u{2069}\n字符编码 {}",
        value.escape_default()
    )
}

#[cfg(test)]
mod tests {
    use super::confirmation_field;

    #[test]
    fn retains_plain_paths_and_versions() {
        assert_eq!(
            confirmation_field(r"C:\AIT Software\actual.exe"),
            r"C:\AIT Software\actual.exe"
        );
        assert_eq!(confirmation_field("0.12.0-rc.1"), "0.12.0-rc.1");
    }

    #[test]
    fn makes_invisible_characters_and_literal_escape_text_distinct() {
        let rendered = confirmation_field("版本 1.\u{202e}2\u{200b}");
        assert!(rendered.contains("版本 1.[U+202E]2[U+200B]"));
        assert!(rendered.contains(r"\u{7248}\u{672c} 1.\u{202e}2\u{200b}"));
        assert!(!rendered.contains('\u{202e}') && !rendered.contains('\u{200b}'));
        assert_ne!(rendered, confirmation_field("版本 1.[U+202E]2[U+200B]"));
    }

    #[test]
    fn distinguishes_alternate_unicode_spellings_and_line_breaks() {
        assert_ne!(
            confirmation_field("caf\u{e9}"),
            confirmation_field("cafe\u{301}")
        );
        let rendered = confirmation_field("one\n\u{3164}two");
        assert!(rendered.contains("one[U+000A][U+3164]two"));
        assert_eq!(rendered.lines().count(), 2);
    }
}
