use super::*;

#[test]
fn lines_and_bytes_of_an_input_find_each_other() {
    for text in ["a\n\nbcd\r\nlast", "a\n\nbcd\n", "one", "\n", ""] {
        let input = InputText::new(text.into());
        let mut start = 0;
        for (line, content) in text.split_inclusive('\n').enumerate() {
            let bytes = start..start + content.len();
            assert_eq!(input.bytes(&(line..line + 1)), bytes);
            assert_eq!(input.slice(&(line..line + 1)), content);
            for offset in bytes.clone() {
                assert_eq!(input.line_at(offset), line);
            }
            start = bytes.end;
        }
        // Beyond the text is still its last line.
        assert_eq!(input.line_at(start), input.line_count().saturating_sub(1));
        assert_eq!(input.bytes(&(0..input.line_count())), 0..text.len());
        assert_eq!(
            input.bytes(&(input.line_count()..99)),
            text.len()..text.len()
        );
    }
}
