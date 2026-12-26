//! Gel books. All data here is made up.

use lumora_desk::gels::*;
use serde_json::{json, Value};

fn filter(number: &str, name: &str, curve: Option<Vec<(f64, f64)>>) -> Filter {
    Filter::new(number.into(), name.into(), "made up".into(), curve).unwrap()
}

/// Level in each of the three bands that the hue is estimated from.
fn bands(blue: f64, green: f64, red: f64) -> Option<Vec<(f64, f64)>> {
    Some(vec![
        (400.0, blue),
        (495.0, blue),
        (500.0, green),
        (595.0, green),
        (600.0, red),
        (700.0, red),
    ])
}

fn book() -> Book {
    Book::new(
        "Test".into(),
        vec![
            filter("10", "delta", bands(0.9, 0.1, 0.1)),
            filter("9", "Charlie", None),
            filter("100", "bravo", bands(0.1, 0.9, 0.1)),
            filter("A2", "Echo", bands(0.5, 0.5, 0.5)),
            filter("2", "alpha red", bands(0.1, 0.1, 0.9)),
            filter("11", "Foxtrot pink", bands(0.5, 0.1, 0.9)),
        ],
    )
    .unwrap()
}

fn numbers(filters: Vec<&Filter>) -> Vec<&str> {
    filters.into_iter().map(Filter::number).collect()
}

/// A file with one thing changed in it, and why it is refused.
fn refused(change: impl FnOnce(&mut Value)) -> String {
    let mut file: Value = serde_json::from_str(&book().write()).unwrap();
    change(&mut file);
    Book::read(file.to_string().as_bytes()).unwrap_err()
}

fn says(reason: String, part: &str) {
    assert!(reason.contains(part), "{reason:?} does not say {part:?}");
}

#[test]
fn what_is_written_is_read_again() {
    let book = book();
    let read = Book::read(book.write().as_bytes()).unwrap();
    assert_eq!(read, book);
    assert_eq!(read.name(), "Test");
    let first = &read.filters()[0];
    assert_eq!((first.number(), first.name()), ("10", "delta"));
    assert_eq!(first.source(), "made up");
    assert_eq!(first.curve().unwrap()[0], (400.0, 0.9));
    assert_eq!(read.filters()[1].curve(), None);
}

#[test]
fn the_examples_read() {
    let book = Book::read(include_bytes!("../../gels/examples.json")).unwrap();
    assert_eq!(book.name(), "Examples");
    assert!(book
        .filters()
        .iter()
        .all(|f| f.name().starts_with("Example")));
    assert!(book.filters().iter().any(|f| f.curve().is_none()));
    assert_eq!(
        numbers(book.sorted(Order::Hue)),
        ["EX1", "EX2", "EX3", "EX4", "EX5"]
    );
}

#[test]
fn search_by_number_or_name_or_a_part() {
    let book = book();
    assert_eq!(numbers(book.search("100")), ["100"]);
    assert_eq!(numbers(book.search("10")), ["10", "100"]);
    assert_eq!(numbers(book.search("a2")), ["A2"]);
    assert_eq!(numbers(book.search(" CHARLIE ")), ["9"]);
    assert_eq!(numbers(book.search("ink")), ["11"]);
    assert!(book.search("zulu").is_empty());
    assert_eq!(book.search("").len(), 6);
}

#[test]
fn sort_by_number_name_and_hue() {
    let book = book();
    assert_eq!(
        numbers(book.sorted(Order::Number)),
        ["2", "9", "10", "11", "100", "A2"]
    );
    assert_eq!(
        numbers(book.sorted(Order::Name)),
        ["2", "100", "9", "10", "A2", "11"]
    );
    // Red, green, blue, pink, then no hue and no curve.
    assert_eq!(
        numbers(book.sorted(Order::Hue)),
        ["2", "100", "10", "11", "A2", "9"]
    );
}

#[test]
fn a_file_that_is_wrong_is_refused() {
    says(refused(|f| f["revision"] = json!(2)), "revision 2");
    says(refused(|f| f["extra"] = json!(1)), "cannot be read");
    says(
        refused(|f| f["filters"][0]["extra"] = json!(1)),
        "cannot be read",
    );
    says(refused(|f| f["name"] = json!(" ")), "name of the book");
    says(refused(|f| f["filters"] = json!([])), "no filters");
    says(
        refused(|f| f["filters"][1]["number"] = json!("")),
        "filter 2: the number is missing",
    );
    let long = "x".repeat(MAX_NUMBER + 1);
    says(
        refused(|f| f["filters"][0]["number"] = json!(long)),
        "longer",
    );
    let long = "x".repeat(MAX_TEXT + 1);
    says(refused(|f| f["filters"][0]["name"] = json!(long)), "longer");
    says(
        refused(|f| f["filters"][0]["source"] = json!("a\nb")),
        "control character",
    );
    says(
        refused(|f| f["filters"][1]["number"] = json!("10")),
        "twice",
    );
    says(
        refused(|f| f["filters"][4]["number"] = json!("a2")),
        "twice",
    );
    for spaced in [" 10", "10 ", "\u{a0}10"] {
        says(
            refused(|f| f["filters"][1]["number"] = json!(spaced)),
            "space around",
        );
    }
    let curve = |points: Value| refused(|f| f["filters"][0]["curve"] = points);
    says(curve(json!([[400, 0.5]])), "fewer than two");
    says(curve(json!([[359, 0], [400, 1]])), "outside 360 to 830");
    says(curve(json!([[400, 0], [831, 1]])), "outside 360 to 830");
    says(curve(json!([[500, 0], [500, 1]])), "do not rise");
    says(curve(json!([[400, -0.1], [500, 1]])), "outside 0 to 1");
    says(curve(json!([[400, 0], [500, 1.1]])), "outside 0 to 1");
    says(curve(json!([[400, 0, 1], [500, 1]])), "cannot be read");
}

#[test]
fn what_is_too_large_is_refused() {
    says(
        Book::read(&vec![b' '; MAX_BYTES + 1]).unwrap_err(),
        "larger than",
    );
    let many = |count, curve: Option<Vec<(f64, f64)>>| {
        let filters = (0..count)
            .map(|i: usize| filter(&i.to_string(), "n", curve.clone()))
            .collect();
        Book::new("Big".into(), filters)
    };
    says(many(MAX_FILTERS + 1, None).unwrap_err(), "more than");
    let points = |count: usize| (0..count).map(|i| (360.0 + i as f64 * 0.4, 0.5)).collect();
    let long = Filter::new(
        "1".into(),
        "n".into(),
        "s".into(),
        Some(points(MAX_POINTS + 1)),
    );
    says(long.unwrap_err(), "more than");
    says(
        many(MAX_FILTERS, Some(points(MAX_POINTS))).unwrap_err(),
        "larger than",
    );
    let nan = vec![(400.0, f64::NAN), (500.0, 1.0)];
    let bad = Filter::new("1".into(), "n".into(), "s".into(), Some(nan));
    says(bad.unwrap_err(), "outside 0 to 1");
}
