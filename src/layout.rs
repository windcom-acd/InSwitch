//! Where the slave's monitors sit next to the master's, and how the pointer
//! moves between them.
//!
//! Both desktops live in one shared space measured in the master's desktop
//! pixels. The slave's monitors are placed in it by adding `offset` to their
//! own coordinates. The pointer crosses from one PC to the other wherever a
//! monitor of one PC touches a monitor of the other, just like moving between
//! two monitors of the same PC.

use crate::config::{Config, Edge, ScreenRect};

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Master monitors, in master desktop coordinates.
    pub master: Vec<ScreenRect>,
    /// Slave monitors, in slave desktop coordinates.
    pub slave: Vec<ScreenRect>,
    /// Added to a slave coordinate to get the master coordinate.
    pub offset: (i32, i32),
}

/// How far inside the other PC's screen the pointer lands after crossing.
/// Landing on the very edge pixel would let the smallest wobble send it
/// straight back, so control would flip between the PCs several times a
/// second.
pub const LANDING_INSET: i32 = 16;

/// Moves `point` `LANDING_INSET` pixels further in the direction of travel,
/// staying inside `screen`.
fn land_inside(screen: &ScreenRect, point: (i32, i32), direction: (i32, i32)) -> (i32, i32) {
    screen.clamp((
        point.0 + direction.0.signum() * LANDING_INSET,
        point.1 + direction.1.signum() * LANDING_INSET,
    ))
}

/// What an injected movement on the slave does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlaveStep {
    /// Move the slave's pointer here (slave coordinates).
    Move(i32, i32),
    /// The pointer left the slave and appears on the master here.
    Leave(i32, i32),
}

/// Bounding box of a set of monitors.
pub fn bounds(rects: &[ScreenRect]) -> Option<ScreenRect> {
    let first = rects.first()?;
    Some(rects.iter().fold(*first, |acc, r| ScreenRect {
        left: acc.left.min(r.left),
        top: acc.top.min(r.top),
        right: acc.right.max(r.right),
        bottom: acc.bottom.max(r.bottom),
        primary: false,
    }))
}

/// A stand-in for the other PC's desktop before it has reported its monitors.
pub fn placeholder_screen() -> Vec<ScreenRect> {
    vec![ScreenRect {
        primary: true,
        ..ScreenRect::new(0, 0, 1920, 1080)
    }]
}

/// Places the slave's desktop against `edge` of the master's desktop, centred
/// on `anchor` (one master monitor) when given, otherwise on the whole desktop.
pub fn auto_offset(
    master: &[ScreenRect],
    slave: &[ScreenRect],
    edge: Edge,
    anchor: Option<ScreenRect>,
) -> (i32, i32) {
    let fallback = placeholder_screen();
    let mb = bounds(master).unwrap_or(fallback[0]);
    let sb = bounds(slave).unwrap_or(fallback[0]);
    let a = anchor.unwrap_or(mb);
    let (acx, acy) = a.center();
    let (scx, scy) = sb.center();
    match edge {
        Edge::Right => (mb.right - sb.left, acy - scy),
        Edge::Left => (mb.left - sb.right, acy - scy),
        Edge::Bottom => (acx - scx, mb.bottom - sb.top),
        Edge::Top => (acx - scx, mb.top - sb.bottom),
    }
}

/// Which side of the master's desktop the slave's desktop is mostly on.
pub fn side_of(master: &[ScreenRect], slave: &[ScreenRect], offset: (i32, i32)) -> Edge {
    let fallback = placeholder_screen();
    let mb = bounds(master).unwrap_or(fallback[0]);
    let sb = bounds(slave).unwrap_or(fallback[0]).moved(offset);
    let (mx, my) = mb.center();
    let (sx, sy) = sb.center();
    let dx = (sx - mx) as f32 / mb.width().max(1) as f32;
    let dy = (sy - my) as f32 / mb.height().max(1) as f32;
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            Edge::Right
        } else {
            Edge::Left
        }
    } else if dy >= 0.0 {
        Edge::Bottom
    } else {
        Edge::Top
    }
}

/// The layout a master uses: its own monitors, the slave's last reported
/// monitors, and the saved or automatic placement.
pub fn for_master(cfg: &Config, master: Vec<ScreenRect>) -> Layout {
    let slave = if cfg.peer_screens.is_empty() {
        placeholder_screen()
    } else {
        cfg.peer_screens.clone()
    };
    let offset = match cfg.layout_offset {
        Some([x, y]) => (x, y),
        None => {
            let anchor =
                crate::monitors::find(&cfg.monitor).map(|(l, t, r, b)| ScreenRect::new(l, t, r, b));
            auto_offset(&master, &slave, cfg.edge, anchor)
        }
    };
    Layout {
        master,
        slave,
        offset,
    }
}

fn clamp_safe(v: i32, lo: i32, hi: i32) -> i32 {
    if lo > hi {
        (lo + hi) / 2
    } else {
        v.clamp(lo, hi)
    }
}

fn intersects(a: &ScreenRect, b: &ScreenRect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// True when any slave monitor (placed at `offset`) covers a master monitor.
pub fn overlaps(master: &[ScreenRect], slave: &[ScreenRect], offset: (i32, i32)) -> bool {
    slave
        .iter()
        .map(|s| s.moved(offset))
        .any(|s| master.iter().any(|m| intersects(m, &s)))
}

/// Stretches of master monitor edge, in master coordinates, where the
/// pointer crosses to a slave monitor: touching it or across a small gap.
pub fn shared_edges(
    master: &[ScreenRect],
    slave: &[ScreenRect],
    offset: (i32, i32),
) -> Vec<((i32, i32), (i32, i32))> {
    let mut edges = Vec::new();
    for s in slave.iter().map(|s| s.moved(offset)) {
        for m in master {
            let across = m.width() / 4;
            let (lo, hi) = overlap((m.top, m.bottom), (s.top, s.bottom));
            if hi > lo {
                if (0..=across).contains(&(s.left - m.right)) {
                    edges.push(((m.right, lo), (m.right, hi)));
                }
                if (0..=across).contains(&(m.left - s.right)) {
                    edges.push(((m.left, lo), (m.left, hi)));
                }
            }
            let across = m.height() / 4;
            let (lo, hi) = overlap((m.left, m.right), (s.left, s.right));
            if hi > lo {
                if (0..=across).contains(&(s.top - m.bottom)) {
                    edges.push(((lo, m.bottom), (hi, m.bottom)));
                }
                if (0..=across).contains(&(m.top - s.bottom)) {
                    edges.push(((lo, m.top), (hi, m.top)));
                }
            }
        }
    }
    edges
}

/// The placement nearest to `offset` where the slave's monitors touch the
/// master's without covering them, so the pointer can always cross. Edges
/// within `magnet` pixels of lining up with a master monitor are lined up.
pub fn snap(
    master: &[ScreenRect],
    slave: &[ScreenRect],
    offset: (i32, i32),
    magnet: i32,
) -> (i32, i32) {
    if master.is_empty() || slave.is_empty() {
        return offset;
    }
    let distance = |c: (i32, i32)| {
        let dx = (c.0 - offset.0) as i64;
        let dy = (c.1 - offset.1) as i64;
        dx * dx + dy * dy
    };
    let mut best: Option<(i32, i32)> = None;
    for m in master {
        for s in slave {
            let min_v = (m.height().min(s.height()) / 4).clamp(1, 100);
            let min_h = (m.width().min(s.width()) / 4).clamp(1, 100);
            let oy = clamp_safe(offset.1, m.top - s.bottom + min_v, m.bottom - s.top - min_v);
            let ox = clamp_safe(offset.0, m.left - s.right + min_h, m.right - s.left - min_h);
            for c in [
                (m.right - s.left, oy),
                (m.left - s.right, oy),
                (ox, m.bottom - s.top),
                (ox, m.top - s.bottom),
            ] {
                if overlaps(master, slave, c) {
                    continue;
                }
                if best.map(|b| distance(c) < distance(b)).unwrap_or(true) {
                    best = Some(c);
                }
            }
        }
    }
    let Some(mut best) = best else {
        return offset;
    };

    // Line up edges or centres that are almost aligned.
    for axis in 0..2 {
        let mut nearest: Option<i32> = None;
        for m in master {
            for s in slave {
                let targets = if axis == 0 {
                    [
                        m.left - s.left,
                        m.right - s.right,
                        m.center().0 - s.center().0,
                    ]
                } else {
                    [
                        m.top - s.top,
                        m.bottom - s.bottom,
                        m.center().1 - s.center().1,
                    ]
                };
                let current = if axis == 0 { best.0 } else { best.1 };
                for t in targets {
                    if (t - current).abs() <= magnet
                        && nearest
                            .map(|n| (t - current).abs() < (n - current).abs())
                            .unwrap_or(true)
                    {
                        nearest = Some(t);
                    }
                }
            }
        }
        if let Some(t) = nearest {
            let candidate = if axis == 0 { (t, best.1) } else { (best.0, t) };
            if !overlaps(master, slave, candidate)
                && !shared_edges(master, slave, candidate).is_empty()
            {
                best = candidate;
            }
        }
    }
    best
}

/// Length of the stretch where two ranges overlap, as (start, end).
fn overlap(a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    (a.0.max(b.0), a.1.min(b.1))
}

/// Largest gap the pointer jumps when leaving `from` through one of its edges:
/// a quarter of the monitor's size across that edge. Monitors whose edges
/// are not perfectly level (different sizes, scaling) leave such gaps.
fn gap_tolerance(from: &ScreenRect, direction: (i32, i32)) -> i32 {
    if direction.0 != 0 {
        from.width() / 4
    } else {
        from.height() / 4
    }
}

/// Follows a straight line from `origin` (the first pixel past an edge) in
/// `direction` for up to `tolerance` pixels. Returns the first `targets`
/// rectangle it meets and the first pixel of it on the line, unless one of
/// `blockers` comes first.
fn cast(
    targets: &[ScreenRect],
    blockers: &[ScreenRect],
    origin: (i32, i32),
    direction: (i32, i32),
    tolerance: i32,
) -> Option<(ScreenRect, (i32, i32))> {
    // Distance along the line to `r` and where the line enters it.
    let reach = |r: &ScreenRect| -> Option<(i32, (i32, i32))> {
        let (x, y) = origin;
        match direction {
            (1, 0) if r.top <= y && y < r.bottom && r.right > x => {
                let ex = x.max(r.left);
                Some((ex - x, (ex, y)))
            }
            (-1, 0) if r.top <= y && y < r.bottom && r.left <= x => {
                let ex = x.min(r.right - 1);
                Some((x - ex, (ex, y)))
            }
            (0, 1) if r.left <= x && x < r.right && r.bottom > y => {
                let ey = y.max(r.top);
                Some((ey - y, (x, ey)))
            }
            (0, -1) if r.left <= x && x < r.right && r.top <= y => {
                let ey = y.min(r.bottom - 1);
                Some((y - ey, (x, ey)))
            }
            _ => None,
        }
    };
    let (rect, (distance, entry)) = targets
        .iter()
        .filter_map(|r| reach(r).map(|hit| (*r, hit)))
        .filter(|(_, (d, _))| *d <= tolerance)
        .min_by_key(|(_, (d, _))| *d)?;
    let blocked = blockers
        .iter()
        .filter_map(|b| reach(b))
        .any(|(d, _)| d <= distance);
    if blocked {
        None
    } else {
        Some((rect, entry))
    }
}

impl Layout {
    fn slave_in_master_space(&self) -> Vec<ScreenRect> {
        self.slave.iter().map(|s| s.moved(self.offset)).collect()
    }

    /// The master's pointer at `cur` is about to move to `new`. Returns the
    /// slave point where it enters, when the move pushes out of the master's
    /// desktop towards a slave monitor (directly touching or across a small
    /// gap). `corner` pixels at each end of the shared stretch of edge never
    /// switch.
    pub fn master_exit(&self, cur: (i32, i32), new: (i32, i32), corner: i32) -> Option<(i32, i32)> {
        let m = self.master.iter().find(|m| m.contains(cur))?;
        let y = new.1.clamp(m.top, m.bottom - 1);
        let x = new.0.clamp(m.left, m.right - 1);
        let mut probes = Vec::with_capacity(2);
        if new.0 >= m.right - 1 && (new.0 > cur.0 || new.0 >= m.right) {
            probes.push(((m.right, y), (1, 0)));
        }
        if new.0 <= m.left && (new.0 < cur.0 || new.0 < m.left) {
            probes.push(((m.left - 1, y), (-1, 0)));
        }
        if new.1 >= m.bottom - 1 && (new.1 > cur.1 || new.1 >= m.bottom) {
            probes.push(((x, m.bottom), (0, 1)));
        }
        if new.1 <= m.top && (new.1 < cur.1 || new.1 < m.top) {
            probes.push(((x, m.top - 1), (0, -1)));
        }
        let slaves = self.slave_in_master_space();
        for (probe, direction) in probes {
            if self.master.iter().any(|r| r.contains(probe)) {
                // Another master monitor: Windows moves the pointer there.
                continue;
            }
            let Some((s, entry)) = cast(
                &slaves,
                &self.master,
                probe,
                direction,
                gap_tolerance(m, direction),
            ) else {
                continue;
            };
            let (lo, hi, along) = if direction.0 != 0 {
                let (lo, hi) = overlap((m.top, m.bottom), (s.top, s.bottom));
                (lo, hi, probe.1)
            } else {
                let (lo, hi) = overlap((m.left, m.right), (s.left, s.right));
                (lo, hi, probe.0)
            };
            let corner = corner.min((hi - lo) / 4).max(0);
            if along < lo + corner || along >= hi - corner {
                continue;
            }
            let landing = land_inside(&s, entry, direction);
            return Some((landing.0 - self.offset.0, landing.1 - self.offset.1));
        }
        None
    }

    /// The slave's pointer at `cur` is moved by `delta`. Decides whether it
    /// stays on the slave (and where) or crosses back to the master.
    pub fn slave_step(&self, cur: (i32, i32), delta: (i32, i32)) -> SlaveStep {
        let target = (cur.0 + delta.0, cur.1 + delta.1);
        if self.slave.iter().any(|s| s.contains(target)) {
            return SlaveStep::Move(target.0, target.1);
        }
        let Some(s) = self
            .slave
            .iter()
            .find(|s| s.contains(cur))
            .or_else(|| self.slave.first())
        else {
            return SlaveStep::Move(target.0, target.1);
        };
        let y = target.1.clamp(s.top, s.bottom - 1);
        let x = target.0.clamp(s.left, s.right - 1);
        let mut probes = Vec::with_capacity(2);
        if target.0 >= s.right {
            probes.push(((s.right, y), (1, 0)));
        }
        if target.0 < s.left {
            probes.push(((s.left - 1, y), (-1, 0)));
        }
        if target.1 >= s.bottom {
            probes.push(((x, s.bottom), (0, 1)));
        }
        if target.1 < s.top {
            probes.push(((x, s.top - 1), (0, -1)));
        }
        let slaves = self.slave_in_master_space();
        for (probe, direction) in probes {
            if self.slave.iter().any(|r| r.contains(probe)) {
                continue;
            }
            let origin = (probe.0 + self.offset.0, probe.1 + self.offset.1);
            if let Some((m, entry)) = cast(
                &self.master,
                &slaves,
                origin,
                direction,
                gap_tolerance(s, direction),
            ) {
                let (mx, my) = land_inside(&m, entry, direction);
                return SlaveStep::Leave(mx, my);
            }
        }
        let (cx, cy) = s.clamp(target);
        SlaveStep::Move(cx, cy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> ScreenRect {
        ScreenRect::new(l, t, rr, b)
    }

    fn side_by_side() -> Layout {
        let master = vec![r(0, 0, 1920, 1080)];
        let slave = vec![r(0, 0, 1920, 1080)];
        let offset = auto_offset(&master, &slave, Edge::Right, None);
        Layout {
            master,
            slave,
            offset,
        }
    }

    #[test]
    fn auto_offset_places_slave_on_each_side() {
        let m = [r(0, 0, 1920, 1080)];
        let s = [r(0, 0, 1280, 720)];
        assert_eq!(auto_offset(&m, &s, Edge::Right, None), (1920, 180));
        assert_eq!(auto_offset(&m, &s, Edge::Left, None), (-1280, 180));
        assert_eq!(auto_offset(&m, &s, Edge::Bottom, None), (320, 1080));
        assert_eq!(auto_offset(&m, &s, Edge::Top, None), (320, -720));
    }

    #[test]
    fn auto_offset_uses_the_outer_edge_of_all_monitors() {
        let m = [r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)];
        let s = [r(0, 0, 1920, 1080)];
        let anchor = Some(m[0]);
        // Right of the whole desktop, even when anchored on the left monitor.
        assert_eq!(auto_offset(&m, &s, Edge::Right, anchor).0, 3840);
        assert_eq!(auto_offset(&m, &s, Edge::Top, anchor), (0, -1080));
    }

    #[test]
    fn crossing_right_enters_on_the_slave_left_edge() {
        let l = side_by_side();
        assert_eq!(l.master_exit((1900, 500), (1925, 500), 0), Some((16, 500)));
        // Already at the last pixel and pushing further.
        assert_eq!(l.master_exit((1919, 500), (1922, 500), 0), Some((16, 500)));
        // Moving inside the screen or away from the slave never crosses.
        assert_eq!(l.master_exit((1000, 500), (1010, 500), 0), None);
        assert_eq!(l.master_exit((5, 500), (-3, 500), 0), None);
    }

    #[test]
    fn crossing_between_master_monitors_stays_local() {
        let l = Layout {
            master: vec![r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)],
            slave: vec![r(0, 0, 1920, 1080)],
            offset: (3840, 0),
        };
        assert_eq!(l.master_exit((1910, 500), (1930, 500), 0), None);
        assert_eq!(l.master_exit((3830, 500), (3850, 500), 0), Some((16, 500)));
    }

    #[test]
    fn slave_can_sit_against_any_monitor() {
        // Slave above the right-hand master monitor only.
        let l = Layout {
            master: vec![r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)],
            slave: vec![r(0, 0, 1920, 1080)],
            offset: (1920, -1080),
        };
        assert_eq!(l.master_exit((500, 3), (500, -4), 0), None);
        assert_eq!(l.master_exit((2500, 3), (2500, -4), 0), Some((580, 1063)));
        assert_eq!(
            l.slave_step((580, 1070), (0, 20)),
            SlaveStep::Leave(2500, 16)
        );
    }

    #[test]
    fn partial_overlap_only_switches_where_screens_touch() {
        let l = Layout {
            master: vec![r(0, 0, 1920, 1080)],
            slave: vec![r(0, 0, 1920, 1080)],
            offset: (1920, 600),
        };
        assert_eq!(l.master_exit((1919, 300), (1925, 300), 0), None);
        assert_eq!(l.master_exit((1919, 700), (1925, 700), 0), Some((16, 100)));
    }

    #[test]
    fn corner_dead_zone_blocks_the_ends_of_the_shared_edge() {
        let l = side_by_side();
        assert_eq!(l.master_exit((1919, 10), (1925, 10), 50), None);
        assert_eq!(l.master_exit((1919, 1070), (1925, 1070), 50), None);
        assert!(l.master_exit((1919, 540), (1925, 540), 50).is_some());
    }

    #[test]
    fn slave_returns_through_the_facing_edge_only() {
        let l = side_by_side();
        assert_eq!(
            l.slave_step((5, 400), (-10, 0)),
            SlaveStep::Leave(1903, 400)
        );
        assert_eq!(
            l.slave_step((1915, 400), (10, 0)),
            SlaveStep::Move(1919, 400)
        );
        assert_eq!(l.slave_step((500, 5), (0, -10)), SlaveStep::Move(500, 0));
        assert_eq!(l.slave_step((500, 500), (7, -3)), SlaveStep::Move(507, 497));
    }

    #[test]
    fn slave_moves_between_its_own_monitors() {
        let l = Layout {
            master: vec![r(0, 0, 1920, 1080)],
            slave: vec![r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)],
            offset: (1920, 0),
        };
        assert_eq!(
            l.slave_step((1915, 500), (10, 0)),
            SlaveStep::Move(1925, 500)
        );
        assert_eq!(
            l.slave_step((3835, 500), (10, 0)),
            SlaveStep::Move(3839, 500)
        );
    }

    #[test]
    fn snap_pulls_a_loose_desktop_against_the_master() {
        let m = [r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)];
        let s = [r(0, 0, 1920, 1080)];
        // Dropped with a gap to the right: pulled in to touch.
        assert_eq!(snap(&m, &s, (3900, 10), 0), (3840, 10));
        // Dropped on top of a master monitor: pushed out to the nearest side.
        let placed = snap(&m, &s, (2500, -900), 0);
        assert_eq!(placed, (2500, -1080));
        assert!(!overlaps(&m, &s, placed));
        // Nearly aligned edges line up.
        assert_eq!(snap(&m, &s, (3900, 25), 40), (3840, 0));
        // Far below and beside: still ends up touching.
        let placed = snap(&m, &s, (5000, 3000), 0);
        assert!(!shared_edges(&m, &s, placed).is_empty());
    }

    #[test]
    fn shared_edges_follow_the_touching_stretch() {
        let m = [r(0, 0, 1920, 1080)];
        let s = [r(0, 0, 1920, 1080)];
        assert_eq!(
            shared_edges(&m, &s, (1920, 600)),
            vec![((1920, 600), (1920, 1080))]
        );
        assert!(shared_edges(&m, &s, (2600, 0)).is_empty());
        // A small gap still counts.
        assert_eq!(shared_edges(&m, &s, (2000, 0)).len(), 1);
    }

    #[test]
    fn a_small_wobble_after_crossing_does_not_cross_back() {
        let l = side_by_side();
        let (x, y) = l.master_exit((1919, 500), (1921, 500), 0).unwrap();
        // Two pixels back towards the master stays on the slave.
        assert_eq!(l.slave_step((x, y), (-2, 0)), SlaveStep::Move(x - 2, y));
        // And after returning, a small push does not switch again.
        let SlaveStep::Leave(mx, my) = l.slave_step((1, 500), (-3, 0)) else {
            panic!("expected to leave");
        };
        assert_eq!(l.master_exit((mx, my), (mx + 2, my), 0), None);
    }

    #[test]
    fn small_gaps_between_uneven_monitors_are_jumped() {
        // The master's right monitor sits 123 px higher than its main one;
        // the slave is snapped against the right monitor, leaving a 127 px
        // gap above the main monitor.
        let l = Layout {
            master: vec![r(0, 0, 1920, 1080), r(1920, -123, 3920, 1077)],
            slave: vec![r(0, 0, 1920, 1080), r(1920, 4, 3840, 1084)],
            offset: (80, -1207),
        };
        // Up from the main monitor crosses the gap.
        let (x, y) = l.master_exit((500, 0), (500, -3), 0).unwrap();
        assert_eq!((x, y), (420, 1063));
        // Down from the slave lands back on the main monitor.
        assert_eq!(l.slave_step((420, 1079), (0, 5)), SlaveStep::Leave(500, 16));
        // Up from the right monitor still works.
        assert!(l.master_exit((3000, -123), (3000, -126), 0).is_some());
    }

    #[test]
    fn large_gaps_are_not_jumped() {
        let l = Layout {
            master: vec![r(0, 0, 1920, 1080)],
            slave: vec![r(0, 0, 1920, 1080)],
            offset: (0, -1500),
        };
        assert_eq!(l.master_exit((500, 0), (500, -3), 0), None);
    }

    #[test]
    fn side_is_derived_from_the_offset() {
        let m = [r(0, 0, 1920, 1080)];
        let s = [r(0, 0, 1920, 1080)];
        assert_eq!(side_of(&m, &s, (1920, 0)), Edge::Right);
        assert_eq!(side_of(&m, &s, (-1920, 100)), Edge::Left);
        assert_eq!(side_of(&m, &s, (200, -1080)), Edge::Top);
        assert_eq!(side_of(&m, &s, (0, 1080)), Edge::Bottom);
    }
}
