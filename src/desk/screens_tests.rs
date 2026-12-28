use super::*;

fn shape(name: &str, x: f64, w: f64) -> Shape {
    let screen = Rect::new(x, 0.0, w, 900.0);
    (name.into(), screen, Rect::new(x, 0.0, w, 860.0))
}

/// Two screens side by side, the user on the left one.
fn two() -> Desk {
    let mut desk = Desk::new(1.0, 1.0);
    desk.set_screens(&[shape("a", 0.0, 1600.0), shape("b", 1600.0, 1200.0)]);
    desk
}

fn rect(desk: &Desk, id: Id) -> Rect {
    desk.rect(desk.get(id).unwrap())
}

fn place(desk: &Desk, id: Id) -> usize {
    desk.get(id).unwrap().place()
}

#[test]
fn a_window_opens_on_the_screen_the_user_is_on() {
    let mut desk = two();
    desk.open(1, (600.0, 400.0), None);
    desk.be_on(desk.place_at(1700.0, 100.0));
    desk.open(2, (600.0, 400.0), None);
    assert_eq!((place(&desk, 1), place(&desk, 2)), (0, 1));
    assert!(rect(&desk, 2).x > 1600.0);
    // A dialog stays with its window
    desk.open(3, (200.0, 100.0), Some(1));
    assert_eq!(place(&desk, 3), 0);
}

#[test]
fn all_screens_show_the_same_workspace() {
    let mut desk = two();
    desk.open(1, (600.0, 400.0), None);
    desk.be_on(1);
    desk.open(2, (600.0, 400.0), None);
    desk.go_to(3);
    assert_eq!((desk.shown().count(), desk.focus()), (0, None));
    assert_eq!((desk.used(), desk.here()), (5, 1));
    desk.raise(1);
    assert_eq!(
        (desk.shown().count(), desk.here(), desk.current()),
        (2, 0, 0)
    );
}

#[test]
fn a_window_is_dragged_to_the_other_screen() {
    let mut desk = two();
    desk.open(1, (600.0, 400.0), None);
    let at = rect(&desk, 1);
    let mut held = desk.begin_move(1, at.x + 10.0, at.y + 10.0).unwrap();
    desk.move_to(&mut held, 1700.0, 300.0);
    assert_eq!((place(&desk, 1), desk.here()), (1, 1));
    assert_eq!(rect(&desk, 1), Rect::new(1690.0, 290.0, 600.0, 400.0));
    // At the border between them it takes the half of the right one
    desk.move_to(&mut held, 1602.0, 450.0);
    desk.drop(&held, 1602.0, 450.0);
    let half = rect(&desk, 1);
    assert_eq!((half.x, half.bottom()), (1608.0, 852.0));
}

#[test]
fn the_keys_take_a_window_over_as_well() {
    let mut desk = two();
    desk.open(1, (600.0, 400.0), None);
    desk.push(1, 1, 0);
    desk.push(1, 1, 0);
    assert_eq!((place(&desk, 1), desk.focus()), (1, Some(1)));
    assert_eq!(desk.get(1).unwrap().mode, Mode::Snapped(Zone::Left));
    desk.push(1, -1, 0);
    assert_eq!(place(&desk, 1), 0);
    assert_eq!(desk.get(1).unwrap().mode, Mode::Snapped(Zone::Right));
    // There is nothing further to the left
    desk.push(1, -1, 0);
    desk.push(1, -1, 0);
    desk.push(1, -1, 0);
    assert_eq!(desk.get(1).unwrap().mode, Mode::Snapped(Zone::Left));
}

#[test]
fn windows_come_back_with_their_screen() {
    let mut desk = two();
    desk.open(1, (600.0, 400.0), None);
    desk.be_on(1);
    desk.go_to(2);
    desk.open(2, (600.0, 400.0), None);
    let (one, two) = (rect(&desk, 1), rect(&desk, 2));
    desk.set_screens(&[shape("a", 0.0, 1600.0)]);
    assert_eq!((place(&desk, 2), desk.here()), (0, 0));
    assert!(rect(&desk, 2).x < 1600.0);
    assert_eq!(rect(&desk, 1), one, "the others stay");
    desk.set_screens(&[shape("a", 0.0, 1600.0), shape("b", 1600.0, 1200.0)]);
    assert_eq!((place(&desk, 2), rect(&desk, 2)), (1, two));
    assert_eq!(desk.get(2).unwrap().space(), 2);
}

#[test]
fn a_window_of_a_larger_screen_is_wholly_seen_on_a_smaller_one() {
    let mut desk = two();
    let large = ("c".into(), Rect::new(1600.0, 0.0, 3000.0, 2000.0));
    let large: Shape = (large.0, large.1, large.1);
    let small = shape("a", 0.0, 1600.0);
    desk.set_screens(&[small.clone(), large.clone()]);
    desk.be_on(1);
    desk.open(1, (600.0, 400.0), None);
    let at = rect(&desk, 1);
    let mut held = desk.begin_move(1, at.x, at.y).unwrap();
    desk.move_to(&mut held, 3900.0, 1500.0);
    let before = rect(&desk, 1);
    desk.set_screens(std::slice::from_ref(&small));
    let r = rect(&desk, 1);
    assert_eq!((r.right(), r.bottom()), (1600.0, 860.0));
    desk.set_screens(&[small, large]);
    assert_eq!(rect(&desk, 1), before);
}

#[test]
fn a_window_moved_since_stays_where_it_was_put() {
    let mut desk = two();
    desk.open(1, (600.0, 400.0), None);
    desk.set_screens(&[shape("b", 0.0, 1200.0)]);
    desk.set_screens(&[shape("b", 0.0, 1200.0), shape("c", 1200.0, 800.0)]);
    desk.move_over(1, 1);
    let all = [
        shape("a", 2000.0, 1600.0),
        shape("b", 0.0, 1200.0),
        shape("c", 1200.0, 800.0),
    ];
    desk.set_screens(&all);
    assert_eq!(place(&desk, 1), 2);
}

#[test]
fn every_point_belongs_to_a_screen() {
    let desk = two();
    assert_eq!(desk.place_at(1599.9, 10.0), 0);
    assert_eq!(desk.place_at(1600.0, 10.0), 1);
    assert_eq!(desk.place_at(-50.0, 2000.0), 0);
    assert_eq!(desk.place_at(9000.0, 10.0), 1);
}
