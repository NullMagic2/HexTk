//! Module: hex_toolkit.layout_snapshot
//! Purpose: Flat arena Send+Sync layout snapshot and parallel subtree measure/allocate solver.
//! Created: 2026-12-25
//! Architecture: Decouples container measurement and allocation from Rc<RefCell<Widget>> by
//! snapshotting independent subtrees into contiguous Vec<LayoutNode> arenas. Runs bottom-up
//! measure and top-down allocate across independent subtrees in parallel on the CPU pool with
//! bit-identical output to sequential traversal.

#![deny(unsafe_code)]

use crate::observable::WidgetId;
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetLayoutProperties,
};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

const PARALLEL_SUBTREE_THRESHOLD: usize = 32;

/// Dense arena index identifying one node inside a LayoutSnapshot.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct LayoutNodeId(pub usize);

/// Logical rectangle computed by the flat arena layout solver.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LayoutRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl LayoutRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Grid cell placement metadata for children of a LayoutKind::Grid container.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridCell {
    pub column: u32,
    pub row: u32,
    pub column_span: u32,
    pub row_span: u32,
}

impl Default for GridCell {
    fn default() -> Self {
        Self {
            column: 0,
            row: 0,
            column_span: 1,
            row_span: 1,
        }
    }
}

impl GridCell {
    pub const fn new(column: u32, row: u32, column_span: u32, row_span: u32) -> Self {
        Self {
            column,
            row,
            column_span: if column_span == 0 { 1 } else { column_span },
            row_span: if row_span == 0 { 1 } else { row_span },
        }
    }
}

/// Supported container and leaf layout algorithms in the immutable arena snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutKind {
    Leaf {
        min_size: [i32; 2],
        nat_size: [i32; 2],
    },
    Box {
        axis: WidgetLayoutAxis,
        spacing: i32,
        homogeneous: bool,
    },
    Grid {
        row_spacing: i32,
        column_spacing: i32,
        row_homogeneous: bool,
        column_homogeneous: bool,
    },
    FlowBox {
        columns: u32,
        row_spacing: i32,
        column_spacing: i32,
        homogeneous: bool,
    },
    Paned {
        axis: WidgetLayoutAxis,
        handle_size: i32,
        position: Option<i32>,
    },
}

/// Immutable, Send+Sync node descriptor inside a flat LayoutSnapshot arena.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LayoutNode {
    pub widget_id: Option<WidgetId>,
    pub kind: LayoutKind,
    pub props: WidgetLayoutProperties,
    pub direction: WidgetLayoutDirection,
    pub visible: bool,
    pub padding: [i32; 4],
    pub grid_cell: GridCell,
    pub children: Range<usize>,
}

/// Measured minimum/natural bounds and resolved expansion flags for one LayoutNode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayoutMeasurement {
    pub width: WidgetAxisSize,
    pub height: WidgetAxisSize,
    pub hexpand: bool,
    pub vexpand: bool,
}

impl Default for LayoutMeasurement {
    fn default() -> Self {
        Self {
            width: WidgetAxisSize {
                minimum: 0,
                natural: 0,
            },
            height: WidgetAxisSize {
                minimum: 0,
                natural: 0,
            },
            hexpand: false,
            vexpand: false,
        }
    }
}

/// Complete output of a sequential or parallel layout pass ready for O(n) UI commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LayoutResult {
    pub measurements: Vec<LayoutMeasurement>,
    pub allocations: Vec<LayoutRect>,
}

impl LayoutResult {
    pub fn measurement(&self, id: LayoutNodeId) -> LayoutMeasurement {
        self.measurements[id.0]
    }

    pub fn allocation(&self, id: LayoutNodeId) -> LayoutRect {
        self.allocations[id.0]
    }
}

/// Flat arena snapshot of a widget subtree decoupled from Rc<RefCell<Widget>>.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LayoutSnapshot {
    nodes: Vec<LayoutNode>,
    child_indices: Vec<LayoutNodeId>,
    root: LayoutNodeId,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<LayoutNodeId>();
    assert_send_sync::<LayoutRect>();
    assert_send_sync::<LayoutNode>();
    assert_send_sync::<LayoutMeasurement>();
    assert_send_sync::<LayoutResult>();
    assert_send_sync::<LayoutSnapshot>();
};

impl LayoutSnapshot {
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub const fn root(&self) -> LayoutNodeId {
        self.root
    }

    pub fn node(&self, id: LayoutNodeId) -> &LayoutNode {
        &self.nodes[id.0]
    }

    pub fn children(&self, id: LayoutNodeId) -> &[LayoutNodeId] {
        let range = self.nodes[id.0].children.clone();
        &self.child_indices[range]
    }

    /// Iterates computed allocations paired with their originating WidgetId for linear commit.
    pub fn widget_allocations<'a>(
        &'a self,
        result: &'a LayoutResult,
    ) -> impl Iterator<Item = (WidgetId, LayoutRect)> + 'a {
        self.nodes
            .iter()
            .zip(result.allocations.iter())
            .filter_map(|(node, &rect)| node.widget_id.map(|id| (id, rect)))
    }

    /// Solves measure and allocate sequentially on the calling thread.
    pub fn solve_sequential(&self, viewport: LayoutRect) -> LayoutResult {
        let mut measurements = vec![LayoutMeasurement::default(); self.nodes.len()];
        let mut allocations = vec![LayoutRect::default(); self.nodes.len()];
        if !self.nodes.is_empty() {
            measure_subtree(self, self.root, &mut measurements);
            allocate_subtree(self, self.root, viewport, &measurements, &mut allocations);
        }
        LayoutResult {
            measurements,
            allocations,
        }
    }

    /// Solves independent top-level subtrees in parallel on the CPU pool with identical output.
    pub fn solve_parallel(&self, viewport: LayoutRect) -> LayoutResult {
        if self.nodes.is_empty() {
            return LayoutResult {
                measurements: Vec::new(),
                allocations: Vec::new(),
            };
        }
        let root_children = self.children(self.root);
        let workers = crate::concurrency::cpu_pool_workers();
        if root_children.len() < PARALLEL_SUBTREE_THRESHOLD || workers <= 1 {
            return self.solve_sequential(viewport);
        }

        let snapshot = Arc::new(self.clone());
        let chunk_count = workers.min(root_children.len());
        let chunk_size = root_children.len().div_ceil(chunk_count);

        // Phase 1: Parallel bottom-up measurement of disjoint root child subtrees.
        let measured_chunks: Arc<Mutex<Vec<Vec<(usize, LayoutMeasurement)>>>> =
            Arc::new(Mutex::new((0..chunk_count).map(|_| Vec::new()).collect()));
        let mut measure_jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::with_capacity(chunk_count);
        for (chunk_idx, slice) in root_children.chunks(chunk_size).enumerate() {
            let children: Vec<LayoutNodeId> = slice.to_vec();
            let snapshot = snapshot.clone();
            let measured_chunks = measured_chunks.clone();
            measure_jobs.push(Box::new(move || {
                let mut local = Vec::new();
                for child_id in children {
                    measure_subtree_sparse(&snapshot, child_id, &mut local);
                }
                measured_chunks
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)[chunk_idx] = local;
            }));
        }
        let _ = crate::concurrency::run_cpu_parallel(measure_jobs);

        let mut measurements = vec![LayoutMeasurement::default(); self.nodes.len()];
        {
            let chunks = measured_chunks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for chunk in chunks.iter() {
                for &(idx, value) in chunk {
                    measurements[idx] = value;
                }
            }
        }
        // Compute root measurement from already-measured direct children.
        measurements[self.root.0] = measure_node_from_children(self, self.root, &measurements);

        // Phase 2: Compute root-to-child allocations, then allocate subtrees in parallel.
        let mut allocations = vec![LayoutRect::default(); self.nodes.len()];
        let child_rects = compute_children_allocations(
            self,
            self.root,
            viewport,
            &measurements,
            &mut allocations[self.root.0],
        );

        let shared_measurements = Arc::new(measurements);
        let alloc_chunks: Arc<Mutex<Vec<Vec<(usize, LayoutRect)>>>> =
            Arc::new(Mutex::new((0..chunk_count).map(|_| Vec::new()).collect()));
        let mut alloc_jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::with_capacity(chunk_count);
        for (chunk_idx, slice) in child_rects.chunks(chunk_size).enumerate() {
            let pairs: Vec<(LayoutNodeId, LayoutRect)> = slice.to_vec();
            let snapshot = snapshot.clone();
            let shared_measurements = shared_measurements.clone();
            let alloc_chunks = alloc_chunks.clone();
            alloc_jobs.push(Box::new(move || {
                let mut local = Vec::new();
                for (child_id, rect) in pairs {
                    allocate_subtree_sparse(&snapshot, child_id, rect, &shared_measurements, &mut local);
                }
                alloc_chunks
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)[chunk_idx] = local;
            }));
        }
        let _ = crate::concurrency::run_cpu_parallel(alloc_jobs);

        {
            let chunks = alloc_chunks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for chunk in chunks.iter() {
                for &(idx, rect) in chunk {
                    allocations[idx] = rect;
                }
            }
        }

        let measurements = Arc::try_unwrap(shared_measurements).unwrap_or_else(|arc| (*arc).clone());
        LayoutResult {
            measurements,
            allocations,
        }
    }
}

/// Builder constructing a contiguous flat arena LayoutSnapshot.
#[derive(Default)]
pub struct LayoutSnapshotBuilder {
    nodes: Vec<LayoutNode>,
    pending_children: Vec<Vec<LayoutNodeId>>,
}

impl LayoutSnapshotBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(
        &mut self,
        kind: LayoutKind,
        props: WidgetLayoutProperties,
        widget_id: Option<WidgetId>,
    ) -> LayoutNodeId {
        let id = LayoutNodeId(self.nodes.len());
        self.nodes.push(LayoutNode {
            widget_id,
            kind,
            props,
            direction: WidgetLayoutDirection::LeftToRight,
            visible: true,
            padding: [0, 0, 0, 0],
            grid_cell: GridCell::default(),
            children: 0..0,
        });
        self.pending_children.push(Vec::new());
        id
    }

    pub fn add_leaf(&mut self, min_size: [i32; 2], nat_size: [i32; 2]) -> LayoutNodeId {
        self.add_node(
            LayoutKind::Leaf { min_size, nat_size },
            WidgetLayoutProperties::default(),
            None,
        )
    }

    pub fn add_box(
        &mut self,
        axis: WidgetLayoutAxis,
        spacing: i32,
        homogeneous: bool,
    ) -> LayoutNodeId {
        self.add_node(
            LayoutKind::Box {
                axis,
                spacing,
                homogeneous,
            },
            WidgetLayoutProperties::default(),
            None,
        )
    }

    pub fn add_grid(
        &mut self,
        row_spacing: i32,
        column_spacing: i32,
        row_homogeneous: bool,
        column_homogeneous: bool,
    ) -> LayoutNodeId {
        self.add_node(
            LayoutKind::Grid {
                row_spacing,
                column_spacing,
                row_homogeneous,
                column_homogeneous,
            },
            WidgetLayoutProperties::default(),
            None,
        )
    }

    pub fn add_flow_box(
        &mut self,
        columns: u32,
        row_spacing: i32,
        column_spacing: i32,
        homogeneous: bool,
    ) -> LayoutNodeId {
        self.add_node(
            LayoutKind::FlowBox {
                columns: columns.max(1),
                row_spacing,
                column_spacing,
                homogeneous,
            },
            WidgetLayoutProperties::default(),
            None,
        )
    }

    pub fn add_paned(
        &mut self,
        axis: WidgetLayoutAxis,
        handle_size: i32,
        position: Option<i32>,
    ) -> LayoutNodeId {
        self.add_node(
            LayoutKind::Paned {
                axis,
                handle_size: handle_size.max(0),
                position,
            },
            WidgetLayoutProperties::default(),
            None,
        )
    }

    pub fn set_props(&mut self, id: LayoutNodeId, props: WidgetLayoutProperties) {
        self.nodes[id.0].props = props;
    }

    pub fn set_widget_id(&mut self, id: LayoutNodeId, widget_id: WidgetId) {
        self.nodes[id.0].widget_id = Some(widget_id);
    }

    pub fn set_padding(&mut self, id: LayoutNodeId, padding: [i32; 4]) {
        self.nodes[id.0].padding = padding;
    }

    pub fn set_visible(&mut self, id: LayoutNodeId, visible: bool) {
        self.nodes[id.0].visible = visible;
    }

    pub fn set_direction(&mut self, id: LayoutNodeId, direction: WidgetLayoutDirection) {
        self.nodes[id.0].direction = direction;
    }

    pub fn set_grid_cell(&mut self, id: LayoutNodeId, cell: GridCell) {
        self.nodes[id.0].grid_cell = cell;
    }

    pub fn push_child(&mut self, parent: LayoutNodeId, child: LayoutNodeId) {
        self.pending_children[parent.0].push(child);
    }

    pub fn set_children(&mut self, parent: LayoutNodeId, children: Vec<LayoutNodeId>) {
        self.pending_children[parent.0] = children;
    }

    pub fn build(mut self, root: LayoutNodeId) -> LayoutSnapshot {
        let mut child_indices = Vec::new();
        for (idx, children) in self.pending_children.into_iter().enumerate() {
            let start = child_indices.len();
            child_indices.extend(children);
            self.nodes[idx].children = start..child_indices.len();
        }
        LayoutSnapshot {
            nodes: self.nodes,
            child_indices,
            root,
        }
    }
}

fn measure_subtree(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    measurements: &mut [LayoutMeasurement],
) {
    let node = snapshot.node(id);
    if !node.visible {
        measurements[id.0] = LayoutMeasurement::default();
        return;
    }
    for &child in snapshot.children(id) {
        measure_subtree(snapshot, child, measurements);
    }
    measurements[id.0] = measure_node_from_children(snapshot, id, measurements);
}

fn measure_subtree_sparse(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    out: &mut Vec<(usize, LayoutMeasurement)>,
) -> LayoutMeasurement {
    let node = snapshot.node(id);
    if !node.visible {
        let zero = LayoutMeasurement::default();
        out.push((id.0, zero));
        return zero;
    }
    let children = snapshot.children(id);
    let mut child_measures = Vec::with_capacity(children.len());
    for &child in children {
        let m = measure_subtree_sparse(snapshot, child, out);
        child_measures.push((child, m));
    }
    let result = measure_node_with_slice(snapshot, id, &child_measures);
    out.push((id.0, result));
    result
}

fn measure_node_from_children(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    measurements: &[LayoutMeasurement],
) -> LayoutMeasurement {
    let children: Vec<(LayoutNodeId, LayoutMeasurement)> = snapshot
        .children(id)
        .iter()
        .map(|&child| (child, measurements[child.0]))
        .collect();
    measure_node_with_slice(snapshot, id, &children)
}

fn measure_node_with_slice(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    children: &[(LayoutNodeId, LayoutMeasurement)],
) -> LayoutMeasurement {
    let node = snapshot.node(id);
    if !node.visible {
        return LayoutMeasurement::default();
    }
    let pad_w = node.padding[0].saturating_add(node.padding[2]).max(0);
    let pad_h = node.padding[1].saturating_add(node.padding[3]).max(0);

    let (raw_w, raw_h, child_hexpand, child_vexpand) = match node.kind {
        LayoutKind::Leaf { min_size, nat_size } => (
            WidgetAxisSize {
                minimum: min_size[0].max(0),
                natural: nat_size[0].max(min_size[0]).max(0),
            },
            WidgetAxisSize {
                minimum: min_size[1].max(0),
                natural: nat_size[1].max(min_size[1]).max(0),
            },
            false,
            false,
        ),
        LayoutKind::Box {
            axis,
            spacing,
            homogeneous,
        } => measure_box(snapshot, children, axis, spacing.max(0), homogeneous),
        LayoutKind::Grid {
            row_spacing,
            column_spacing,
            row_homogeneous,
            column_homogeneous,
        } => measure_grid(
            snapshot,
            children,
            row_spacing.max(0),
            column_spacing.max(0),
            row_homogeneous,
            column_homogeneous,
        ),
        LayoutKind::FlowBox {
            columns,
            row_spacing,
            column_spacing,
            homogeneous,
        } => measure_flow_box(
            snapshot,
            children,
            columns.max(1) as usize,
            row_spacing.max(0),
            column_spacing.max(0),
            homogeneous,
        ),
        LayoutKind::Paned {
            axis, handle_size, ..
        } => measure_paned(snapshot, children, axis, handle_size.max(0)),
    };

    let padded_w = WidgetAxisSize {
        minimum: raw_w.minimum.saturating_add(pad_w),
        natural: raw_w.natural.saturating_add(pad_w),
    };
    let padded_h = WidgetAxisSize {
        minimum: raw_h.minimum.saturating_add(pad_h),
        natural: raw_h.natural.saturating_add(pad_h),
    };
    let width = node
        .props
        .adjust_size_request(WidgetLayoutAxis::Horizontal, padded_w)
        .unwrap_or(padded_w);
    let height = node
        .props
        .adjust_size_request(WidgetLayoutAxis::Vertical, padded_h)
        .unwrap_or(padded_h);

    LayoutMeasurement {
        width,
        height,
        hexpand: node.props.horizontal_expansion.resolve(child_hexpand),
        vexpand: node.props.vertical_expansion.resolve(child_vexpand),
    }
}

fn measure_box(
    snapshot: &LayoutSnapshot,
    children: &[(LayoutNodeId, LayoutMeasurement)],
    axis: WidgetLayoutAxis,
    spacing: i32,
    homogeneous: bool,
) -> (WidgetAxisSize, WidgetAxisSize, bool, bool) {
    let mut visible_count = 0i32;
    let mut main_min = 0i32;
    let mut main_nat = 0i32;
    let mut cross_min = 0i32;
    let mut cross_nat = 0i32;
    let mut hexpand = false;
    let mut vexpand = false;

    for &(child_id, m) in children {
        if !snapshot.node(child_id).visible {
            continue;
        }
        visible_count += 1;
        hexpand |= m.hexpand;
        vexpand |= m.vexpand;
        let (main, cross) = match axis {
            WidgetLayoutAxis::Horizontal => (m.width, m.height),
            WidgetLayoutAxis::Vertical => (m.height, m.width),
        };
        if homogeneous {
            main_min = main_min.max(main.minimum);
            main_nat = main_nat.max(main.natural);
        } else {
            main_min = main_min.saturating_add(main.minimum);
            main_nat = main_nat.saturating_add(main.natural);
        }
        cross_min = cross_min.max(cross.minimum);
        cross_nat = cross_nat.max(cross.natural);
    }
    if homogeneous && visible_count > 0 {
        main_min = main_min.saturating_mul(visible_count);
        main_nat = main_nat.saturating_mul(visible_count);
    }
    let gap_total = spacing.saturating_mul((visible_count - 1).max(0));
    let main_size = WidgetAxisSize {
        minimum: main_min.saturating_add(gap_total),
        natural: main_nat.saturating_add(gap_total),
    };
    let cross_size = WidgetAxisSize {
        minimum: cross_min,
        natural: cross_nat,
    };
    match axis {
        WidgetLayoutAxis::Horizontal => (main_size, cross_size, hexpand, vexpand),
        WidgetLayoutAxis::Vertical => (cross_size, main_size, hexpand, vexpand),
    }
}

fn measure_grid(
    snapshot: &LayoutSnapshot,
    children: &[(LayoutNodeId, LayoutMeasurement)],
    row_spacing: i32,
    column_spacing: i32,
    row_homogeneous: bool,
    column_homogeneous: bool,
) -> (WidgetAxisSize, WidgetAxisSize, bool, bool) {
    let mut col_count = 0usize;
    let mut row_count = 0usize;
    let mut hexpand = false;
    let mut vexpand = false;
    for &(child_id, m) in children {
        let node = snapshot.node(child_id);
        if !node.visible {
            continue;
        }
        hexpand |= m.hexpand;
        vexpand |= m.vexpand;
        col_count = col_count.max((node.grid_cell.column + node.grid_cell.column_span) as usize);
        row_count = row_count.max((node.grid_cell.row + node.grid_cell.row_span) as usize);
    }
    if col_count == 0 || row_count == 0 {
        return (
            WidgetAxisSize {
                minimum: 0,
                natural: 0,
            },
            WidgetAxisSize {
                minimum: 0,
                natural: 0,
            },
            hexpand,
            vexpand,
        );
    }
    let mut cols = vec![WidgetAxisSize { minimum: 0, natural: 0 }; col_count];
    let mut rows = vec![WidgetAxisSize { minimum: 0, natural: 0 }; row_count];
    for &(child_id, m) in children {
        let node = snapshot.node(child_id);
        if !node.visible {
            continue;
        }
        let c0 = node.grid_cell.column as usize;
        let cs = node.grid_cell.column_span.max(1) as usize;
        let r0 = node.grid_cell.row as usize;
        let rs = node.grid_cell.row_span.max(1) as usize;
        let per_col_min = div_ceil_i32(m.width.minimum, cs as i32);
        let per_col_nat = div_ceil_i32(m.width.natural, cs as i32);
        for c in &mut cols[c0..(c0 + cs).min(col_count)] {
            c.minimum = c.minimum.max(per_col_min);
            c.natural = c.natural.max(per_col_nat);
        }
        let per_row_min = div_ceil_i32(m.height.minimum, rs as i32);
        let per_row_nat = div_ceil_i32(m.height.natural, rs as i32);
        for r in &mut rows[r0..(r0 + rs).min(row_count)] {
            r.minimum = r.minimum.max(per_row_min);
            r.natural = r.natural.max(per_row_nat);
        }
    }
    let sum_tracks = |tracks: &[WidgetAxisSize], spacing: i32, homogeneous: bool| {
        let count = tracks.len() as i32;
        let gap = spacing.saturating_mul((count - 1).max(0));
        if homogeneous {
            let max_min = tracks.iter().map(|t| t.minimum).max().unwrap_or(0);
            let max_nat = tracks.iter().map(|t| t.natural).max().unwrap_or(0);
            WidgetAxisSize {
                minimum: max_min.saturating_mul(count).saturating_add(gap),
                natural: max_nat.saturating_mul(count).saturating_add(gap),
            }
        } else {
            let min_sum: i32 = tracks.iter().fold(0, |acc, t| acc.saturating_add(t.minimum));
            let nat_sum: i32 = tracks.iter().fold(0, |acc, t| acc.saturating_add(t.natural));
            WidgetAxisSize {
                minimum: min_sum.saturating_add(gap),
                natural: nat_sum.saturating_add(gap),
            }
        }
    };
    (
        sum_tracks(&cols, column_spacing, column_homogeneous),
        sum_tracks(&rows, row_spacing, row_homogeneous),
        hexpand,
        vexpand,
    )
}

fn measure_flow_box(
    snapshot: &LayoutSnapshot,
    children: &[(LayoutNodeId, LayoutMeasurement)],
    columns: usize,
    row_spacing: i32,
    column_spacing: i32,
    homogeneous: bool,
) -> (WidgetAxisSize, WidgetAxisSize, bool, bool) {
    let visible: Vec<LayoutMeasurement> = children
        .iter()
        .filter(|(id, _)| snapshot.node(*id).visible)
        .map(|(_, m)| *m)
        .collect();
    let hexpand = visible.iter().any(|m| m.hexpand);
    let vexpand = visible.iter().any(|m| m.vexpand);
    if visible.is_empty() {
        return (
            WidgetAxisSize {
                minimum: 0,
                natural: 0,
            },
            WidgetAxisSize {
                minimum: 0,
                natural: 0,
            },
            hexpand,
            vexpand,
        );
    }
    let active_cols = columns.min(visible.len());
    let row_count = visible.len().div_ceil(active_cols);
    let mut col_w = vec![WidgetAxisSize { minimum: 0, natural: 0 }; active_cols];
    let mut row_h = vec![WidgetAxisSize { minimum: 0, natural: 0 }; row_count];
    for (idx, m) in visible.iter().enumerate() {
        let c = idx % active_cols;
        let r = idx / active_cols;
        col_w[c].minimum = col_w[c].minimum.max(m.width.minimum);
        col_w[c].natural = col_w[c].natural.max(m.width.natural);
        row_h[r].minimum = row_h[r].minimum.max(m.height.minimum);
        row_h[r].natural = row_h[r].natural.max(m.height.natural);
    }
    let col_gap = column_spacing.saturating_mul((active_cols as i32 - 1).max(0));
    let row_gap = row_spacing.saturating_mul((row_count as i32 - 1).max(0));
    let width = if homogeneous {
        let max_min = col_w.iter().map(|c| c.minimum).max().unwrap_or(0);
        let max_nat = col_w.iter().map(|c| c.natural).max().unwrap_or(0);
        WidgetAxisSize {
            minimum: max_min.saturating_mul(active_cols as i32).saturating_add(col_gap),
            natural: max_nat.saturating_mul(active_cols as i32).saturating_add(col_gap),
        }
    } else {
        WidgetAxisSize {
            minimum: col_w
                .iter()
                .fold(0i32, |acc, c| acc.saturating_add(c.minimum))
                .saturating_add(col_gap),
            natural: col_w
                .iter()
                .fold(0i32, |acc, c| acc.saturating_add(c.natural))
                .saturating_add(col_gap),
        }
    };
    let height = if homogeneous {
        let max_min = row_h.iter().map(|r| r.minimum).max().unwrap_or(0);
        let max_nat = row_h.iter().map(|r| r.natural).max().unwrap_or(0);
        WidgetAxisSize {
            minimum: max_min.saturating_mul(row_count as i32).saturating_add(row_gap),
            natural: max_nat.saturating_mul(row_count as i32).saturating_add(row_gap),
        }
    } else {
        WidgetAxisSize {
            minimum: row_h
                .iter()
                .fold(0i32, |acc, r| acc.saturating_add(r.minimum))
                .saturating_add(row_gap),
            natural: row_h
                .iter()
                .fold(0i32, |acc, r| acc.saturating_add(r.natural))
                .saturating_add(row_gap),
        }
    };
    (width, height, hexpand, vexpand)
}

fn measure_paned(
    snapshot: &LayoutSnapshot,
    children: &[(LayoutNodeId, LayoutMeasurement)],
    axis: WidgetLayoutAxis,
    handle_size: i32,
) -> (WidgetAxisSize, WidgetAxisSize, bool, bool) {
    let visible: Vec<LayoutMeasurement> = children
        .iter()
        .filter(|(id, _)| snapshot.node(*id).visible)
        .take(2)
        .map(|(_, m)| *m)
        .collect();
    let hexpand = visible.iter().any(|m| m.hexpand);
    let vexpand = visible.iter().any(|m| m.vexpand);
    let gap = if visible.len() == 2 { handle_size } else { 0 };
    let mut main_min = 0i32;
    let mut main_nat = 0i32;
    let mut cross_min = 0i32;
    let mut cross_nat = 0i32;
    for m in visible {
        let (main, cross) = match axis {
            WidgetLayoutAxis::Horizontal => (m.width, m.height),
            WidgetLayoutAxis::Vertical => (m.height, m.width),
        };
        main_min = main_min.saturating_add(main.minimum);
        main_nat = main_nat.saturating_add(main.natural);
        cross_min = cross_min.max(cross.minimum);
        cross_nat = cross_nat.max(cross.natural);
    }
    let main_size = WidgetAxisSize {
        minimum: main_min.saturating_add(gap),
        natural: main_nat.saturating_add(gap),
    };
    let cross_size = WidgetAxisSize {
        minimum: cross_min,
        natural: cross_nat,
    };
    match axis {
        WidgetLayoutAxis::Horizontal => (main_size, cross_size, hexpand, vexpand),
        WidgetLayoutAxis::Vertical => (cross_size, main_size, hexpand, vexpand),
    }
}

fn resolve_node_rect(
    node: &LayoutNode,
    measurement: LayoutMeasurement,
    outer: LayoutRect,
) -> LayoutRect {
    let h = node
        .props
        .adjust_size_allocation(
            WidgetLayoutAxis::Horizontal,
            node.direction,
            WidgetAxisAllocation {
                request: measurement.width,
                position: outer.x,
                size: outer.width,
            },
        )
        .unwrap_or(WidgetAxisAllocation {
            request: measurement.width,
            position: outer.x,
            size: outer.width,
        });
    let v = node
        .props
        .adjust_size_allocation(
            WidgetLayoutAxis::Vertical,
            node.direction,
            WidgetAxisAllocation {
                request: measurement.height,
                position: outer.y,
                size: outer.height,
            },
        )
        .unwrap_or(WidgetAxisAllocation {
            request: measurement.height,
            position: outer.y,
            size: outer.height,
        });
    LayoutRect::new(h.position, v.position, h.size.max(0), v.size.max(0))
}

fn compute_children_allocations(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    outer: LayoutRect,
    measurements: &[LayoutMeasurement],
    self_slot: &mut LayoutRect,
) -> Vec<(LayoutNodeId, LayoutRect)> {
    let node = snapshot.node(id);
    if !node.visible {
        *self_slot = LayoutRect::default();
        return Vec::new();
    }
    let resolved = resolve_node_rect(node, measurements[id.0], outer);
    *self_slot = resolved;

    let content = LayoutRect::new(
        resolved.x.saturating_add(node.padding[0]),
        resolved.y.saturating_add(node.padding[1]),
        resolved
            .width
            .saturating_sub(node.padding[0].saturating_add(node.padding[2]))
            .max(0),
        resolved
            .height
            .saturating_sub(node.padding[1].saturating_add(node.padding[3]))
            .max(0),
    );
    let children = snapshot.children(id);
    if children.is_empty() {
        return Vec::new();
    }
    match node.kind {
        LayoutKind::Leaf { .. } => Vec::new(),
        LayoutKind::Box {
            axis,
            spacing,
            homogeneous,
        } => allocate_box(snapshot, children, content, axis, spacing.max(0), homogeneous, measurements),
        LayoutKind::Grid {
            row_spacing,
            column_spacing,
            row_homogeneous,
            column_homogeneous,
        } => allocate_grid(
            snapshot,
            children,
            content,
            row_spacing.max(0),
            column_spacing.max(0),
            row_homogeneous,
            column_homogeneous,
            measurements,
        ),
        LayoutKind::FlowBox {
            columns,
            row_spacing,
            column_spacing,
            homogeneous,
        } => allocate_flow_box(
            snapshot,
            children,
            content,
            columns.max(1) as usize,
            row_spacing.max(0),
            column_spacing.max(0),
            homogeneous,
            measurements,
        ),
        LayoutKind::Paned {
            axis,
            handle_size,
            position,
        } => allocate_paned(
            snapshot,
            children,
            content,
            axis,
            handle_size.max(0),
            position,
            measurements,
        ),
    }
}

fn allocate_subtree(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    outer: LayoutRect,
    measurements: &[LayoutMeasurement],
    allocations: &mut [LayoutRect],
) {
    let mut self_rect = LayoutRect::default();
    let children = compute_children_allocations(snapshot, id, outer, measurements, &mut self_rect);
    allocations[id.0] = self_rect;
    for (child_id, rect) in children {
        allocate_subtree(snapshot, child_id, rect, measurements, allocations);
    }
}

fn allocate_subtree_sparse(
    snapshot: &LayoutSnapshot,
    id: LayoutNodeId,
    outer: LayoutRect,
    measurements: &[LayoutMeasurement],
    out: &mut Vec<(usize, LayoutRect)>,
) {
    let mut self_rect = LayoutRect::default();
    let children = compute_children_allocations(snapshot, id, outer, measurements, &mut self_rect);
    out.push((id.0, self_rect));
    for (child_id, rect) in children {
        allocate_subtree_sparse(snapshot, child_id, rect, measurements, out);
    }
}

fn distribute_1d(
    requests: &[WidgetAxisSize],
    expands: &[bool],
    available: i32,
    spacing: i32,
    homogeneous: bool,
) -> Vec<i32> {
    let count = requests.len();
    if count == 0 {
        return Vec::new();
    }
    let total_gap = spacing.saturating_mul((count as i32 - 1).max(0));
    let usable = available.saturating_sub(total_gap).max(0);
    if homogeneous {
        let base = usable / count as i32;
        let rem = usable % count as i32;
        return (0..count)
            .map(|i| base + i32::from((i as i32) < rem))
            .collect();
    }
    let mut sizes: Vec<i32> = requests.iter().map(|r| r.minimum.max(0)).collect();
    let min_sum: i32 = sizes.iter().sum();
    let mut extra = usable.saturating_sub(min_sum);
    if extra > 0 {
        // First distribute up to natural sizes evenly across requesting items.
        let deficits: Vec<i32> = requests
            .iter()
            .zip(&sizes)
            .map(|(r, &s)| (r.natural - s).max(0))
            .collect();
        let total_deficit: i32 = deficits.iter().sum();
        if total_deficit > 0 {
            let take = extra.min(total_deficit);
            let mut given = 0i32;
            for (i, &def) in deficits.iter().enumerate() {
                if def > 0 {
                    let share = ((i64::from(take) * i64::from(def)) / i64::from(total_deficit)) as i32;
                    sizes[i] += share;
                    given += share;
                }
            }
            let mut rem = take - given;
            for (i, &def) in deficits.iter().enumerate() {
                if rem == 0 {
                    break;
                }
                let room = def - (sizes[i] - requests[i].minimum.max(0));
                if room > 0 {
                    sizes[i] += 1;
                    rem -= 1;
                }
            }
            extra = extra.saturating_sub(take);
        }
    }
    if extra > 0 {
        let expand_count = expands.iter().filter(|&&e| e).count() as i32;
        if expand_count > 0 {
            let base = extra / expand_count;
            let mut rem = extra % expand_count;
            for (i, &exp) in expands.iter().enumerate() {
                if exp {
                    sizes[i] += base + i32::from(rem > 0);
                    if rem > 0 {
                        rem -= 1;
                    }
                }
            }
        }
    }
    sizes
}

fn allocate_box(
    snapshot: &LayoutSnapshot,
    children: &[LayoutNodeId],
    content: LayoutRect,
    axis: WidgetLayoutAxis,
    spacing: i32,
    homogeneous: bool,
    measurements: &[LayoutMeasurement],
) -> Vec<(LayoutNodeId, LayoutRect)> {
    let visible: Vec<LayoutNodeId> = children
        .iter()
        .copied()
        .filter(|&id| snapshot.node(id).visible)
        .collect();
    if visible.is_empty() {
        return Vec::new();
    }
    let requests: Vec<WidgetAxisSize> = visible
        .iter()
        .map(|&id| match axis {
            WidgetLayoutAxis::Horizontal => measurements[id.0].width,
            WidgetLayoutAxis::Vertical => measurements[id.0].height,
        })
        .collect();
    let expands: Vec<bool> = visible
        .iter()
        .map(|&id| match axis {
            WidgetLayoutAxis::Horizontal => measurements[id.0].hexpand,
            WidgetLayoutAxis::Vertical => measurements[id.0].vexpand,
        })
        .collect();
    let avail = match axis {
        WidgetLayoutAxis::Horizontal => content.width,
        WidgetLayoutAxis::Vertical => content.height,
    };
    let sizes = distribute_1d(&requests, &expands, avail, spacing, homogeneous);
    let mut cursor = match axis {
        WidgetLayoutAxis::Horizontal => content.x,
        WidgetLayoutAxis::Vertical => content.y,
    };
    let mut out = Vec::with_capacity(visible.len());
    for (id, span) in visible.into_iter().zip(sizes) {
        let rect = match axis {
            WidgetLayoutAxis::Horizontal => LayoutRect::new(cursor, content.y, span, content.height),
            WidgetLayoutAxis::Vertical => LayoutRect::new(content.x, cursor, content.width, span),
        };
        cursor = cursor.saturating_add(span).saturating_add(spacing);
        out.push((id, rect));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn allocate_grid(
    snapshot: &LayoutSnapshot,
    children: &[LayoutNodeId],
    content: LayoutRect,
    row_spacing: i32,
    column_spacing: i32,
    row_homogeneous: bool,
    column_homogeneous: bool,
    measurements: &[LayoutMeasurement],
) -> Vec<(LayoutNodeId, LayoutRect)> {
    let mut col_count = 0usize;
    let mut row_count = 0usize;
    for &id in children {
        let node = snapshot.node(id);
        if !node.visible {
            continue;
        }
        col_count = col_count.max((node.grid_cell.column + node.grid_cell.column_span) as usize);
        row_count = row_count.max((node.grid_cell.row + node.grid_cell.row_span) as usize);
    }
    if col_count == 0 || row_count == 0 {
        return Vec::new();
    }
    let mut col_req = vec![WidgetAxisSize { minimum: 0, natural: 0 }; col_count];
    let mut row_req = vec![WidgetAxisSize { minimum: 0, natural: 0 }; row_count];
    let mut col_exp = vec![false; col_count];
    let mut row_exp = vec![false; row_count];
    for &id in children {
        let node = snapshot.node(id);
        if !node.visible {
            continue;
        }
        let m = measurements[id.0];
        let c0 = node.grid_cell.column as usize;
        let cs = node.grid_cell.column_span.max(1) as usize;
        let r0 = node.grid_cell.row as usize;
        let rs = node.grid_cell.row_span.max(1) as usize;
        for c in c0..(c0 + cs).min(col_count) {
            col_req[c].minimum = col_req[c].minimum.max(div_ceil_i32(m.width.minimum, cs as i32));
            col_req[c].natural = col_req[c].natural.max(div_ceil_i32(m.width.natural, cs as i32));
            col_exp[c] |= m.hexpand;
        }
        for r in r0..(r0 + rs).min(row_count) {
            row_req[r].minimum = row_req[r].minimum.max(div_ceil_i32(m.height.minimum, rs as i32));
            row_req[r].natural = row_req[r].natural.max(div_ceil_i32(m.height.natural, rs as i32));
            row_exp[r] |= m.vexpand;
        }
    }
    let col_sizes = distribute_1d(&col_req, &col_exp, content.width, column_spacing, column_homogeneous);
    let row_sizes = distribute_1d(&row_req, &row_exp, content.height, row_spacing, row_homogeneous);
    let mut col_pos = Vec::with_capacity(col_count);
    let mut cx = content.x;
    for &w in &col_sizes {
        col_pos.push(cx);
        cx = cx.saturating_add(w).saturating_add(column_spacing);
    }
    let mut row_pos = Vec::with_capacity(row_count);
    let mut ry = content.y;
    for &h in &row_sizes {
        row_pos.push(ry);
        ry = ry.saturating_add(h).saturating_add(row_spacing);
    }
    let mut out = Vec::with_capacity(children.len());
    for &id in children {
        let node = snapshot.node(id);
        if !node.visible {
            continue;
        }
        let c0 = node.grid_cell.column as usize;
        let cs = node.grid_cell.column_span.max(1) as usize;
        let r0 = node.grid_cell.row as usize;
        let rs = node.grid_cell.row_span.max(1) as usize;
        let c_end = (c0 + cs).min(col_count);
        let r_end = (r0 + rs).min(row_count);
        let w: i32 = col_sizes[c0..c_end].iter().sum::<i32>()
            + column_spacing.saturating_mul((c_end.saturating_sub(c0).saturating_sub(1)) as i32);
        let h: i32 = row_sizes[r0..r_end].iter().sum::<i32>()
            + row_spacing.saturating_mul((r_end.saturating_sub(r0).saturating_sub(1)) as i32);
        out.push((id, LayoutRect::new(col_pos[c0], row_pos[r0], w, h)));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn allocate_flow_box(
    snapshot: &LayoutSnapshot,
    children: &[LayoutNodeId],
    content: LayoutRect,
    columns: usize,
    row_spacing: i32,
    column_spacing: i32,
    homogeneous: bool,
    measurements: &[LayoutMeasurement],
) -> Vec<(LayoutNodeId, LayoutRect)> {
    let visible: Vec<LayoutNodeId> = children
        .iter()
        .copied()
        .filter(|&id| snapshot.node(id).visible)
        .collect();
    if visible.is_empty() {
        return Vec::new();
    }
    let active_cols = columns.min(visible.len());
    let row_count = visible.len().div_ceil(active_cols);
    let mut col_req = vec![WidgetAxisSize { minimum: 0, natural: 0 }; active_cols];
    let mut row_req = vec![WidgetAxisSize { minimum: 0, natural: 0 }; row_count];
    let mut col_exp = vec![false; active_cols];
    let mut row_exp = vec![false; row_count];
    for (idx, &id) in visible.iter().enumerate() {
        let m = measurements[id.0];
        let c = idx % active_cols;
        let r = idx / active_cols;
        col_req[c].minimum = col_req[c].minimum.max(m.width.minimum);
        col_req[c].natural = col_req[c].natural.max(m.width.natural);
        col_exp[c] |= m.hexpand;
        row_req[r].minimum = row_req[r].minimum.max(m.height.minimum);
        row_req[r].natural = row_req[r].natural.max(m.height.natural);
        row_exp[r] |= m.vexpand;
    }
    let col_sizes = distribute_1d(&col_req, &col_exp, content.width, column_spacing, homogeneous);
    let row_sizes = distribute_1d(&row_req, &row_exp, content.height, row_spacing, homogeneous);
    let mut col_pos = Vec::with_capacity(active_cols);
    let mut cx = content.x;
    for &w in &col_sizes {
        col_pos.push(cx);
        cx = cx.saturating_add(w).saturating_add(column_spacing);
    }
    let mut row_pos = Vec::with_capacity(row_count);
    let mut ry = content.y;
    for &h in &row_sizes {
        row_pos.push(ry);
        ry = ry.saturating_add(h).saturating_add(row_spacing);
    }
    let mut out = Vec::with_capacity(visible.len());
    for (idx, id) in visible.into_iter().enumerate() {
        let c = idx % active_cols;
        let r = idx / active_cols;
        out.push((id, LayoutRect::new(col_pos[c], row_pos[r], col_sizes[c], row_sizes[r])));
    }
    out
}

fn allocate_paned(
    snapshot: &LayoutSnapshot,
    children: &[LayoutNodeId],
    content: LayoutRect,
    axis: WidgetLayoutAxis,
    handle_size: i32,
    position: Option<i32>,
    measurements: &[LayoutMeasurement],
) -> Vec<(LayoutNodeId, LayoutRect)> {
    let visible: Vec<LayoutNodeId> = children
        .iter()
        .copied()
        .filter(|&id| snapshot.node(id).visible)
        .take(2)
        .collect();
    if visible.is_empty() {
        return Vec::new();
    }
    if visible.len() == 1 {
        return vec![(visible[0], content)];
    }
    let avail = match axis {
        WidgetLayoutAxis::Horizontal => content.width,
        WidgetLayoutAxis::Vertical => content.height,
    };
    let usable = avail.saturating_sub(handle_size).max(0);
    let first_min = match axis {
        WidgetLayoutAxis::Horizontal => measurements[visible[0].0].width.minimum.max(0),
        WidgetLayoutAxis::Vertical => measurements[visible[0].0].height.minimum.max(0),
    };
    let second_min = match axis {
        WidgetLayoutAxis::Horizontal => measurements[visible[1].0].width.minimum.max(0),
        WidgetLayoutAxis::Vertical => measurements[visible[1].0].height.minimum.max(0),
    };
    let max_first = usable.saturating_sub(second_min).max(0);
    let first_span = position
        .unwrap_or(usable / 2)
        .clamp(first_min.min(max_first), max_first);
    let second_span = usable.saturating_sub(first_span).max(0);
    match axis {
        WidgetLayoutAxis::Horizontal => vec![
            (visible[0], LayoutRect::new(content.x, content.y, first_span, content.height)),
            (
                visible[1],
                LayoutRect::new(
                    content.x.saturating_add(first_span).saturating_add(handle_size),
                    content.y,
                    second_span,
                    content.height,
                ),
            ),
        ],
        WidgetLayoutAxis::Vertical => vec![
            (visible[0], LayoutRect::new(content.x, content.y, content.width, first_span)),
            (
                visible[1],
                LayoutRect::new(
                    content.x,
                    content.y.saturating_add(first_span).saturating_add(handle_size),
                    content.width,
                    second_span,
                ),
            ),
        ],
    }
}

fn div_ceil_i32(value: i32, divisor: i32) -> i32 {
    let d = divisor.max(1);
    let v = value.max(0);
    v.saturating_add(d - 1) / d
}

/// Convenience helper constructing WidgetLayoutProperties with explicit alignment and expand flags.
pub fn layout_props_with_expand(
    horizontal: WidgetAlignment,
    vertical: WidgetAlignment,
    hexpand: bool,
    vexpand: bool,
) -> WidgetLayoutProperties {
    WidgetLayoutProperties {
        horizontal,
        vertical,
        margins: crate::widget_layout::WidgetMargins::default(),
        size_request: crate::widget_layout::WidgetSizeRequest::default(),
        horizontal_expansion: crate::widget_layout::WidgetExpansion {
            requested: hexpand,
            explicitly_set: true,
        },
        vertical_expansion: crate::widget_layout::WidgetExpansion {
            requested: vexpand,
            explicitly_set: true,
        },
    }
}
