//! What formatted queries look like. An input that starts with `// width 40`
//! is formatted to that width.

use cyrs_fmt::{FormatOptions, format_with};

#[test]
fn golden() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
    cyrs_testkit::golden(dir, |input| {
        let mut options = FormatOptions::default();
        let mut text = input;
        let width = input.strip_prefix("// width ");
        if let Some((width, rest)) = width.and_then(|s| s.split_once('\n')) {
            options.width = width.parse().expect("a number");
            text = rest;
        }
        let formatted = format_with(text, &options).unwrap_or_else(|error| error.to_string());
        formatted.trim_end_matches('\n').to_owned()
    });
}
