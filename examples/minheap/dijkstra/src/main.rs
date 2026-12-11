// rawr
//! Dijkstra's algorithm on a weighted grid, one relaxation per tick, so
//! stopping it mid-search loses the search.

use heaps::MinHeap;
use std::{thread, time::Duration};

const SIDE: usize = 12;

struct Graph {
    edges: Vec<Vec<(usize, u64)>>,
}

impl Graph {
    /// A `SIDE` x `SIDE` grid whose edge weights vary with position.
    fn grid() -> Self {
        let mut edges = vec![Vec::new(); SIDE * SIDE];
        for y in 0..SIDE {
            for x in 0..SIDE {
                let v = y * SIDE + x;
                let mut link = |u: usize| {
                    let w = 1 + ((v * 7 + u * 13) % 9) as u64;
                    edges[v].push((u, w));
                };
                if x + 1 < SIDE {
                    link(v + 1);
                }
                if y + 1 < SIDE {
                    link(v + SIDE);
                }
                if x > 0 {
                    link(v - 1);
                }
                if y > 0 {
                    link(v - SIDE);
                }
            }
        }
        Graph { edges }
    }
}

struct Search {
    dist: Vec<u64>,
    frontier: MinHeap<(u64, usize)>,
    settled: usize,
    pops: usize,
}

impl Search {
    fn new(start: usize) -> Self {
        let mut dist = vec![u64::MAX; SIDE * SIDE];
        dist[start] = 0;
        let mut frontier = MinHeap::new();
        frontier.push((0, start));
        Search {
            dist,
            frontier,
            settled: 0,
            pops: 0,
        }
    }
}

/// One step: settle the nearest vertex and relax its edges.
fn step(s: &mut Search, graph: &Graph) {
    let Some((d, v)) = s.frontier.pop() else {
        return;
    };
    s.pops += 1;
    if d > s.dist[v] {
        return; // a stale entry
    }
    s.settled += 1;
    for &(u, w) in &graph.edges[v] {
        if d + w < s.dist[u] {
            s.dist[u] = d + w;
            s.frontier.push((d + w, u)); // leaves a stale entry behind
        }
    }
}

fn main() {
    let graph = Graph::grid();
    let mut search = Search::new(0);
    loop {
        step(&mut search, &graph);
        let far = SIDE * SIDE - 1;
        let reached = if search.dist[far] == u64::MAX {
            "-".to_owned()
        } else {
            search.dist[far].to_string()
        };
        println!(
            "settled {:3}/{}  pops {:3}  frontier {:3}  to corner {reached}",
            search.settled,
            SIDE * SIDE,
            search.pops,
            search.frontier.len(),
        );
        thread::sleep(Duration::from_millis(250));
    }
}
