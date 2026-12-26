//! Strict pre-function `// tops:complexity time=<order> space=<order>` parser.
//!
//! Annotations are checked assertions, never exemptions: malformed lines fail
//! closed naming `file:line`, and valid claims are compared against detected
//! structural bounds by the caller.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

/// Asymptotic complexity lattice ordered from constant to exponential.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Order {
    #[default]
    Constant,
    Logarithmic,
    Linear,
    Linearithmic,
    Quadratic,
    Cubic,
    Exponential,
    Unknown,
}

const ORDER_TABLE: &[(Order, &str, Option<u8>)] = &[
    (Order::Constant, "O(1)", Some(0)),
    (Order::Logarithmic, "O(log n)", Some(1)),
    (Order::Linear, "O(n)", Some(2)),
    (Order::Linearithmic, "O(n log n)", Some(3)),
    (Order::Quadratic, "O(n^2)", Some(4)),
    (Order::Cubic, "O(n^3)", Some(5)),
    (Order::Exponential, "O(2^n)", Some(6)),
    (Order::Unknown, "unknown", None),
];

impl Order {
    /// Canonical string representation used in reports and diagnostics.
    pub(crate) fn as_str(self) -> &'static str {
        ORDER_TABLE
            .iter()
            .find(|(order, _, _)| *order == self)
            .map_or("unknown", |(_, label, _)| *label)
    }

    /// Parse a canonical complexity order token.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let needle = raw.trim();
        ORDER_TABLE
            .iter()
            .find(|(_, label, _)| *label == needle)
            .map(|(order, _, _)| *order)
    }

    /// Numeric lattice rank for known bounds; `None` for [`Order::Unknown`].
    pub(crate) fn known_rank(self) -> Option<u8> {
        ORDER_TABLE
            .iter()
            .find(|(order, _, _)| *order == self)
            .and_then(|(_, _, rank)| *rank)
    }

    /// Baseline structural order for loop nesting depth `depth`.
    pub(crate) const fn for_loop_depth(depth: usize) -> Self {
        match depth {
            0 => Self::Constant,
            1 => Self::Linear,
            2 => Self::Quadratic,
            _ => Self::Cubic,
        }
    }

    /// Raise a known time bound by one loop factor, capped at `O(n^3)`.
    pub(crate) fn mul_n(self) -> Self {
        match self {
            Self::Constant | Self::Logarithmic => Self::Linear,
            Self::Linear | Self::Linearithmic => Self::Quadratic,
            Self::Quadratic | Self::Cubic => Self::Cubic,
            other => other,
        }
    }

    /// Return the larger of two known bounds, keeping the known one on `Unknown`.
    pub(crate) fn max_known(self, other: Self) -> Self {
        match (self.known_rank(), other.known_rank()) {
            (Some(a), Some(b)) if b > a => other,
            (None, Some(_)) => other,
            _ => self,
        }
    }
}

/// Verified complexity claim attached immediately above a production function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Annotation {
    pub(crate) line: usize,
    pub(crate) time: Option<Order>,
    pub(crate) space: Option<Order>,
}

/// Scan contiguous comment and attribute lines immediately above `anchor_line`
/// (1-indexed) for at most one `// tops:complexity ...` annotation.
///
/// # Errors
/// Returns `file:line: ...` when an annotation is duplicated, malformed, or
/// names an unknown key or order token.
pub(crate) fn parse_preceding(
    file: &str,
    lines: &[&str],
    anchor_line: usize,
) -> Result<Option<Annotation>, String> {
    let end = anchor_line.saturating_sub(1).min(lines.len());
    let mut found: Option<Annotation> = None;
    let mut attr_depth: usize = 0;
    for (idx, raw) in lines.iter().take(end).enumerate().rev() {
        let trimmed = raw.trim();
        if let Some(next_depth) = skip_attr_line(trimmed, attr_depth) {
            attr_depth = next_depth;
            continue;
        }
        let Some(comment) = trimmed.strip_prefix("//") else {
            break;
        };
        let Some(rest) = annotation_body(comment.trim_start()) else {
            continue;
        };
        let line_no = idx.saturating_add(1);
        assign_annotation(file, line_no, rest, &mut found)?;
    }
    Ok(found)
}

fn skip_attr_line(trimmed: &str, depth: usize) -> Option<usize> {
    let enters = depth == 0 && (trimmed.starts_with("#[") || trimmed.ends_with(']'));
    if depth == 0 && !enters {
        return None;
    }
    let closes = trimmed.bytes().filter(|b| *b == b']').count();
    let opens = trimmed.bytes().filter(|b| *b == b'[').count();
    Some(depth.saturating_add(closes).saturating_sub(opens))
}

fn assign_annotation(
    file: &str,
    line_no: usize,
    rest: &str,
    found: &mut Option<Annotation>,
) -> Result<(), String> {
    if found.is_some() {
        return Err(format!(
            "{file}:{line_no}: duplicate // tops:complexity annotation"
        ));
    }
    *found = Some(parse_body(file, line_no, rest)?);
    Ok(())
}

fn annotation_body(comment: &str) -> Option<&str> {
    let after = comment.strip_prefix("tops:complexity")?;
    if after.is_empty() || after.starts_with(char::is_whitespace) {
        Some(after.trim())
    } else {
        None
    }
}

fn parse_body(file: &str, line_no: usize, body: &str) -> Result<Annotation, String> {
    if body.is_empty() {
        return Err(format!(
            "{file}:{line_no}: empty // tops:complexity annotation; expected time=<O(...)> and/or space=<O(...)>"
        ));
    }
    let mut time = None;
    let mut space = None;
    let mut rest = body;
    while !rest.is_empty() {
        let (key, val, next) = split_pair(file, line_no, rest)?;
        let order = Order::parse(val).ok_or_else(|| {
            format!("{file}:{line_no}: invalid complexity order `{val}` for `{key}`")
        })?;
        match key {
            "time" => assign_once(file, line_no, "time", &mut time, order)?,
            "space" => assign_once(file, line_no, "space", &mut space, order)?,
            other => {
                return Err(format!(
                    "{file}:{line_no}: unknown key `{other}` in // tops:complexity (expected `time` or `space`)"
                ));
            }
        }
        rest = next.trim_start();
    }
    Ok(Annotation {
        line: line_no,
        time,
        space,
    })
}

fn assign_once(
    file: &str,
    line_no: usize,
    key: &str,
    slot: &mut Option<Order>,
    order: Order,
) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!(
            "{file}:{line_no}: duplicate `{key}` in // tops:complexity annotation"
        ));
    }
    *slot = Some(order);
    Ok(())
}

fn split_pair<'a>(
    file: &str,
    line_no: usize,
    input: &'a str,
) -> Result<(&'a str, &'a str, &'a str), String> {
    let Some(eq) = input.find('=') else {
        return Err(format!(
            "{file}:{line_no}: malformed // tops:complexity token `{input}`; expected key=value"
        ));
    };
    let key = input.get(..eq).unwrap_or_default().trim();
    let after_eq = input
        .get(eq.saturating_add(1)..)
        .unwrap_or_default()
        .trim_start();
    let (val, rest) = if let Some(close) = after_eq
        .starts_with("O(")
        .then(|| after_eq.find(')'))
        .flatten()
    {
        let end = close.saturating_add(1);
        (
            after_eq.get(..end).unwrap_or_default(),
            after_eq.get(end..).unwrap_or_default(),
        )
    } else if let Some(ws) = after_eq.find(char::is_whitespace) {
        (
            after_eq.get(..ws).unwrap_or_default(),
            after_eq.get(ws..).unwrap_or_default(),
        )
    } else {
        (after_eq, "")
    };
    if key.is_empty() || val.is_empty() {
        return Err(format!(
            "{file}:{line_no}: malformed // tops:complexity token `{input}`; expected key=value"
        ));
    }
    Ok((key, val, rest))
}
