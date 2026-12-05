//! What a member's source shows the `property` and `acceptance` layers, and
//! the `test_filter` its structure suggests.
//!
//! A layer counts a test when a `::` segment of its name starts with the
//! filter (PROTOCOL.md §6.5.1, §9). `adopt` renames no test and writes none.
//! It proposes a filter only from tests that are what the layer asks for by
//! their structure (those in `proptest!` or `quickcheck!` blocks; those that
//! run the crate's binary), and only when one prefix matches exactly them.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::Path;

use super::workspace::{rust_files, Member};
use crate::suppressions::strip_comments_and_strings;

/// One test, by the segments of its name.
#[derive(Debug, PartialEq, Eq)]
struct Test {
    segments: Vec<String>,
    /// Inside a `proptest!` or `quickcheck!` block, or `#[quickcheck]`.
    property: bool,
    /// In an integration file that runs the crate's binary.
    journey: bool,
}

impl Test {
    fn starts(&self, filter: &str) -> bool {
        self.segments.iter().any(|part| part.starts_with(filter))
    }
}

/// What a member's own tests look like to one layer.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Structure {
    /// How many are what the layer asks for by their structure.
    pub(super) tests: usize,
    /// A prefix only those share, when there is one.
    pub(super) prefix: Option<String>,
}

/// Which tests are what a layer asks for by their structure.
type Wanted = fn(&Test) -> bool;

/// The tests of `member` that `layer` (`property` or `acceptance`) asks for.
pub(super) fn structure(member: &Member, layer: &str) -> Structure {
    let wanted: Wanted = if layer == "property" {
        |test| test.property
    } else {
        |test| test.journey
    };
    let tests = tests_of(member);
    Structure {
        tests: tests.iter().filter(|test| wanted(test)).count(),
        prefix: proposal(&tests, wanted),
    }
}

/// The longest prefix the wanted tests' names share, when it matches no other
/// test.
fn proposal(tests: &[Test], wanted: Wanted) -> Option<String> {
    let names: Vec<&str> = tests
        .iter()
        .filter(|test| wanted(test))
        .filter_map(|test| test.segments.last().map(String::as_str))
        .collect();
    let prefix = shared_prefix(&names)?;
    let exact = tests
        .iter()
        .all(|test| test.starts(&prefix) == wanted(test));
    exact.then_some(prefix)
}

fn shared_prefix(names: &[&str]) -> Option<String> {
    let (first, rest) = names.split_first()?;
    let prefix: String = first
        .chars()
        .enumerate()
        .take_while(|(at, c)| rest.iter().all(|name| name.chars().nth(*at) == Some(*c)))
        .map(|(_, c)| c)
        .collect();
    (!prefix.is_empty()).then_some(prefix)
}

/// The tests under `src/` and `tests/`.
fn tests_of(member: &Member) -> Vec<Test> {
    let mut found = Vec::new();
    for (top, integration) in [("src", None), ("tests", Some(member.has_bin()))] {
        let root = member.dir.join(top);
        for file in rust_files(&root) {
            found.extend(file_tests(&root, &file, integration));
        }
    }
    found
}

/// The tests of `file`, under `root`. `integration` is `None` for a unit-test
/// tree, and otherwise says whether the crate has a binary to run.
fn file_tests(root: &Path, file: &Path, integration: Option<bool>) -> Vec<Test> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let journey = integration == Some(true) && runs_binary(&text);
    let modules = match integration {
        Some(_) => Vec::new(),
        None => module_path(file.strip_prefix(root).unwrap_or(file)),
    };
    let mut found = scan(&text, &modules);
    for test in &mut found {
        test.journey = journey;
    }
    found
}

fn runs_binary(text: &str) -> bool {
    text.contains("CARGO_BIN_EXE_") || text.contains("cargo_bin(")
}

/// The module a unit-test file under `src/` is: `a/b.rs` and `a/b/mod.rs` are
/// `a::b`; the crate roots are the crate.
fn module_path(file: &Path) -> Vec<String> {
    let mut parts: Vec<String> = file
        .with_extension("")
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts
        .last()
        .is_some_and(|last| matches!(last.as_str(), "lib" | "main" | "mod"))
    {
        parts.pop();
    }
    parts
}

/// What an open brace belongs to.
enum Block {
    Module,
    Properties,
    Other,
}

#[derive(Default)]
struct Scan {
    modules: Vec<String>,
    blocks: Vec<Block>,
    /// The attributes seen since the last item.
    test: bool,
    quickcheck: bool,
    found: Vec<Test>,
}

impl Scan {
    fn in_properties(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| matches!(block, Block::Properties))
    }

    fn function(&mut self, name: &str) {
        let property = self.quickcheck || self.in_properties();
        if self.test || property {
            let mut segments = self.modules.clone();
            segments.push(name.to_string());
            self.found.push(Test {
                segments,
                property,
                journey: false,
            });
        }
        self.test = false;
        self.quickcheck = false;
    }

    fn close(&mut self) {
        if matches!(self.blocks.pop(), Some(Block::Module)) {
            self.modules.pop();
        }
    }

    fn attribute(&mut self, words: &[&str]) {
        self.test |= words.first() == Some(&"test") || words.get(1) == Some(&"test");
        self.quickcheck |= words.first() == Some(&"quickcheck");
    }

    /// Reads what starts at `rest` and returns how many tokens it took.
    fn step(&mut self, rest: &[&str]) -> usize {
        match rest {
            ["mod", name, "{", ..] => {
                self.modules.push((*name).to_string());
                self.blocks.push(Block::Module);
                3
            }
            ["proptest" | "quickcheck", "!", "{" | "(", ..] => {
                self.blocks.push(Block::Properties);
                3
            }
            ["#", "[", inside @ ..] => {
                let end = inside.iter().position(|token| *token == "]").unwrap_or(0);
                let words: Vec<&str> = inside
                    .iter()
                    .take(end)
                    .filter(|token| **token != ":")
                    .copied()
                    .collect();
                self.attribute(&words);
                2
            }
            // `fn(u8)` is a type, not a function.
            ["fn", name, ..] if name.starts_with(|c: char| c.is_alphanumeric() || c == '_') => {
                self.function(name);
                2
            }
            _ => {
                self.bracket(rest.first());
                1
            }
        }
    }

    /// Opens or closes a block at a bracket.
    fn bracket(&mut self, token: Option<&&str>) {
        match token.copied() {
            Some("{" | "(") => self.blocks.push(Block::Other),
            Some("}" | ")") => self.close(),
            _ => {}
        }
    }
}

/// The tests of one file, whose module is `modules`.
fn scan(source: &str, modules: &[String]) -> Vec<Test> {
    let code = strip_comments_and_strings(source);
    let tokens = tokens(&code);
    let mut state = Scan {
        modules: modules.to_vec(),
        ..Scan::default()
    };
    let mut rest = tokens.as_slice();
    while !rest.is_empty() {
        // At least one, so the scan always ends.
        let taken = state.step(rest).max(1);
        rest = rest.get(taken..).unwrap_or_default();
    }
    state.found
}

/// Words and single punctuation marks.
fn tokens(code: &str) -> Vec<&str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    let mut rest = code.trim_start();
    while let Some(first) = rest.chars().next() {
        let length = if word(first) {
            // At least the first character, so the split always moves on.
            rest.find(|c| !word(c))
                .unwrap_or(rest.len())
                .max(first.len_utf8())
        } else {
            first.len_utf8()
        };
        let (token, after) = rest.split_at(length);
        found.push(token);
        rest = after.trim_start();
    }
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_function_pointer_type_is_no_test_and_an_underscore_name_is_one() {
        let source = "proptest! { #[test] fn rp_a(f in any::<fn(u8)>()) {} }\n\
                      #[test]\nfn _hidden() {}\n";
        let names: Vec<String> = super::scan(source, &[])
            .iter()
            .map(|test| test.segments.join("::"))
            .collect();
        assert_eq!(names, ["rp_a", "_hidden"]);
    }

    use super::{module_path, proposal, scan, shared_prefix, Test, Wanted};
    use std::path::Path;

    fn names(tests: &[Test]) -> Vec<(String, bool)> {
        tests
            .iter()
            .map(|test| (test.segments.join("::"), test.property))
            .collect()
    }

    fn plain(name: &str) -> (String, bool) {
        (name.to_string(), false)
    }

    fn property(name: &str) -> (String, bool) {
        (name.to_string(), true)
    }

    #[test]
    fn tests_are_read_with_their_modules_and_the_blocks_they_are_in() {
        let source = r#"
            fn helper(call: fn(u8) -> u8) {}
            #[test] fn plain() { let x = (1, [2]); }
            mod outer {
                #[tokio::test]
                async fn waits() {}
                proptest! {
                    #![proptest_config(cfg())]
                    #[test]
                    fn rp_round(x in 0..9u8) { assert!(x < 9); }
                }
                fn not_a_test() {}
            }
            #[quickcheck] fn qc_holds(x: u8) -> bool { true }
            // #[test] fn commented() {}
        "#;
        assert_eq!(
            names(&scan(source, &["policy".to_string()])),
            [
                plain("policy::plain"),
                plain("policy::outer::waits"),
                property("policy::outer::rp_round"),
                property("policy::qc_holds"),
            ]
        );
    }

    #[test]
    fn a_unit_file_is_the_module_its_path_says() {
        for (file, want) in [
            ("lib.rs", vec![]),
            ("main.rs", vec![]),
            ("policy.rs", vec!["policy"]),
            ("a/mod.rs", vec!["a"]),
            ("a/b.rs", vec!["a", "b"]),
        ] {
            assert_eq!(module_path(Path::new(file)), want, "{file}");
        }
    }

    #[test]
    fn a_prefix_is_proposed_only_when_it_matches_exactly_the_wanted_tests() {
        let test = |name: &str, property: bool| Test {
            segments: name.split("::").map(str::to_string).collect(),
            property,
            journey: false,
        };
        let wanted: Wanted = |test| test.property;
        let exact = [
            test("a::rp_one", true),
            test("rp_two", true),
            test("other", false),
        ];
        assert_eq!(proposal(&exact, wanted).as_deref(), Some("rp_"));
        // A plain test, or a module, that the prefix would also count.
        for stray in ["rp_helper", "rp_tests::other"] {
            let tests = [
                test("rp_one", true),
                test("rp_two", true),
                test(stray, false),
            ];
            assert_eq!(proposal(&tests, wanted), None, "{stray}");
        }
        let none = [test("alpha", true), test("beta", true)];
        assert_eq!(proposal(&none, wanted), None);
        assert_eq!(proposal(&[test("a", false)], wanted), None);
        assert_eq!(shared_prefix(&["abc", "abd", "ab"]).as_deref(), Some("ab"));
        assert_eq!(shared_prefix(&["solo"]).as_deref(), Some("solo"));
        assert_eq!(shared_prefix(&[]), None);
    }
}
