use super::{Request, Workspace};
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeMap, ops::Range, rc::Rc};

const BATCH: usize = 128;
const PREFETCH: usize = BATCH / 2;
const RETAIN: usize = BATCH * 2;
pub const ROW_HEIGHT: f32 = 36.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RowRequest {
    pub epoch: u64,
    generation: u64,
    offset: usize,
    count: bool,
}

#[derive(Default)]
struct Batch {
    rows: Vec<Value>,
    generation: u64,
    revision: u64,
    failed: bool,
}

#[derive(Default)]
pub struct ResultRows {
    batches: BTreeMap<usize, Batch>,
    visible: Range<usize>,
    total: Option<usize>,
    generation: u64,
    revision: u64,
    counted_generation: Option<u64>,
    background_dirty: bool,
    pub scroll_y: Rc<Cell<f32>>,
    pub restore_y: Option<f32>,
}

fn batch_start(index: usize) -> usize {
    index / BATCH * BATCH
}

impl ResultRows {
    pub fn len(&self) -> usize {
        self.total.unwrap_or(0)
    }

    pub fn get(&self, index: usize) -> Option<(&Value, u64)> {
        let start = batch_start(index);
        let batch = self.batches.get(&start)?;
        Some((batch.rows.get(index - start)?, batch.revision))
    }

    pub fn set_fixture(&mut self, rows: Vec<Value>) {
        self.total = Some(rows.len());
        self.counted_generation = Some(self.generation);
        let mut rows = rows.into_iter();
        for start in (0..self.len()).step_by(BATCH) {
            self.batches.insert(
                start,
                Batch {
                    rows: rows.by_ref().take(BATCH).collect(),
                    ..Batch::default()
                },
            );
        }
    }
}

impl Workspace {
    pub(super) fn reload_visible_results(&mut self) {
        self.results.generation += 1;
        self.results.background_dirty = false;
        self.load_visible_results();
    }

    pub(super) fn resume_results(&mut self) {
        if self.results.len() > 0 {
            let y = self.results.scroll_y.get();
            self.results.restore_y.get_or_insert(y);
        }
        if self.results.background_dirty {
            self.reload_visible_results();
        } else {
            self.load_visible_results();
        }
    }

    pub fn visible_results(&mut self, visible: Range<usize>) -> bool {
        if self.results.restore_y.is_none() {
            self.results.visible = visible;
            let first = batch_start(self.results.visible.start.saturating_sub(RETAIN));
            let last = batch_start(self.results.visible.end.saturating_add(RETAIN));
            self.results
                .batches
                .retain(|start, _| (first..=last).contains(start));
            self.load_visible_results();
        }
        false
    }

    pub(super) fn mark_background_results_dirty(&mut self) {
        self.results.background_dirty = true;
    }

    fn result_batches(&self) -> Vec<usize> {
        if self.results.total.is_none() {
            return vec![0];
        }
        let Some(last) = self.results.len().checked_sub(1) else {
            return vec![0];
        };
        let visible = &self.results.visible;
        let first = visible.start.min(last);
        let end = visible.end.saturating_sub(1).clamp(first, last);
        let first_batch = batch_start(first);
        let last_batch = batch_start(end);
        let mut starts: Vec<_> = (first_batch..=last_batch).step_by(BATCH).collect();
        let ahead = batch_start(end.saturating_add(PREFETCH).min(last));
        if ahead > last_batch {
            starts.push(ahead);
        }
        let behind = batch_start(first.saturating_sub(PREFETCH));
        if behind < first_batch {
            starts.push(behind);
        }
        starts
    }

    pub(super) fn load_visible_results(&mut self) {
        if !self.has_view() || !self.current()["crawlId"].is_string() {
            return;
        }
        let generation = self.results.generation;
        // The SQLite worker executes one request at a time. After it replies, prioritize
        // the current viewport so a fast jump never waits on queued prefetches for old ranges.
        if self.pending.values().any(|request| {
            matches!(request, Request::Rows(request) if request.epoch == self.query_epoch)
        }) {
            return;
        }
        let count = self.results.counted_generation != Some(generation);
        let total = self.results.len();
        for start in self.result_batches() {
            let end = (start + BATCH).min(total);
            let mut offset = start;
            if let Some(batch) = self
                .results
                .batches
                .get(&start)
                .filter(|batch| batch.generation == generation)
            {
                if batch.failed {
                    continue;
                }
                if !count {
                    offset += batch.rows.len();
                    if offset >= end {
                        continue;
                    }
                }
            } else if total == 0 && self.results.total.is_some() && !count {
                continue;
            }

            let request = RowRequest {
                epoch: self.query_epoch,
                generation,
                offset,
                count,
            };
            let mut query = self.query();
            query["offset"] = json!(offset);
            query["limit"] = json!(start + BATCH - offset);
            query["includeTotal"] = json!(count);
            let command = if self.legacy_view() {
                "urls.page"
            } else {
                "views.page"
            };
            self.send(Request::Rows(request), command, query);
            break;
        }
    }

    pub(super) fn receive_results(&mut self, request: RowRequest, payload: &mut Value) {
        if request.count
            && let Some(total) = payload["total"].as_u64()
        {
            self.results.total = Some(total as usize);
            self.results.counted_generation = Some(request.generation);
        }
        let start = batch_start(request.offset);
        let retained = self.results.visible.start.saturating_sub(RETAIN)
            ..self.results.visible.end.saturating_add(RETAIN);
        if (batch_start(retained.start)..=batch_start(retained.end)).contains(&start) {
            let rows = match payload["rows"].take() {
                Value::Array(rows) => rows,
                _ => Vec::new(),
            };
            self.results.revision += 1;
            let revision = self.results.revision;
            let total = self.results.len();
            let batch = self.results.batches.entry(start).or_default();
            if request.offset == start {
                batch.rows = rows;
            } else if start + batch.rows.len() == request.offset {
                batch.rows.extend(rows);
            }
            batch.generation = request.generation;
            batch.revision = revision;
            // An empty reply before the known end can occur while an active crawl changes.
            // Wait for the next crawl refresh instead of retrying the same offset in a loop.
            batch.failed = start + batch.rows.len() <= request.offset && request.offset < total;
        }
    }

    pub(super) fn fail_results(&mut self, request: RowRequest) {
        let batch = self
            .results
            .batches
            .entry(batch_start(request.offset))
            .or_default();
        batch.generation = request.generation;
        batch.failed = true;
    }
}
