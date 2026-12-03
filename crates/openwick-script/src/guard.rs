//! Pre-parse structural guard.
//!
//! The Starlark parser, resolver, compiler and the AST's `Drop` are recursive over the syntax tree. A script
//! such as `x = ((((((...` or `1+1+1+...` (a left-leaning chain of tens of thousands of operators fits inside the
//! 64 KiB source limit) would overflow the native stack and abort the whole process. Before the source reaches
//! the parser we therefore run a small lexical scan that bounds the *syntactic depth* every construct can reach:
//!
//! * nesting of `()[]{}`,
//! * runs of operators / postfix operators / keywords at the same bracket level (these build left-leaning or
//!   right-leaning trees), and
//! * indentation depth (nested `if`/`for`/`def` blocks).
//!
//! The scan is conservative (it over-counts) and linear in the source size. It does not need to understand the
//! language, only to bound depth; anything it lets through is parsed by the real parser.
use crate::ScriptError;

/// Maximum syntactic expression depth (bracket nesting plus operator chain length).
pub const MAX_EXPR_DEPTH: usize = 120;
/// Maximum block (indentation) depth.
pub const MAX_BLOCK_DEPTH: usize = 24;

fn too_deep(line: usize, what: &str, max: usize) -> ScriptError {
    ScriptError::new(
        format!("Script is too deeply nested ({what}; max {max})"),
        Some(line),
    )
}

const WORD_OPS: [&str; 10] = [
    "and", "or", "not", "in", "is", "if", "else", "lambda", "for", "def",
];

/// Checks `source`; `Ok(())` means the parser can safely be run on it.
pub fn check(source: &str) -> Result<(), ScriptError> {
    let b = source.as_bytes();
    let mut i = 0;
    let mut line = 1usize;
    // one counter per open bracket level (index 0 = top level of the logical line)
    let mut counters: Vec<usize> = vec![0];
    let mut sum = 0usize; // sum of counters
    let mut indents: Vec<usize> = vec![0];
    let mut at_line_start = true;

    macro_rules! bump {
        () => {{
            *counters.last_mut().unwrap() += 1;
            sum += 1;
            if sum + counters.len() - 1 > MAX_EXPR_DEPTH {
                return Err(too_deep(line, "expression", MAX_EXPR_DEPTH));
            }
        }};
    }

    while i < b.len() {
        let c = b[i];
        if at_line_start && counters.len() == 1 {
            // measure indentation of a logical line
            let mut width = 0;
            let mut j = i;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                width += if b[j] == b'\t' { 8 } else { 1 };
                j += 1;
            }
            if j < b.len() && b[j] != b'\n' && b[j] != b'\r' && b[j] != b'#' {
                while width < *indents.last().unwrap() {
                    indents.pop();
                }
                if width > *indents.last().unwrap() {
                    indents.push(width);
                    if indents.len() - 1 > MAX_BLOCK_DEPTH {
                        return Err(too_deep(line, "blocks", MAX_BLOCK_DEPTH));
                    }
                }
                at_line_start = false;
            }
            i = j;
            if i >= b.len() {
                break;
            }
            if !at_line_start {
                continue;
            }
        }
        let c = if i < b.len() { b[i] } else { c };
        match c {
            b'\n' => {
                line += 1;
                if counters.len() == 1 {
                    counters[0] = 0;
                    sum = 0;
                    at_line_start = true;
                }
                i += 1;
            }
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' | b'\'' => {
                // string literal (single, double or triple quoted); prefixes (r, b, f) are plain identifiers
                // to this scan, which is fine because they are followed by the quote
                let triple = b.get(i + 1) == Some(&c) && b.get(i + 2) == Some(&c);
                i += if triple { 3 } else { 1 };
                loop {
                    if i >= b.len() {
                        break;
                    }
                    if b[i] == b'\\' {
                        if b.get(i + 1) == Some(&b'\n') {
                            line += 1;
                        }
                        i += 2;
                        continue;
                    }
                    if b[i] == b'\n' {
                        line += 1;
                        if !triple {
                            break; // unterminated: let the parser report it
                        }
                    }
                    if b[i] == c {
                        if !triple {
                            i += 1;
                            break;
                        }
                        if b.get(i + 1) == Some(&c) && b.get(i + 2) == Some(&c) {
                            i += 3;
                            break;
                        }
                    }
                    i += 1;
                }
            }
            b'(' | b'[' | b'{' => {
                bump!(); // call / index / literal in the parent chain
                counters.push(0);
                if counters.len() - 1 + sum > MAX_EXPR_DEPTH {
                    return Err(too_deep(line, "brackets", MAX_EXPR_DEPTH));
                }
                i += 1;
            }
            b')' | b']' | b'}' => {
                if counters.len() > 1 {
                    sum -= counters.pop().unwrap();
                }
                i += 1;
            }
            b',' => {
                let top = counters.last_mut().unwrap();
                sum -= *top;
                *top = 0;
                i += 1;
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>' | b'=' | b'!' | b'&' | b'|' | b'^'
            | b'~' | b'@' | b'.' | b':' => {
                bump!();
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let s = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                // SAFETY of slicing: identifier bytes are ASCII
                if WORD_OPS.contains(&&source[s..i]) {
                    bump!();
                }
            }
            _ => i += 1,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_code() {
        let src = "x = ema(close, 12)\nfor i in range(10):\n    if x[i] > 1 and x[i] < 2:\n        print(i)\n";
        assert!(check(src).is_ok());
        let long_list = format!("x = [{}]", "-1.5, ".repeat(5000));
        assert!(check(&long_list).is_ok(), "commas reset the chain counter");
    }

    #[test]
    fn rejects_deep_shapes() {
        for src in [
            format!("x = {}1{}", "(".repeat(500), ")".repeat(500)),
            format!("x = 1{}", "+1".repeat(500)),
            format!("x = {}1", "-".repeat(500)),
            format!("x = {}True", "not ".repeat(500)),
            format!("x = {}1", "lambda: ".repeat(500)),
            format!("x = [1]{}", "[0]".repeat(500)),
            format!("x = [].a{}", ".x".repeat(500)),
        ] {
            assert!(check(&src).is_err(), "{}", &src[..20]);
        }
    }

    #[test]
    fn rejects_deep_blocks() {
        let mut src = String::new();
        for d in 0..40 {
            src.push_str(&" ".repeat(d));
            src.push_str("if True:\n");
        }
        src.push_str(&" ".repeat(40));
        src.push_str("pass\n");
        assert!(check(&src).is_err());
    }

    #[test]
    fn strings_and_comments_are_ignored() {
        let src = format!(
            "x = \"{}\"  # {}\ny = '''{}'''\n",
            "(".repeat(999),
            "(".repeat(999),
            "[".repeat(999)
        );
        assert!(check(&src).is_ok());
    }
}
