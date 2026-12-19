//! A small unified line diff (Myers' O(ND) algorithm, common prefix and
//! suffix trimmed first). Changes too large to diff cheaply return `None`;
//! the caller then shows sizes and hashes instead.

const CONTEXT: usize = 3;
/// Most differing lines considered (after trimming the common ends).
const MAX_LINES: usize = 40_000;
/// Largest edit distance searched; bounds time and memory (about D^2 cells).
const MAX_EDITS: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Eq,
    Del,
    Ins,
}

/// One step: the tag and the old/new line positions before it applies.
#[derive(Debug, Clone, Copy)]
struct Edit {
    tag: Tag,
    old: usize,
    new: usize,
}

/// Unified diff of two texts, or `None` when the change is too large.
/// Returns an empty string when the texts are equal.
pub fn unified(old: &str, new: &str, old_label: &str, new_label: &str) -> Option<String> {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let edits = edits(&a, &b)?;
    if edits.iter().all(|e| e.tag == Tag::Eq) {
        return Some(String::new());
    }
    let mut out = format!("--- {old_label}\n+++ {new_label}\n");
    for (s, e) in hunks(&edits) {
        let old_len = edits[s..e].iter().filter(|x| x.tag != Tag::Ins).count();
        let new_len = edits[s..e].iter().filter(|x| x.tag != Tag::Del).count();
        let start = |pos: usize, len: usize| if len == 0 { pos } else { pos + 1 };
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            start(edits[s].old, old_len),
            old_len,
            start(edits[s].new, new_len),
            new_len
        ));
        for ed in &edits[s..e] {
            let (prefix, line) = match ed.tag {
                Tag::Eq => (' ', a[ed.old]),
                Tag::Del => ('-', a[ed.old]),
                Tag::Ins => ('+', b[ed.new]),
            };
            out.push(prefix);
            out.push_str(line);
            if !line.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    Some(out)
}

/// Ranges of `edits` to print, each a change with up to CONTEXT equal lines
/// around it; changes closer than 2*CONTEXT share a hunk.
fn hunks(edits: &[Edit]) -> Vec<(usize, usize)> {
    let changed: Vec<usize> = (0..edits.len())
        .filter(|&i| edits[i].tag != Tag::Eq)
        .collect();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &i in &changed {
        let s = i.saturating_sub(CONTEXT);
        let e = (i + 1 + CONTEXT).min(edits.len());
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = e,
            _ => out.push((s, e)),
        }
    }
    out
}

fn edits(a: &[&str], b: &[&str]) -> Option<Vec<Edit>> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    if ma.len() + mb.len() > MAX_LINES {
        return None;
    }
    let mut out: Vec<Edit> = (0..prefix)
        .map(|i| Edit {
            tag: Tag::Eq,
            old: i,
            new: i,
        })
        .collect();
    for e in myers(ma, mb)? {
        out.push(Edit {
            tag: e.tag,
            old: e.old + prefix,
            new: e.new + prefix,
        });
    }
    for i in 0..suffix {
        out.push(Edit {
            tag: Tag::Eq,
            old: a.len() - suffix + i,
            new: b.len() - suffix + i,
        });
    }
    Some(out)
}

fn myers(a: &[&str], b: &[&str]) -> Option<Vec<Edit>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m) as usize;
    let off = max as isize + 1;
    let mut v = vec![0isize; 2 * max + 3];
    // trace[d] holds v[-d..=d] as it was before step d.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    for d in 0..=max.min(MAX_EDITS) as isize {
        trace.push(v[(off - d) as usize..=(off + d) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let mut x =
                if k == -d || (k != d && v[(off + k - 1) as usize] < v[(off + k + 1) as usize]) {
                    v[(off + k + 1) as usize]
                } else {
                    v[(off + k - 1) as usize] + 1
                };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[(off + k) as usize] = x;
            if x >= n && y >= m {
                found = Some(d);
                break;
            }
            k += 2;
        }
        if found.is_some() {
            break;
        }
    }
    found?;

    let mut rev = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..trace.len() as isize).rev() {
        let row = &trace[d as usize];
        let at = |k: isize| row[(k + d) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = if d == 0 { 0 } else { at(prev_k) };
        let prev_y = if d == 0 { 0 } else { prev_x - prev_k };
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            rev.push(Edit {
                tag: Tag::Eq,
                old: x as usize,
                new: y as usize,
            });
        }
        if d > 0 {
            let tag = if x == prev_x { Tag::Ins } else { Tag::Del };
            rev.push(Edit {
                tag,
                old: prev_x as usize,
                new: prev_y as usize,
            });
        }
        x = prev_x;
        y = prev_y;
    }
    rev.reverse();
    Some(rev)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply the diff's -/+ lines back to `old` and check we get `new`.
    fn roundtrip(old: &str, new: &str) {
        let a: Vec<&str> = old.split_inclusive('\n').collect();
        let b: Vec<&str> = new.split_inclusive('\n').collect();
        let e = edits(&a, &b).expect("diffable");
        let rebuilt: String = e
            .iter()
            .filter(|x| x.tag != Tag::Del)
            .map(|x| if x.tag == Tag::Eq { a[x.old] } else { b[x.new] })
            .collect();
        assert_eq!(rebuilt, new);
        let old_back: String = e
            .iter()
            .filter(|x| x.tag != Tag::Ins)
            .map(|x| a[x.old])
            .collect();
        assert_eq!(old_back, old);
    }

    #[test]
    fn equal_texts_give_empty_diff() {
        assert_eq!(unified("a\nb\n", "a\nb\n", "a", "b").unwrap(), "");
    }

    #[test]
    fn simple_change_is_a_unified_hunk() {
        let d = unified("one\ntwo\nthree\n", "one\n2\nthree\n", "a/f", "b/f").unwrap();
        assert_eq!(
            d,
            "--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n"
        );
    }

    #[test]
    fn created_and_deleted_files() {
        let d = unified("", "x\ny\n", "a", "b").unwrap();
        assert!(d.contains("@@ -0,0 +1,2 @@\n+x\n+y\n"), "{d}");
        let d = unified("x\n", "", "a", "b").unwrap();
        assert!(d.contains("@@ -1,1 +0,0 @@\n-x\n"), "{d}");
    }

    #[test]
    fn missing_final_newline_is_marked() {
        let d = unified("a\n", "a", "a", "b").unwrap();
        assert!(d.contains("+a\n\\ No newline at end of file\n"), "{d}");
    }

    #[test]
    fn distant_changes_make_separate_hunks() {
        let old: String = (0..30).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l2\n", "X\n").replace("l25\n", "Y\n");
        let d = unified(&old, &new, "a", "b").unwrap();
        assert_eq!(d.matches("@@ -").count(), 2, "{d}");
        assert!(d.contains("@@ -1,6 +1,6 @@"), "{d}");
    }

    #[test]
    fn edits_roundtrip_on_varied_inputs() {
        roundtrip("a\nb\nc\nd\n", "b\nc\nx\nd\ne\n");
        roundtrip("", "");
        roundtrip("x", "y");
        roundtrip("a\na\na\n", "a\nb\na\n");
        roundtrip("1\n2\n3\n4\n5\n6\n", "6\n5\n4\n3\n2\n1\n");
    }

    #[test]
    fn huge_rewrites_are_not_diffed() {
        let old: String = (0..3000).map(|i| format!("a{i}\n")).collect();
        let new: String = (0..3000).map(|i| format!("b{i}\n")).collect();
        assert!(unified(&old, &new, "a", "b").is_none());
    }
}
