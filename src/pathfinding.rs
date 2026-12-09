//! Paths on grids: the shortest way from one cell to another through the
//! cells that can be walked, by A*, four ways or eight (never cutting a
//! corner). Scripts find paths over a tilemap's cells or over cells the
//! physics' colliders block (`find_path`, see `scripting`).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// A straight step's cost; a diagonal one costs [`DIAGONAL`] (√2 times as
/// much, near enough).
const STRAIGHT: u32 = 10;
const DIAGONAL: u32 = 14;

/// How a path is looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathOptions {
    /// Eight ways, diagonals too: a diagonal step needs both cells beside it
    /// free, so paths don't cut corners. Otherwise four.
    pub diagonal: bool,
    /// The most cells looked at before giving up: a goal that can't be
    /// reached otherwise has the search look at every cell it can.
    pub max_cells: usize,
}

impl Default for PathOptions {
    fn default() -> Self {
        Self {
            diagonal: true,
            max_cells: 4096,
        }
    }
}

/// The shortest path of cells from `start` to `goal`, both included,
/// through the cells `free` says can be walked (asked once each, as the
/// search gets to them), or `None` when there's none among the first
/// `max_cells` cells looked at. The goal has to be free; the start needn't
/// be (whoever looks for a path may stand in a wall's edge).
pub fn find_path(
    start: (i32, i32),
    goal: (i32, i32),
    mut free: impl FnMut(i32, i32) -> bool,
    options: PathOptions,
) -> Option<Vec<(i32, i32)>> {
    if start == goal {
        return Some(vec![start]);
    }
    let mut known: HashMap<(i32, i32), bool> = HashMap::new();
    let mut is_free = |cell: (i32, i32)| *known.entry(cell).or_insert_with(|| free(cell.0, cell.1));
    if !is_free(goal) {
        return None;
    }
    let estimate = |cell: (i32, i32)| {
        let (dx, dy) = (cell.0.abs_diff(goal.0), cell.1.abs_diff(goal.1));
        if options.diagonal {
            STRAIGHT * dx.max(dy) + (DIAGONAL - STRAIGHT) * dx.min(dy)
        } else {
            STRAIGHT * (dx + dy)
        }
    };
    // Cells to look at, cheapest estimate first (the farthest along of
    // equal ones, which finds straight paths sooner)
    let mut open = BinaryHeap::new();
    let mut cost: HashMap<(i32, i32), u32> = HashMap::from([(start, 0)]);
    let mut came_from: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
    open.push((Reverse(estimate(start)), 0u32, start));
    let mut looked_at = 0;
    while let Some((_, spent, cell)) = open.pop() {
        if cell == goal {
            let mut path = vec![goal];
            let mut at = goal;
            while let Some(&before) = came_from.get(&at) {
                path.push(before);
                at = before;
            }
            path.reverse();
            return Some(path);
        }
        if spent > cost.get(&cell).copied().unwrap_or(u32::MAX) {
            // A cheaper way here was found after this one was queued
            continue;
        }
        looked_at += 1;
        if looked_at > options.max_cells {
            return None;
        }
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let diagonal = dx != 0 && dy != 0;
            if diagonal && !options.diagonal {
                continue;
            }
            let next = (cell.0.saturating_add(dx), cell.1.saturating_add(dy));
            if !is_free(next)
                || (diagonal && !(is_free((next.0, cell.1)) && is_free((cell.0, next.1))))
            {
                continue;
            }
            let step = if diagonal { DIAGONAL } else { STRAIGHT };
            let through = spent.saturating_add(step);
            if through < cost.get(&next).copied().unwrap_or(u32::MAX) {
                cost.insert(next, through);
                came_from.insert(next, cell);
                open.push((
                    Reverse(through.saturating_add(estimate(next))),
                    through,
                    next,
                ));
            }
        }
    }
    None
}

/// A path's ends and the cells where it turns: what's left of it without
/// the cells in the middle of straight runs.
pub fn path_corners(path: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut corners: Vec<(i32, i32)> = Vec::new();
    for (index, cell) in path.iter().enumerate() {
        let turns = match (index.checked_sub(1).map(|i| path[i]), path.get(index + 1)) {
            (Some(before), Some(after)) => {
                (cell.0 - before.0, cell.1 - before.1) != (after.0 - cell.0, after.1 - cell.1)
            }
            _ => true,
        };
        if turns {
            corners.push(*cell);
        }
    }
    corners
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid from rows of text: `#` is a wall.
    fn grid(rows: &[&str]) -> impl Fn(i32, i32) -> bool {
        let cells: Vec<Vec<bool>> = rows
            .iter()
            .map(|row| row.chars().map(|c| c != '#').collect())
            .collect();
        move |x, y| {
            usize::try_from(y)
                .ok()
                .and_then(|y| cells.get(y))
                .and_then(|row| usize::try_from(x).ok().and_then(|x| row.get(x)))
                .copied()
                .unwrap_or(false)
        }
    }

    #[test]
    fn test_paths_go_around_walls_without_cutting_corners() {
        let rooms = grid(&[
            "....#....", //
            "....#....",
            "....#....",
            ".........",
        ]);
        let four = PathOptions {
            diagonal: false,
            ..PathOptions::default()
        };
        let path = find_path((0, 0), (8, 0), &rooms, four).unwrap();
        assert_eq!(path.first(), Some(&(0, 0)));
        assert_eq!(path.last(), Some(&(8, 0)));
        assert_eq!(path.len(), 15, "down, along the bottom, up: {:?}", path);
        assert!(
            path.windows(2)
                .all(|pair| { (pair[0].0 - pair[1].0).abs() + (pair[0].1 - pair[1].1).abs() == 1 })
        );
        assert!(!path.contains(&(4, 0)) && !path.contains(&(4, 2)));

        // Diagonals shorten it, but never past the wall's end
        let eight = find_path((0, 0), (8, 0), &rooms, PathOptions::default()).unwrap();
        assert_eq!(eight.len(), 9, "{:?}", eight);
        assert!(
            eight.contains(&(4, 3)),
            "around the wall's end: {:?}",
            eight
        );
        assert!(
            !eight.windows(2).any(|pair| pair == [(3, 2), (4, 3)]),
            "cut the corner"
        );

        // Its corners: the ends and where it turns, straight runs between
        let corners = path_corners(&path);
        assert_eq!(
            (corners.first(), corners.last()),
            (Some(&(0, 0)), Some(&(8, 0)))
        );
        assert!(
            corners
                .windows(2)
                .all(|pair| pair[0].0 == pair[1].0 || pair[0].1 == pair[1].1),
            "{:?}",
            corners
        );
        assert_eq!(
            path_corners(&[(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (3, 3)]),
            [(0, 0), (2, 0), (2, 2), (3, 3)]
        );
        assert_eq!(path_corners(&[(1, 1)]), [(1, 1)]);
    }

    #[test]
    fn test_unreachable_goals_and_the_search_limit() {
        let walled = grid(&[
            "..#..", //
            "..#..", "..#..",
        ]);
        let options = PathOptions::default();
        assert_eq!(
            find_path((0, 0), (4, 0), &walled, options),
            None,
            "walled off"
        );
        assert_eq!(
            find_path((0, 0), (2, 0), &walled, options),
            None,
            "in a wall"
        );
        assert_eq!(
            find_path((1, 1), (1, 1), &walled, options),
            Some(vec![(1, 1)])
        );
        // An open field: far enough, the search gives up
        let open = |_: i32, _: i32| true;
        let limited = PathOptions {
            max_cells: 50,
            ..options
        };
        assert!(find_path((0, 0), (5, 5), open, limited).is_some());
        assert_eq!(find_path((0, 0), (500, 0), open, limited), None);
        // Each cell is asked about once
        let mut asked = HashMap::new();
        find_path(
            (0, 0),
            (10, 4),
            |x, y| {
                *asked.entry((x, y)).or_insert(0) += 1;
                true
            },
            options,
        )
        .unwrap();
        assert!(asked.values().all(|count| *count == 1));
    }
}
