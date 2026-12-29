//! In which order many files get their new names, so that no file is ever in another one's way.
//!
//! Nothing is replaced, so a file can only take a name that nobody has any more. If a becomes b and b becomes c, b goes first. Only a circle,
//! as when two files change places, needs a name in between, and only for one of its files. So whenever this is interrupted, at most one file
//! has a name that nobody chose.

use std::collections::HashMap;
use std::hash::Hash;

/// One rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// This one gets its new name.
    Rename(usize),
    /// This one steps aside, to a name that's free.
    Aside(usize),
    /// And from there it gets its new name.
    Back(usize),
}

/// `files`: what the disk takes for one name, before and after, such as in small letters. Every new name is there once, and none of them belongs
/// to a file that stays as it is. A file whose name only changes its letters' case is one step of its own.
pub fn order<K: Eq + Hash>(files: &[(K, K)]) -> Vec<Step> {
    let whose: HashMap<&K, usize> = files
        .iter()
        .enumerate()
        .map(|(i, (old, _))| (old, i))
        .collect();
    let mut done = vec![false; files.len()];
    let mut steps = Vec::with_capacity(files.len());
    for first in 0..files.len() {
        // Whoever has the name this one wants goes before it, and so on.
        let mut way = Vec::new();
        let mut at = first;
        let circle = loop {
            if done[at] {
                break false;
            }
            done[at] = true;
            way.push(at);
            match whose.get(&files[at].1) {
                Some(&next) if next != at => at = next,
                _ => break false,
            }
            if at == first {
                break true;
            }
        };
        if circle {
            steps.push(Step::Aside(first));
            steps.extend(way[1..].iter().rev().map(|&i| Step::Rename(i)));
            steps.push(Step::Back(first));
        } else {
            steps.extend(way.into_iter().rev().map(Step::Rename));
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn steps(files: &[(&str, &str)]) -> Vec<Step> {
        order(files)
    }

    #[test]
    fn whoever_is_in_the_way_goes_first() {
        use Step::*;
        assert_eq!(
            steps(&[("a", "b"), ("b", "c"), ("c", "d")]),
            [Rename(2), Rename(1), Rename(0)]
        );
        assert_eq!(steps(&[("b", "c"), ("a", "b")]), [Rename(0), Rename(1)]);
        assert_eq!(
            steps(&[("a", "b"), ("b", "a")]),
            [Aside(0), Rename(1), Back(0)]
        );
        assert_eq!(
            steps(&[("a", "b"), ("b", "c"), ("c", "a")]),
            [Aside(0), Rename(2), Rename(1), Back(0)]
        );
        assert_eq!(steps(&[("a", "a"), ("x", "y")]), [Rename(0), Rename(1)]);
        assert_eq!(steps(&[]), []);
    }

    /// A disk that refuses to replace a file, as `rename_no_replace` does.
    struct Disk(BTreeMap<String, usize>);

    impl Disk {
        fn rename(&mut self, from: &str, to: &str) {
            let file = self.0.remove(from).unwrap_or_else(|| panic!("no {from}"));
            assert!(
                self.0.insert(to.to_string(), file).is_none(),
                "{to} is taken"
            );
        }
    }

    proptest! {
        /// Any files, any new names, also each other's: all get theirs, and nothing is ever lost on the way.
        #[test]
        fn all_get_their_names(new in Just((0..40usize).collect::<Vec<_>>()).prop_shuffle(), count in 1..30usize) {
            // Files 0 to `count`, which want names from among 40, so some are each other's and some are free.
            let files: Vec<(String, String)> = (0..count).map(|i| (i.to_string(), new[i].to_string())).collect();
            let mut disk = Disk(files.iter().enumerate().map(|(i, (old, _))| (old.clone(), i)).collect());
            for step in order(&files) {
                match step {
                    Step::Rename(i) if files[i].0 == files[i].1 => {}
                    Step::Rename(i) => disk.rename(&files[i].0, &files[i].1),
                    Step::Aside(i) => disk.rename(&files[i].0, "aside"),
                    Step::Back(i) => disk.rename("aside", &files[i].1),
                }
                prop_assert_eq!(disk.0.len(), files.len());
                let chosen = |name: &String, file: usize| *name == files[file].0 || *name == files[file].1;
                prop_assert!(disk.0.iter().filter(|(name, &file)| !chosen(name, file)).count() <= 1);
            }
            for (i, (_, new)) in files.iter().enumerate() {
                prop_assert_eq!(disk.0.get(new), Some(&i));
            }
        }
    }
}
