/// What a new desk has.
const GAP: f64 = 8.0;
const WHOLE: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1600.0,
    h: 900.0,
};

use super::*;

fn desk(windows: u64) -> Desk {
    let mut desk = Desk::new(1600.0, 900.0);
    for id in 1..=windows {
        desk.open(id, (600.0, 400.0), None);
    }
    desk
}

fn rect(desk: &Desk, id: Id) -> Rect {
    desk.rect(desk.get(id).unwrap())
}

fn drag(desk: &mut Desk, id: Id, from: (f64, f64), to: (f64, f64)) {
    let mut held = desk.begin_move(id, from.0, from.1).unwrap();
    desk.move_to(&mut held, to.0, to.1);
    desk.drop(&held, to.0, to.1);
}

fn pull(desk: &mut Desk, id: Id, edges: Edges, by: (f64, f64)) {
    let held = desk.begin_resize(id, edges, 0.0, 0.0).unwrap();
    desk.resize_to(&held, by.0, by.1);
}

const RIGHT: Edges = Edges {
    left: false,
    right: true,
    top: false,
    bottom: false,
};
const LEFT: Edges = Edges {
    left: true,
    right: false,
    top: false,
    bottom: false,
};

#[test]
fn a_window_opens_where_the_user_is_and_moves_no_other() {
    let mut desk = desk(1);
    let before = rect(&desk, 1);
    desk.open(2, (800.0, 500.0), None);
    assert_eq!(rect(&desk, 1), before);
    desk.go_to(3);
    desk.open(3, (500.0, 300.0), None);
    assert_eq!((desk.current(), desk.focus()), (3, Some(3)));
    assert_eq!(desk.shown().count(), 1);
    // Closing the last one leaves the user where he is
    desk.close(3);
    assert_eq!((desk.current(), desk.focus()), (3, None));
}

#[test]
fn a_window_nobody_asked_for_lies_below_and_leaves_the_keys() {
    let mut desk = desk(2);
    desk.open(3, (600.0, 400.0), None);
    assert!(desk.step_back(3, 2));
    let order: Vec<_> = desk.shown().map(|w| w.id).collect();
    assert_eq!((order, desk.focus()), (vec![1, 3, 2], Some(2)));
    // It goes without taking anything along
    desk.close(3);
    assert_eq!(desk.focus(), Some(2));
    // Nobody can be busy in a window out of sight
    desk.minimize(2);
    desk.open(4, (600.0, 400.0), None);
    assert!(!desk.step_back(4, 2));
    assert_eq!(desk.focus(), Some(4));
}

#[test]
fn windows_do_not_open_exactly_on_each_other() {
    let desk = desk(3);
    let [a, b, c] = [1, 2, 3].map(|id| rect(&desk, id));
    assert!(a.x < b.x && b.x < c.x && a.y < b.y);
}

#[test]
fn every_edge_can_be_pulled() {
    let mut desk = desk(1);
    let was = rect(&desk, 1);
    pull(&mut desk, 1, RIGHT, (100.0, 0.0));
    assert_eq!(rect(&desk, 1), Rect::new(was.x, was.y, 700.0, 400.0));
    pull(&mut desk, 1, LEFT, (-50.0, 0.0));
    assert_eq!(rect(&desk, 1), Rect::new(was.x - 50.0, was.y, 750.0, 400.0));
    // Never smaller than its program allows, and the far edge stays
    desk.set_least(1, (300.0, 200.0));
    pull(&mut desk, 1, LEFT, (2000.0, 0.0));
    assert_eq!(rect(&desk, 1).w, 300.0);
    assert_eq!(rect(&desk, 1).right(), was.x + 700.0);
}

#[test]
fn the_neighbour_gives_way() {
    let mut desk = desk(2);
    drag(&mut desk, 1, (600.0, 400.0), (2.0, 450.0));
    drag(&mut desk, 2, (700.0, 400.0), (1598.0, 450.0));
    let (a, b) = (rect(&desk, 1), rect(&desk, 2));
    assert_eq!((a.x, b.right(), b.x - a.right()), (GAP, 1600.0 - GAP, GAP));
    pull(&mut desk, 1, RIGHT, (300.0, 0.0));
    let (c, d) = (rect(&desk, 1), rect(&desk, 2));
    assert!((c.w - a.w - 300.0).abs() < 2.0 && (b.w - d.w - 300.0).abs() < 2.0);
    // Not further than the neighbour's program allows
    desk.set_least(2, (500.0, 100.0));
    pull(&mut desk, 1, RIGHT, (900.0, 0.0));
    assert!((rect(&desk, 2).w - 500.0).abs() < 1.5);
    let back = c.w - rect(&desk, 1).w;
    pull(&mut desk, 1, RIGHT, (back, 0.0));
    let (c, d) = (rect(&desk, 1), rect(&desk, 2));
    // Both still fill the desk, and both are still here
    assert_eq!((d.right(), d.x - c.right()), (1600.0 - GAP, GAP));
    assert_eq!(desk.shown().count(), 2);
}

#[test]
fn a_window_taken_from_its_place_gets_its_size_back() {
    let mut desk = desk(1);
    let was = rect(&desk, 1);
    drag(&mut desk, 1, (800.0, 300.0), (800.0, 1.0));
    assert_eq!(rect(&desk, 1), WHOLE.grown(-GAP));
    drag(&mut desk, 1, (1200.0, 20.0), (1200.0, 300.0));
    let now = rect(&desk, 1);
    assert_eq!((now.w, now.h), (was.w, was.h));
    assert!(now.contains(1200.0, 300.0), "under the pointer");
    // A click alone does not move it
    desk.toggle_fill(1);
    drag(&mut desk, 1, (800.0, 300.0), (802.0, 302.0));
    assert_eq!(rect(&desk, 1), WHOLE.grown(-GAP));
    desk.toggle_fill(1);
    assert_eq!(rect(&desk, 1), now);
}

#[test]
fn arranged_windows_share_the_desk() {
    let mut desk = desk(3);
    let free = rect(&desk, 2);
    desk.push(3, 1, 0);
    desk.toggle_arranged();
    let all = [1, 2, 3].map(|id| rect(&desk, id));
    assert_eq!((all[0].x, all[2].right()), (GAP, 1600.0 - GAP));
    pull(&mut desk, 1, RIGHT, (100.0, 0.0));
    let now = [1, 2, 3].map(|id| rect(&desk, id));
    assert!((now[0].w - all[0].w - 100.0).abs() < 2.0);
    assert!((all[1].w - now[1].w - 100.0).abs() < 2.0);
    assert_eq!(now[2], all[2], "the third is not touched");
    // Moving one over another changes their places
    let at = now[2].x + 100.0;
    drag(&mut desk, 1, (100.0, 100.0), (at, 100.0));
    assert!(rect(&desk, 1).x > rect(&desk, 2).x);
    desk.toggle_arranged();
    assert_eq!(rect(&desk, 2), free);
}

#[test]
fn minimized_windows_come_back() {
    let mut desk = desk(2);
    desk.minimize(2);
    assert_eq!((desk.focus(), desk.minimized().count()), (Some(1), 1));
    desk.go_to(4);
    desk.raise(2);
    assert_eq!((desk.current(), desk.focus()), (0, Some(2)));
    assert_eq!(desk.minimized().count(), 0);
}

#[test]
fn keys_do_what_the_mouse_does() {
    let mut desk = desk(1);
    let free = rect(&desk, 1);
    desk.push(1, -1, 0);
    assert_eq!(desk.get(1).unwrap().mode, Mode::Snapped(Zone::Left));
    let half = rect(&desk, 1).w;
    desk.widen(1, 0.1);
    assert!(rect(&desk, 1).w > half + 100.0);
    desk.push(1, 0, -1);
    assert_eq!(desk.get(1).unwrap().mode, Mode::Snapped(Zone::TopLeft));
    desk.push(1, 1, 0);
    assert_eq!(rect(&desk, 1), free);
    desk.push(1, 0, -1);
    assert_eq!(rect(&desk, 1), WHOLE.grown(-GAP));
}

#[test]
fn the_edge_is_found_beside_the_window() {
    let desk = desk(1);
    let r = rect(&desk, 1);
    let middle = r.y + 200.0;
    assert_eq!(desk.at(r.right() + 5.0, middle), Some((1, RIGHT)));
    assert_eq!(
        desk.at(r.right() - 10.0, middle),
        Some((1, Edges::default()))
    );
    assert_eq!(desk.at(r.right() + 20.0, middle), None);
    let corner = desk.at(r.x - 3.0, r.y - 3.0).unwrap().1;
    assert!(corner.left && corner.top && !corner.right && !corner.bottom);
}

#[test]
fn a_bar_keeps_its_room() {
    let mut desk = desk(0);
    let room = Rect::new(0.0, 0.0, 1600.0, 856.0);
    desk.set_screens(&[(String::new(), WHOLE, room)]);
    desk.open(1, (400.0, 300.0), None);
    desk.toggle_fill(1);
    // Maximised it keeps its distance, like the bar
    assert_eq!(rect(&desk, 1), room.grown(-GAP));
    desk.toggle_fullscreen(1);
    assert_eq!(rect(&desk, 1).h, 900.0);
    desk.set_mode(1, Mode::Snapped(Zone::Left));
    assert_eq!(rect(&desk, 1).bottom(), 856.0 - GAP);
}

#[test]
fn the_shell_minimises_by_way_of_a_workspace() {
    let mut desk = desk(0);
    desk.open(1, (400.0, 300.0), None);
    desk.open(2, (400.0, 300.0), None);
    assert_eq!(desk.used(), 2);
    desk.send(2, 1);
    desk.minimize_all_on(1);
    assert_eq!(desk.minimized().map(|w| w.id).collect::<Vec<_>>(), [2]);
    assert_eq!((desk.used(), desk.focus()), (2, Some(1)));
    // Brought back it is where it was
    desk.raise(2);
    assert_eq!((desk.current(), desk.focus()), (0, Some(2)));
}

#[test]
fn only_a_free_window_lies_above_the_others() {
    let mut desk = desk(2);
    desk.open(3, (300.0, 200.0), Some(2));
    let lifted = |desk: &Desk| [1, 2, 3].map(|id| desk.is_lifted(desk.get(id).unwrap()));
    assert_eq!(lifted(&desk), [true; 3]);
    desk.toggle_fill(1);
    assert_eq!(lifted(&desk), [false, true, true]);
    desk.toggle_fill(1);
    desk.toggle_arranged();
    // A dialog stays above the window that asked
    assert_eq!(lifted(&desk), [false, false, true]);
}

#[test]
fn the_settings_choose_how_windows_stand_at_first() {
    let mut desk = desk(2);
    let free = rect(&desk, 1);
    desk.arrange_all(true);
    assert!(rect(&desk, 1).w < 1600.0 && rect(&desk, 1).h > 800.0);
    // Everywhere, also where nobody was yet
    desk.go_to(4);
    desk.open(3, (500.0, 300.0), None);
    assert!(rect(&desk, 3).h > 800.0);
    desk.arrange_all(false);
    desk.go_to(0);
    assert_eq!(rect(&desk, 1), free);
}

#[test]
fn a_program_can_shift_its_free_window_but_not_out_of_reach() {
    let mut desk = desk(1);
    let was = rect(&desk, 1);
    desk.shift(1, -20.0, 10.5);
    let now = rect(&desk, 1);
    assert_eq!((now.x, now.w), (was.x - 20.0, was.w));
    desk.shift(1, 9000.0, f64::NAN);
    assert_eq!(rect(&desk, 1), now);
    desk.shift(1, -9000.0, -9000.0);
    assert!(rect(&desk, 1).x >= 0.0 && rect(&desk, 1).y >= 0.0);
    desk.toggle_fill(1);
    let full = rect(&desk, 1);
    desk.shift(1, 50.0, 0.0);
    assert_eq!(rect(&desk, 1), full);
}

/// GTK says before every move that it wants no fullscreen. Whoever listens
/// to it here measures the grip on a window that has already gone.
#[test]
fn a_window_taken_from_a_side_stays_under_the_pointer() {
    for zone in [Zone::Left, Zone::Right, Zone::TopLeft, Zone::BottomRight] {
        let mut desk = desk(1);
        // It was dropped low, so its own place is far below
        drag(&mut desk, 1, (700.0, 260.0), (700.0, 700.0));
        desk.set_mode(1, Mode::Snapped(zone));
        assert!(!desk.has_mode(1, Mode::Fullscreen) && !desk.has_mode(1, Mode::Filled));
        let at = rect(&desk, 1);
        let from = (at.x + 100.0, at.y + 15.0);
        let mut held = desk.begin_move(1, from.0, from.1).unwrap();
        let to = (from.0 + 40.0, from.1 + 60.0);
        desk.move_to(&mut held, to.0, to.1);
        let now = rect(&desk, 1);
        assert_eq!((now.y, now.w), (to.1 - 15.0, 600.0), "{zone:?}");
        assert!(now.x <= to.0 && to.0 < now.right(), "{zone:?}");
    }
}
