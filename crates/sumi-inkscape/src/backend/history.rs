//! Undo states of an SVG document. A state is a list of pieces cut where the content says so, and
//! states share the pieces they have in common: a step costs what it changed, not a whole copy.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

pub(crate) type State = Vec<Arc<str>>;

/// Pieces average 1 << this many bytes.
const CUT_BITS: u32 = 13;
const MAX_PIECE: usize = 1 << 17;

#[derive(Default)]
pub(crate) struct Pieces(HashMap<u64, Vec<Weak<str>>>);

impl Pieces {
    pub fn store(&mut self, text: &str) -> State {
        self.0.retain(|_, v| {
            v.retain(|w| w.strong_count() > 0);
            !v.is_empty()
        });
        split(text)
            .into_iter()
            .map(|(hash, piece)| {
                let known = self.0.entry(hash).or_default();
                match known
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|k| **k == *piece)
                {
                    Some(k) => k,
                    None => {
                        let new: Arc<str> = piece.into();
                        known.push(Arc::downgrade(&new));
                        new
                    }
                }
            })
            .collect()
    }
}

pub(crate) fn text_of(state: &State) -> String {
    state.iter().map(|p| &**p).collect()
}

/// Bytes of `old` that `new` does not share.
pub(crate) fn only_in(old: &State, new: &State) -> u64 {
    let shared: std::collections::HashSet<*const u8> = new.iter().map(|p| p.as_ptr()).collect();
    old.iter()
        .filter(|p| !shared.contains(&p.as_ptr()))
        .map(|p| p.len() as u64)
        .sum()
}

/// Cut after a byte when the hash of the last few dozen bytes ends in zeros: an edit moves the cuts
/// near it and no others.
fn split(text: &str) -> Vec<(u64, &str)> {
    let mut out = Vec::new();
    let (mut start, mut roll, mut hash) = (0, 0u64, 0xcbf2_9ce4_8422_2325u64);
    for (i, b) in text.bytes().enumerate() {
        let mixed = (u64::from(b) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        roll = (roll << 1).wrapping_add(mixed);
        hash = (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        let cut = roll >> (64 - CUT_BITS) == 0 || i + 1 - start >= MAX_PIECE;
        if cut && text.is_char_boundary(i + 1) {
            out.push((hash, &text[start..=i]));
            (start, hash) = (i + 1, 0xcbf2_9ce4_8422_2325);
        }
    }
    if start < text.len() {
        out.push((hash, &text[start..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(n: usize) -> String {
        (0..n)
            .map(|i| {
                format!(
                    "<path id='é{i}' d='M{} {}'/>\n",
                    i * 7919 % 1013,
                    i * 104_729 % 997
                )
            })
            .collect()
    }

    #[test]
    fn an_edit_costs_a_few_pieces() {
        let mut p = Pieces::default();
        let a = doc(40_000);
        let (i, j) = (a.len() / 3, a.len() / 2);
        let (i, j) = (a[..i].rfind('\n').unwrap(), a[..j].rfind('\n').unwrap());
        let b = format!("{}<!-- inserted -->{}{}", &a[..i], &a[i..j], &a[j + 40..]);
        let (sa, sb) = (p.store(&a), p.store(&b));
        assert_eq!((text_of(&sa), text_of(&sb)), (a.clone(), b));
        let cost = only_in(&sa, &sb);
        assert!(
            cost > 0 && cost < a.len() as u64 / 5,
            "{cost} of {}",
            a.len()
        );
        assert_eq!(only_in(&sa, &p.store(&a)), 0);
    }

    #[test]
    fn dropped_states_leave_nothing() {
        let mut p = Pieces::default();
        drop(p.store(&doc(5000)));
        let s = p.store("");
        assert!(s.is_empty() && p.0.is_empty());
        assert_eq!(text_of(&p.store("x")), "x");
    }
}
