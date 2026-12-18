//! Lightweight force-directed graph solver with automatic sleep (`0% CPU` once settled).

use super::FileKind;

/// One node in the Vault Local/Global Graph View.
#[derive(Clone, Debug)]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    pub kind: FileKind,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub degree: usize,
    pub pinned: bool,
}

/// Directed/undirected link between two node indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: usize,
    pub to: usize,
}

/// Force-directed graph layout state with kinetic energy auto-sleep.
#[derive(Clone, Debug, Default)]
pub struct ForceGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub active: bool,
    steps: u32,
}

const MAX_STEPS: u32 = 240;
const SLEEP_DISP: f32 = 0.14;

impl ForceGraph {
    pub fn new(mut nodes: Vec<GraphNode>, edges: Vec<GraphEdge>) -> Self {
        // Place nodes on a deterministic golden-angle spiral so initial layout never overlaps at (0,0).
        let n = nodes.len();
        let golden = 2.399_963_2_f32;
        for (i, node) in nodes.iter_mut().enumerate() {
            if n == 1 {
                node.x = 0.0;
                node.y = 0.0;
            } else {
                let r = 38.0 * (i as f32 + 1.0).sqrt();
                let a = i as f32 * golden;
                node.x = a.cos() * r;
                node.y = a.sin() * r;
            }
        }
        Self { nodes, edges, active: n > 1, steps: 0 }
    }

    /// Wakes the simulation (e.g., when a user starts dragging a node).
    pub fn wake(&mut self) {
        self.active = self.nodes.len() > 1;
        self.steps = 0;
    }

    /// Advances the layout by one tick. Returns `true` while still moving, `false` once asleep.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.active || self.nodes.len() <= 1 {
            self.active = false;
            return false;
        }
        let n = self.nodes.len();
        let mut fx = vec![0.0_f32; n];
        let mut fy = vec![0.0_f32; n];

        let repulsion = 4200.0_f32;
        let ideal_len = 110.0_f32;
        let spring_k = 0.06_f32;
        let gravity = 0.015_f32;

        // 1. Pairwise repulsion (capped cleanly for huge vaults).
        let pair_limit = n.min(350);
        for i in 0..pair_limit {
            for j in (i + 1)..pair_limit {
                let dx = self.nodes[i].x - self.nodes[j].x;
                let dy = self.nodes[i].y - self.nodes[j].y;
                let dist_sq = (dx * dx + dy * dy).max(16.0);
                let dist = dist_sq.sqrt();
                let f = repulsion / dist_sq;
                let ux = dx / dist;
                let uy = dy / dist;
                fx[i] += ux * f;
                fy[i] += uy * f;
                fx[j] -= ux * f;
                fy[j] -= uy * f;
            }
        }

        // 2. Spring attraction along edges.
        for e in &self.edges {
            if e.from >= n || e.to >= n || e.from == e.to {
                continue;
            }
            let dx = self.nodes[e.to].x - self.nodes[e.from].x;
            let dy = self.nodes[e.to].y - self.nodes[e.from].y;
            let dist = (dx * dx + dy * dy).sqrt().max(1.0);
            let f = (dist - ideal_len) * spring_k;
            let ux = dx / dist;
            let uy = dy / dist;
            fx[e.from] += ux * f;
            fy[e.from] += uy * f;
            fx[e.to] -= ux * f;
            fy[e.to] -= uy * f;
        }

        // 3. Gentle centering gravity + damped integration.
        let step_dt = dt.clamp(0.008, 0.04) * 60.0;
        let damping = 0.82_f32;
        let mut max_disp = 0.0_f32;
        for i in 0..n {
            if self.nodes[i].pinned {
                self.nodes[i].vx = 0.0;
                self.nodes[i].vy = 0.0;
                continue;
            }
            fx[i] -= self.nodes[i].x * gravity;
            fy[i] -= self.nodes[i].y * gravity;
            self.nodes[i].vx = (self.nodes[i].vx + fx[i] * step_dt * 0.12) * damping;
            self.nodes[i].vy = (self.nodes[i].vy + fy[i] * step_dt * 0.12) * damping;
            let dx = self.nodes[i].vx.clamp(-24.0, 24.0);
            let dy = self.nodes[i].vy.clamp(-24.0, 24.0);
            self.nodes[i].x += dx;
            self.nodes[i].y += dy;
            max_disp = max_disp.max(dx.hypot(dy));
        }

        self.steps += 1;
        if max_disp < SLEEP_DISP || self.steps >= MAX_STEPS {
            self.active = false;
        }
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_graph_converges_and_auto_sleeps() {
        let nodes: Vec<GraphNode> = (0..6)
            .map(|i| GraphNode {
                id: format!("n{i}.md"),
                label: format!("Note {i}"),
                kind: FileKind::Markdown,
                x: 0.0,
                y: 0.0,
                vx: 0.0,
                vy: 0.0,
                degree: 2,
                pinned: false,
            })
            .collect();
        let edges = vec![
            GraphEdge { from: 0, to: 1 },
            GraphEdge { from: 1, to: 2 },
            GraphEdge { from: 2, to: 3 },
            GraphEdge { from: 3, to: 4 },
            GraphEdge { from: 4, to: 5 },
            GraphEdge { from: 5, to: 0 },
        ];
        let mut g = ForceGraph::new(nodes, edges);
        assert!(g.active);
        let mut ticks = 0;
        while g.step(0.016) {
            ticks += 1;
            assert!(ticks <= MAX_STEPS);
        }
        assert!(!g.active);
        for node in &g.nodes {
            assert!(node.x.is_finite() && node.y.is_finite());
        }
    }
}
