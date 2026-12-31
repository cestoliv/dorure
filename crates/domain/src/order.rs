//! Order keys: base-62 strings that sort bytewise and always leave room for one more.

/// In byte order, so comparing keys as strings compares their digits.
const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A key after `after` and before `before`. With no bounds, the first key of a list.
/// `None` when a key is invalid or the bounds are not in order.
pub fn order_key(after: Option<&str>, before: Option<&str>) -> Option<String> {
    if [after, before]
        .into_iter()
        .flatten()
        .any(|key| !is_order_key(key))
    {
        return None;
    }
    match (after, before) {
        (after, None) => Some(next(after.unwrap_or_default())),
        (None, Some(before)) => Some(previous(before)),
        (Some(after), Some(before)) => (after < before).then(|| middle(after, before)),
    }
}

/// The position to store for a row. `siblings` has the positions of the other rows under the same
/// parent, in order. Without a wanted position the row goes last. When a sibling holds the wanted
/// one, the row goes just after that sibling. `None` when the wanted one is no key.
pub fn place(siblings: &[String], wanted: Option<String>) -> Option<String> {
    match wanted {
        None => order_key(siblings.last().map(String::as_str), None),
        Some(wanted) => match siblings.iter().position(|sibling| *sibling == wanted) {
            Some(i) => order_key(Some(&wanted), siblings.get(i + 1).map(String::as_str)),
            None => Some(wanted).filter(|wanted| is_order_key(wanted)),
        },
    }
}

/// A key never ends in `0`, because nothing would fit between `V` and `V0`.
pub fn is_order_key(key: &str) -> bool {
    !key.is_empty() && !key.ends_with('0') && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Raises the first digit that can go up and drops the rest, so keys stay short.
fn next(key: &str) -> String {
    match key.bytes().position(|byte| byte != b'z') {
        Some(i) => format!("{}{}", &key[..i], digit(value_at(key, i) + 1)),
        None => format!("{key}V"),
    }
}

/// Lowers the first digit that can go down and drops the rest.
fn previous(key: &str) -> String {
    let zeros = &key[..key.len() - key.trim_start_matches('0').len()];
    match value_at(key, zeros.len()) {
        1 => format!("{zeros}0z"),
        value => format!("{zeros}{}", digit(value - 1)),
    }
}

/// Needs `after < before`, both valid. A missing digit of `after` counts as `0`.
fn middle(after: &str, before: &str) -> String {
    let mut i = 0;
    while value_at(after, i) == value_at(before, i) {
        i += 1;
    }
    let prefix = &before[..i];
    let (low, high) = (value_at(after, i), value_at(before, i));
    if high - low > 1 {
        format!("{prefix}{}", digit(usize::midpoint(low, high)))
    } else if before.len() > i + 1 {
        before[..=i].to_owned()
    } else {
        let rest = after.get(i + 1..).unwrap_or_default();
        format!("{prefix}{}{}", digit(low), next(rest))
    }
}

fn digit(value: usize) -> char {
    char::from(DIGITS[value])
}

fn value_at(key: &str, i: usize) -> usize {
    let byte = key.as_bytes().get(i);
    DIGITS
        .iter()
        .position(|digit| Some(digit) == byte)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_between(low: &str, high: &str) {
        let middle = order_key(Some(low), Some(high)).unwrap();
        assert!(low < middle.as_str() && middle.as_str() < high);
        assert!(is_order_key(&middle), "{middle}");
    }

    #[test]
    fn order_keys_append_and_prepend() {
        let mut last = order_key(None, None).unwrap();
        let mut first = last.clone();
        for _ in 0..1000 {
            let next = order_key(Some(&last), None).unwrap();
            assert!(is_order_key(&next));
            assert!(last < next && next.len() <= 64);
            assert_between(&last, &next);
            last = next;

            let previous = order_key(None, Some(&first)).unwrap();
            assert!(is_order_key(&previous));
            assert!(previous < first && previous.len() <= 64);
            assert_between(&previous, &first);
            first = previous;
        }
        assert_between(&first, &last);
    }

    #[test]
    fn order_keys_split_the_same_gap() {
        let low = order_key(None, None).unwrap();
        let mut high = order_key(Some(&low), None).unwrap();
        for _ in 0..200 {
            assert_between(&low, &high);
            high = order_key(Some(&low), Some(&high)).unwrap();
        }
    }

    #[test]
    fn order_keys_fit_in_tight_gaps() {
        for (low, high) in [
            ("1", "2"),
            ("1", "11"),
            ("1", "101"),
            ("1z", "2"),
            ("1zz", "21"),
            ("001", "002"),
            ("Z", "a"),
            ("9", "A"),
        ] {
            assert_between(low, high);
        }
    }

    #[test]
    fn order_keys_refuse_bad_input() {
        for key in ["", "0", "V0", "a-b", "a b", "\u{e9}"] {
            assert!(!is_order_key(key), "{key}");
            assert_eq!(order_key(Some(key), None), None, "{key}");
            assert_eq!(order_key(None, Some(key)), None, "{key}");
        }
        assert_eq!(order_key(Some("W"), Some("V")), None);
        assert_eq!(order_key(Some("V1"), Some("V")), None);
        assert_eq!(order_key(Some("V"), Some("V")), None);
    }

    #[test]
    fn a_place_is_never_that_of_a_sibling() {
        let siblings = ["V", "X"].map(str::to_owned);
        for (wanted, position) in [
            (None, Some("Y")),
            (Some("Z"), Some("Z")),
            (Some("V"), Some("W")),
            (Some("X"), Some("Y")),
            (Some("V0"), None),
        ] {
            let placed = place(&siblings, wanted.map(str::to_owned));
            assert_eq!(placed.as_deref(), position, "{wanted:?}");
        }
        assert_eq!(place(&[], None), order_key(None, None));
    }
}
