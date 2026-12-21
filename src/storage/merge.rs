//! Three-way merge of a note edited on two computers, line by line.
use crate::storage::NoteContent;

/// Above this number of comparisons, the differing part is treated as a single change instead of being aligned.
const MAX_COMPARISONS: usize = 4_000_000;

/// Combines `ours` and `theirs`, two versions that both come from `base`.
/// Returns `None` when both changed the same line in different ways.
pub fn merge_notes(base: &NoteContent, ours: &NoteContent, theirs: &NoteContent) -> Option<NoteContent> {
    /// Keeps our value if we changed it, otherwise takes theirs.
    fn pick<T: PartialEq + Clone>(base: &T, ours: &T, theirs: &T) -> T {
        if ours == base { theirs.clone() } else { ours.clone() }
    }
    let color_source = pick(
        &(base.color, base.follows_system),
        &(ours.color, ours.follows_system),
        &(theirs.color, theirs.follows_system),
    );
    Some(NoteContent {
        title: pick(&base.title, &ours.title, &theirs.title),
        color: color_source.0,
        follows_system: color_source.1,
        font_size: pick(&base.font_size, &ours.font_size, &theirs.font_size),
        pinned: pick(&base.pinned, &ours.pinned, &theirs.pinned),
        foreign_header: pick(&base.foreign_header, &ours.foreign_header, &theirs.foreign_header),
        text: merge_text(&base.text, &ours.text, &theirs.text)?,
    })
}

fn merge_text(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if ours == base || ours == theirs {
        return Some(theirs.to_string());
    }
    if theirs == base {
        return Some(ours.to_string());
    }
    let [base, ours, theirs] = [base, ours, theirs].map(|text| text.split('\n').collect::<Vec<_>>());
    let ours = Edits::between(&base, &ours);
    let theirs = Edits::between(&base, &theirs);
    let mut merged: Vec<&str> = vec![];
    for i in 0..=base.len() {
        merged.extend(keep_both(ours.inserted[i], theirs.inserted[i]));
        let Some(line) = base.get(i) else { break };
        match (ours.replaced[i], theirs.replaced[i]) {
            (None, None) => merged.push(line),
            (Some(new), None) | (None, Some(new)) => merged.extend(new),
            (Some(ours), Some(theirs)) if ours == theirs => merged.extend(ours),
            // Both wrote on the same empty line.
            (Some(ours), Some(theirs)) if line.trim().is_empty() => merged.extend(keep_both(ours, theirs)),
            _ => return None,
        }
    }
    Some(merged.join("\n"))
}

/// Lines added at the same place (two items at the end of a list): keeps them all, in an order that does not depend on
/// which computer does the merge.
fn keep_both<'a>(ours: &[&'a str], theirs: &[&'a str]) -> Vec<&'a str> {
    let (first, second) = if ours <= theirs { (ours, theirs) } else { (theirs, ours) };
    let common = first.iter().zip(second).take_while(|(a, b)| a == b).count();
    first.iter().chain(&second[common..]).copied().collect()
}

/// What a version changed in the base text.
struct Edits<'v, 'a> {
    /// For each line of the base, and after the last one: the lines added before it.
    inserted: Vec<&'v [&'a str]>,
    /// For each line of the base: what replaces it, if it changed. For several changed lines in a row, the first one
    /// holds all the new lines.
    replaced: Vec<Option<&'v [&'a str]>>,
}

impl<'v, 'a> Edits<'v, 'a> {
    fn between(base: &[&str], version: &'v [&'a str]) -> Self {
        let matches = matching_lines(base, version);
        let mut edits = Edits { inserted: vec![&[]; base.len() + 1], replaced: vec![None; base.len()] };
        let (mut start, mut version_start) = (0, 0);
        while start <= base.len() {
            // The next line that did not change, and what the version has before it.
            let unchanged = (start..base.len()).find(|i| matches[*i].is_some());
            let end = unchanged.unwrap_or(base.len());
            let version_end = unchanged.and_then(|i| matches[i]).unwrap_or(version.len());
            let new = &version[version_start..version_end];
            if start == end {
                edits.inserted[start] = new;
            } else {
                edits.replaced[start..end].fill(Some(&[]));
                edits.replaced[start] = Some(new);
            }
            (start, version_start) = (end + 1, version_end + 1);
        }
        edits
    }
}

/// For each line of `a`, the index of the line of `b` it corresponds to (longest common subsequence).
pub fn matching_lines(a: &[&str], b: &[&str]) -> Vec<Option<usize>> {
    let mut matches = vec![None; a.len()];
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    for (i, line) in matches.iter_mut().take(prefix).enumerate() {
        *line = Some(i);
    }
    for i in 0..suffix {
        matches[a.len() - 1 - i] = Some(b.len() - 1 - i);
    }
    let (a_middle, b_middle) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let (rows, columns) = (a_middle.len(), b_middle.len());
    if rows == 0 || columns == 0 || rows.saturating_mul(columns) > MAX_COMPARISONS {
        return matches;
    }
    // lengths[i][j]: length of the longest common subsequence of a_middle[i..] and b_middle[j..].
    let stride = columns + 1;
    let mut lengths = vec![0u32; (rows + 1) * stride];
    for i in (0..rows).rev() {
        for j in (0..columns).rev() {
            lengths[i * stride + j] = if a_middle[i] == b_middle[j] {
                lengths[(i + 1) * stride + j + 1] + 1
            } else {
                lengths[(i + 1) * stride + j].max(lengths[i * stride + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < rows && j < columns {
        if a_middle[i] == b_middle[j] {
            matches[prefix + i] = Some(prefix + j);
            (i, j) = (i + 1, j + 1);
        } else if lengths[(i + 1) * stride + j] >= lengths[i * stride + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The merge must give the same result on both computers.
    fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
        let merged = merge_text(base, ours, theirs);
        assert_eq!(merged, merge_text(base, theirs, ours));
        merged
    }

    #[test]
    fn separate_changes_are_combined() {
        assert_eq!(merge("a\nb\nc", "A\nb\nc", "a\nb\nC").as_deref(), Some("A\nb\nC"));
        assert_eq!(merge("a\nb\nc\nd", "a\nc\nd", "a\nb\nc\nd\ne").as_deref(), Some("a\nc\nd\ne"));
        // Neighboring lines, as when one edits a list and the other adds to it.
        assert_eq!(merge("a\nb", "A\nb", "a\nB").as_deref(), Some("A\nB"));
        assert_eq!(merge("a\n", "A\n", "a\nb").as_deref(), Some("A\nb"));
        assert_eq!(merge("a", "A", "a\nb").as_deref(), Some("A\nb"));
        assert_eq!(merge("a\nb\nc", "a\nc", "a\nb\nC").as_deref(), Some("a\nC"));
        assert_eq!(merge("a", "a", "b").as_deref(), Some("b"));
        assert_eq!(merge("a\nb", "x\nb", "x\nb").as_deref(), Some("x\nb"));
    }

    #[test]
    fn items_added_at_the_same_place_are_all_kept() {
        assert_eq!(merge("- milk", "- milk\n- eggs", "- milk\n- bread").as_deref(), Some("- milk\n- bread\n- eggs"));
        assert_eq!(merge("", "one", "two").as_deref(), Some("one\ntwo"));
        assert_eq!(merge("a", "a\nx\ny", "a\nx\nz").as_deref(), Some("a\nx\ny\nz"));
    }

    #[test]
    fn same_line_changed_twice_is_a_conflict() {
        assert_eq!(merge("a\nb\nc", "a\nB1\nc", "a\nB2\nc"), None);
        assert_eq!(merge("a\nb\nc", "a\nc", "a\nB2\nc"), None);
        assert_eq!(merge("a\nb\nc", "a\nX\nY", "a\nb\nC"), None);
    }

    #[test]
    fn header_fields_merge_one_by_one() {
        let base = NoteContent { text: "x".into(), ..Default::default() };
        let ours = NoteContent { title: "Name".into(), ..base.clone() };
        let theirs = NoteContent { color: [1, 2, 3], text: "x\ny".into(), ..base.clone() };
        let merged = merge_notes(&base, &ours, &theirs).unwrap();
        assert_eq!((merged.title.as_str(), merged.color, merged.text.as_str()), ("Name", [1, 2, 3], "x\ny"));
    }

    #[test]
    fn huge_differences_do_not_exhaust_memory() {
        let numbered = |prefix: &str| (0..30_000).map(|i| format!("{prefix}{i}")).collect::<Vec<_>>().join("\n");
        assert_eq!(merge_text(&numbered("a"), &numbered("b"), &numbered("c")), None);
    }
}
