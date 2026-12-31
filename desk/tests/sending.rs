use lumora_desk::sending::{Change, Confirmation};
use std::net::Ipv4Addr;

#[test]
fn preview_requires_active_distinct_cards() {
    let a = Ipv4Addr::LOCALHOST;
    let b = Ipv4Addr::new(192, 0, 2, 1);
    let change = Change::On(a, Some(b));
    let mut cards = vec![("First".into(), a)];
    assert!(change.preview(&[1, 2], "", &cards).is_err());
    cards.push(("First".into(), b));
    assert!(change.preview(&[1, 2], "", &cards).is_err());
    cards[1].0 = "Second".into();
    let preview = change.preview(&[1, 2], "Output", &cards).unwrap();
    for word in ["First", "Second", "[1, 2]", "Output"] {
        assert!(preview.contains(word));
    }
    assert!(change.preview(&[], "", &cards).is_err());
}

#[test]
fn only_the_operator_who_saw_the_current_output_can_confirm_once() {
    let mut pending = Confirmation::default();
    for (who, show, output) in [("Pat", 1, "A"), ("Lee", 2, "A"), ("Lee", 1, "B")] {
        pending.ask("Lee".into(), 1, "A".into(), Change::Off);
        assert!(pending.confirm(who, show, |_| Ok(output.into())).is_err());
    }
    pending.ask("Lee".into(), 1, "A".into(), Change::Off);
    assert_eq!(
        pending.confirm("Lee", 1, |_| Ok("A".into())).unwrap(),
        Change::Off
    );
    assert!(pending.confirm("Lee", 1, |_| Ok("A".into())).is_err());
}
