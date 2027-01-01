//! The files in the store's folder: named fields, then a check value over everything before it, so
//! that a damaged or half-written file is noticed.
//!
//! ```text
//! headstage-eq-store 1
//! commit 40
//! 7ae0f56d53074872b028649617a22bbb4232feb7
//! check 0123456789abcdef
//! ```

const MAGIC: &str = "headstage-eq-store 1\n";
const CHECK: &str = "check ";
/// "check ", 16 digits, a line end.
const CHECK_LENGTH: usize = CHECK.len() + 17;

pub struct Record(Vec<(String, String)>);

impl Record {
    pub fn get(&self, key: &str) -> Option<&str> {
        let field = self.0.iter().find(|(k, _)| k == key);
        field.map(|(_, value)| value.as_str())
    }
}

/// Keys have no spaces; values can be anything.
pub fn write(fields: &[(&str, &str)]) -> Vec<u8> {
    let mut text = MAGIC.to_owned();
    for (key, value) in fields {
        text += &format!("{key} {}\n{value}\n", value.len());
    }
    let check = hash(text.as_bytes());
    text += &format!("{CHECK}{check:016x}\n");
    text.into_bytes()
}

/// `None` if any byte is not as it was written.
pub fn read(bytes: &[u8]) -> Option<Record> {
    let (body, check) = bytes.split_at_checked(bytes.len().checked_sub(CHECK_LENGTH)?)?;
    if check != format!("{CHECK}{:016x}\n", hash(body)).as_bytes() {
        return None;
    }
    let mut rest = std::str::from_utf8(body).ok()?.strip_prefix(MAGIC)?;
    let mut fields = Vec::new();
    while !rest.is_empty() {
        let (head, after) = rest.split_once('\n')?;
        let (key, length) = head.split_once(' ')?;
        let (value, after) = after.split_at_checked(length.parse().ok()?)?;
        fields.push((key.to_owned(), value.to_owned()));
        rest = after.strip_prefix('\n')?;
    }
    Some(Record(fields))
}

/// FNV-1a, 64 bits. Any single changed byte changes it. It guards against accidents, not against
/// someone who edits files on purpose.
pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_read_back_whatever_is_in_them() {
        let odd = "two\nlines 5\ncheck 00 \u{e9}";
        let bytes = write(&[("one", ""), ("two", odd)]);
        let record = read(&bytes).unwrap();
        assert_eq!(record.get("one"), Some(""));
        assert_eq!(record.get("two"), Some(odd));
        assert_eq!(record.get("three"), None);
    }

    #[test]
    fn every_changed_byte_and_every_cut_is_noticed() {
        let bytes = write(&[("key", "some text\nhere")]);
        for i in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[i] ^= 1;
            assert!(read(&changed).is_none(), "byte {i}");
            assert!(read(&bytes[..i]).is_none(), "cut at {i}");
        }
        let mut longer = bytes.clone();
        longer.push(b'\n');
        assert!(read(&longer).is_none());
        assert!(read(&bytes).is_some());
    }
}
