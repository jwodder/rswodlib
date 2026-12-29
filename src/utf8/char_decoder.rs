use std::fmt;

/// Decodes one UTF-8 character at a time, retaining only an incomplete prefix
/// between calls.
///
/// ```
/// use rswodlib::utf8::char_decoder::Utf8CharDecoder;
///
/// let mut decoder = Utf8CharDecoder::new();
/// assert_eq!(decoder.feed(0xC3), None);
/// assert_eq!(decoder.needed(), 1);
/// assert_eq!(decoder.feed(0xA9), Some(Ok('é')));
/// assert_eq!(decoder.finish(), Ok(()));
/// ```
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Utf8CharDecoder {
    bytes: [u8; 4],
    len: usize,
}

impl Utf8CharDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `None` while a character is incomplete. On an error, the
    /// offending byte is consumed and the decoder is reset.
    pub fn feed(&mut self, byte: u8) -> Option<Result<char, Utf8CharError>> {
        if !self.has_partial() && byte.is_ascii() {
            return Some(Ok(char::from(byte)));
        }
        self.bytes[self.len] = byte;
        self.len += 1;
        let result = match str::from_utf8(self.partial()) {
            Ok(s) => s.chars().next().map(Ok),
            Err(e) if e.error_len().is_none() => return None,
            Err(_) => Some(Err(Utf8CharError::classify(self.partial()))),
        };
        self.reset();
        result
    }

    /// Checks for an incomplete character at the end of the input.
    pub fn finish(self) -> Result<(), Utf8CharError> {
        if self.has_partial() {
            Err(Utf8CharError::Incomplete)
        } else {
            Ok(())
        }
    }

    /// Replaces invalid sequences as in [`String::from_utf8_lossy`].
    /// A byte interrupting a sequence can itself start a new character,
    /// so a single call can yield up to two characters.
    ///
    /// ```
    /// use rswodlib::utf8::char_decoder::Utf8CharDecoder;
    ///
    /// let mut decoder = Utf8CharDecoder::new();
    /// let mut text = String::new();
    /// for &byte in b"\xE2\x82!\xC3" {
    ///     text.extend(decoder.feed_lossy(byte));
    /// }
    /// text.extend(decoder.finish_lossy());
    /// assert_eq!(text, "�!�");
    /// ```
    pub fn feed_lossy(&mut self, byte: u8) -> impl Iterator<Item = char> + use<> {
        let had_partial = self.has_partial();
        let (prefix, result) = match self.feed(byte) {
            Some(Err(_)) if had_partial => (Some(char::REPLACEMENT_CHARACTER), self.feed(byte)),
            result => (None, result),
        };
        prefix
            .into_iter()
            .chain(result.map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)))
    }

    /// Yields one replacement character for a truncated final sequence.
    pub fn finish_lossy(self) -> Option<char> {
        self.has_partial().then_some(char::REPLACEMENT_CHARACTER)
    }

    /// Discards any incomplete character.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Bytes of the current incomplete character, if any.
    pub fn partial(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Consumes the decoder and returns any buffered bytes.
    pub fn into_partial(self) -> Vec<u8> {
        self.partial().to_vec()
    }

    /// Whether the decoder is waiting for a continuation byte.
    pub fn has_partial(&self) -> bool {
        self.len != 0
    }

    /// Number of continuation bytes still needed, or zero between characters.
    pub fn needed(&self) -> usize {
        match self.partial() {
            [] => 0,
            [first, ..] => first.leading_ones() as usize - self.len,
        }
    }
}

/// An error decoding a single UTF-8 character.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Utf8CharError {
    UnexpectedContinuation,
    Overlong,
    Surrogate,
    OutOfRange,
    InvalidStart,
    MissingContinuation,
    Incomplete,
}

impl Utf8CharError {
    // Called as soon as the prefix becomes invalid, so the last byte is
    // always the first offending byte.
    fn classify(bytes: &[u8]) -> Self {
        match bytes {
            [0x80..=0xBF] => Self::UnexpectedContinuation,
            [0xC0..=0xC1] | [0xE0, 0x80..=0x9F] | [0xF0, 0x80..=0x8F] => Self::Overlong,
            [0xED, 0xA0..=0xBF] => Self::Surrogate,
            [0xF4, 0x90..=0xBF] | [0xF5..=0xF7] => Self::OutOfRange,
            [0xF8..=0xFF] => Self::InvalidStart,
            _ => Self::MissingContinuation,
        }
    }
}

impl fmt::Display for Utf8CharError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnexpectedContinuation => "unexpected UTF-8 continuation byte",
            Self::Overlong => "overlong UTF-8 encoding",
            Self::Surrogate => "UTF-8 encoding of a surrogate",
            Self::OutOfRange => "code point above U+10FFFF",
            Self::InvalidStart => "invalid UTF-8 start byte",
            Self::MissingContinuation => "expected a UTF-8 continuation byte",
            Self::Incomplete => "incomplete UTF-8 sequence at end of input",
        })
    }
}

impl std::error::Error for Utf8CharError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_characters() {
        let mut decoder = Utf8CharDecoder::new();
        for c in "\0\x7F\u{80}\u{7FF}\u{800}\u{D7FF}\u{E000}\u{FFFF}\u{10000}\u{10FFFF}".chars() {
            let mut buf = [0; 4];
            let bytes = c.encode_utf8(&mut buf).as_bytes();
            for (i, &byte) in bytes.iter().enumerate() {
                let remaining = bytes.len() - i - 1;
                assert_eq!(decoder.feed(byte), (remaining == 0).then_some(Ok(c)));
                assert_eq!(decoder.needed(), remaining);
                assert_eq!(decoder.has_partial(), remaining != 0);
                if remaining != 0 {
                    assert_eq!(decoder.partial(), &bytes[..=i]);
                }
            }
            assert_eq!(decoder, Utf8CharDecoder::new());
        }
        assert_eq!(decoder.finish(), Ok(()));
    }

    #[test]
    fn incomplete_character() {
        let mut decoder = Utf8CharDecoder::new();
        assert_eq!(decoder.feed(0xF0), None);
        assert_eq!(decoder.feed(0x90), None);
        assert_eq!(decoder.clone().into_partial(), [0xF0, 0x90]);
        assert_eq!(decoder.clone().finish(), Err(Utf8CharError::Incomplete));
        decoder.reset();
        assert_eq!(decoder, Utf8CharDecoder::new());
        assert_eq!(decoder.feed(b'!'), Some(Ok('!')));
    }

    #[test]
    fn invalid_sequences_reset_decoder() {
        use Utf8CharError::*;
        for (bytes, error) in [
            (&[0x80][..], UnexpectedContinuation),
            (&[0xC0], Overlong),
            (&[0xE0, 0x9F], Overlong),
            (&[0xF0, 0x8F], Overlong),
            (&[0xED, 0xA0], Surrogate),
            (&[0xF4, 0x90], OutOfRange),
            (&[0xF5], OutOfRange),
            (&[0xFF], InvalidStart),
            (&[0xC2, b'A'], MissingContinuation),
            (&[0xE2, 0x82, 0xC3], MissingContinuation),
            (&[0xF0, 0x90, 0x80, b'!'], MissingContinuation),
        ] {
            let mut decoder = Utf8CharDecoder::new();
            let (&last, prefix) = bytes.split_last().unwrap();
            for &b in prefix {
                assert_eq!(decoder.feed(b), None);
            }
            assert_eq!(decoder.feed(last), Some(Err(error)));
            assert_eq!(decoder, Utf8CharDecoder::new());
            assert_eq!(decoder.feed(b'A'), Some(Ok('A')));
        }
    }

    #[test]
    fn lossy_matches_std() {
        for input in [
            "Héllo 🌍".as_bytes(),
            b"\xE2\x82A",
            b"\xC3\xC3\xA9",
            b"\xC0\x80\xFF",
            b"\xE0\x80\x80",
            b"\xED\xA0\x80",
            b"\xF4\x90\x80\x80",
            b"\xF0\x90\x80",
        ] {
            let mut decoder = Utf8CharDecoder::new();
            let mut text = String::new();
            for &byte in input {
                text.extend(decoder.feed_lossy(byte));
            }
            text.extend(decoder.finish_lossy());
            assert_eq!(text, String::from_utf8_lossy(input));
        }
    }
}
