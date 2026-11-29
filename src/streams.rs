//! `scree streams`: the unfinished tickets of a Project partitioned into
//! dependency-respecting sequential batches, one per parallel agent. Read-only;
//! nothing here writes to the database.
//!
//! The plan is a minimum path cover of the Dependency DAG. By Dilworth's
//! theorem the cover size equals `width`, the largest set of mutually
//! independent tickets, so `width` is the ceiling on useful parallel agents.
//! Chains come from a maximum bipartite matching (`pathfinding`'s
//! `edmonds_karp` on a unit-capacity network) over the *transitive closure* of
//! the graph: a batch is a chain in the partial order, so two consecutive
//! tickets in a batch may have a ticket from another batch between them.
//! Matching on direct edges alone would yield more batches than `width` and
//! quietly break the equality.
//!
//! When `--agents K` is below `width`, chains are packed longest-first into K
//! bins (LPT list scheduling), and each merged bin is then ordered by a
//! topological walk of the tickets inside it. Exact K-processor scheduling for
//! precedence-constrained work is NP-hard; Graham's bound puts this within
//! `2 - 1/K` of optimal.
//!
//! An `active` ticket is claimed and in flight, so it is never matched behind
//! another ticket: it stays a chain head wherever it was shown. When `--agents K`
//! merges chains into a bin, the topological re-walk prioritizes tickets that
//! transitively unblock an active ticket, so no unrelated work is scheduled ahead
//! of an agent's in-flight task. That can raise the number of batches above the
//! Dilworth `width`, which is the honest cost of not thrashing a running agent;
//! `width` itself still reports the pure graph number.
//!
//! Determinism: `ticket::list` returns rows in `(position, number)` order, so
//! a ticket's index in that result *is* the tie-break key. That rank drives
//! every frontier, ordering and bin choice here; nothing else sorts the set.

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

use crate::cli::Status;
use crate::error::Result;
use crate::graph::Graph;
use crate::model::ListResult;

/// Fields are declared alphabetically: that is the JSON key order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Streams {
    /// The agent count the plan was cut to; `None` means one stream per chain.
    pub agents: Option<usize>,
    /// The graph's critical path with each node's batch marked (`None` for a
    /// node outside the planned set, e.g. a settled or external blocker).
    pub critical_path: Vec<CriticalNode>,
    /// Direct Dependencies whose two ends landed in different batches.
    pub stalls: Vec<Stall>,
    pub streams: Vec<Stream>,
    /// The largest set of mutually independent unfinished tickets: the minimum
    /// number of batches that covers the backlog (Dilworth).
    pub width: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CriticalNode {
    pub batch: Option<usize>,
    pub id: String,
}

/// `blocker` blocks `blocked`, and they landed in different batches: an agent
/// waiting mid-stream on another Worktree.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stall {
    pub blocked: String,
    pub blocker: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    /// 1-based, in print order.
    pub batch: usize,
    /// True when the batch rests on an unknown wait: a ticket blocked by
    /// something outside the planned set, or an active ticket with an open
    /// blocker (a claim that raced a `dep add`).
    pub guess: bool,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub status: String,
    pub title: String,
}

/// Partition the unfinished tickets of `list` into batches. `graph` supplies
/// the edge set and critical path so both commands share one traversal.
pub fn build(list: &ListResult, graph: &Graph, agents: Option<usize>) -> Result<Streams> {
    // S: the planned set. The list order is the (position, id) tie-break rank.
    let nodes: Vec<&crate::model::Ticket> = list
        .tickets
        .iter()
        .filter(|t| Status::is_open(&t.status))
        .collect();
    let n = nodes.len();
    let rank: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.as_str(), i))
        .collect();

    if n == 0 {
        return Ok(Streams {
            agents,
            critical_path: graph
                .critical_path
                .iter()
                .map(|id| CriticalNode {
                    batch: None,
                    id: id.clone(),
                })
                .collect(),
            stalls: vec![],
            streams: vec![],
            width: 0,
        });
    }

    // Direct edges restricted to S x S, deduped and rank-ordered. External
    // stubs and settled ends drop out here; the database forbids cycles, and
    // graph::build has already checked this edge set is acyclic.
    let mut succ: Vec<Vec<usize>> = vec![vec![]; n];
    let mut indegree: Vec<usize> = vec![0; n];
    let mut direct: Vec<(usize, usize)> = vec![];
    for e in &graph.edges {
        let (from, to) = match (rank.get(e.from.as_str()), rank.get(e.to.as_str())) {
            (Some(&f), Some(&t)) => (f, t),
            _ => continue,
        };
        if !succ[from].contains(&to) {
            succ[from].push(to);
            indegree[to] += 1;
            direct.push((from, to));
        }
    }
    direct.sort();
    for v in succ.iter_mut() {
        v.sort();
    }

    // Unknown waits: an open blocker outside S. Every open blocker carries an
    // edge in `graph.edges` (external stubs included), so a ticket with no
    // predecessor inside S but a nonempty open `blocked_by` waits on something
    // the plan cannot see.
    let external_blocker: Vec<bool> = nodes
        .iter()
        .map(|t| {
            t.blocked_by
                .iter()
                .any(|b| Status::is_open(&b.status) && !rank.contains_key(b.id.as_str()))
        })
        .collect();
    let active: Vec<bool> = nodes.iter().map(|t| t.status == "active").collect();

    let order = topo_order(n, &succ, indegree);
    let reach = transitive_closure(n, &succ, &order);

    // Max matching of the comparability relation, then chains from the
    // matched-successor links. An active ticket is never a link's right end,
    // so it stays a head wherever it was shown.
    let matches = matching(&reach, n);
    let mut next_of = vec![None; n];
    let mut dropped_into_active = 0usize;
    for &(u, v) in &matches {
        if active[v] {
            dropped_into_active += 1;
        } else {
            next_of[u] = Some(v);
        }
    }
    let mut has_pred = vec![false; n];
    for nx in next_of.iter().flatten() {
        has_pred[*nx] = true;
    }
    let mut chains: Vec<Vec<usize>> = vec![];
    for (head, &is_head) in has_pred.iter().enumerate() {
        if is_head {
            continue;
        }
        let mut chain = vec![head];
        let mut cur = head;
        while let Some(nx) = next_of[cur] {
            chain.push(nx);
            cur = nx;
        }
        chains.push(chain);
    }
    debug_assert_eq!(chains.len(), n - (matches.len() - dropped_into_active));

    // Pack into at most `agents` bins, or one bin per chain when `agents` is
    // absent or reaches `width`.
    let bins = agents.unwrap_or(chains.len());
    let batches = pack_bins(&chains, &active, &direct, &reach, bins);

    // Flatten to the printed shape and record where each ticket landed.
    let mut batch_of = vec![0usize; n];
    let mut streams: Vec<Stream> = vec![];
    for (k, bin) in batches.iter().enumerate() {
        let mut guess = false;
        for &node in bin {
            batch_of[node] = k + 1;
            guess |= external_blocker[node];
            guess |= active[node] && has_pred[node];
        }
        streams.push(Stream {
            batch: k + 1,
            guess,
            items: bin
                .iter()
                .map(|&node| Item {
                    id: nodes[node].id.clone(),
                    status: nodes[node].status.clone(),
                    title: nodes[node].title.clone(),
                })
                .collect(),
        });
    }

    // Stalls: direct edges whose two ends landed in different batches.
    let mut stalls: Vec<Stall> = direct
        .iter()
        .filter(|(f, t)| batch_of[*f] != batch_of[*t])
        .map(|(f, t)| Stall {
            blocked: nodes[*t].id.clone(),
            blocker: nodes[*f].id.clone(),
        })
        .collect();
    stalls.sort();

    let critical_path = graph
        .critical_path
        .iter()
        .map(|id| CriticalNode {
            batch: rank.get(id.as_str()).map(|&i| batch_of[i]),
            id: id.clone(),
        })
        .collect();

    Ok(Streams {
        agents,
        critical_path,
        stalls,
        streams,
        width: n - matches.len(),
    })
}

/// Assign chains to bins: LPT. Active-seeded chains go first (they are already
/// in flight, and front-loading them keeps nothing scheduled ahead of an
/// agent's work), then longest chain first, ties by head rank; each lands in
/// the currently least-loaded bin (ties by lower bin). With one bin per chain
/// this is the identity, and each bin keeps its chain's own execution order.
/// Otherwise a merged bin is re-ordered by a topological walk of the tickets
/// inside it, because concatenating chains by length alone could put a
/// successor ahead of its predecessor and silently violate a Dependency.
fn pack_bins(
    chains: &[Vec<usize>],
    active: &[bool],
    direct: &[(usize, usize)],
    reach: &[Vec<u64>],
    bins: usize,
) -> Vec<Vec<usize>> {
    let bins = bins.max(1).min(chains.len());
    let mut order: Vec<usize> = (0..chains.len()).collect();
    order.sort_by_key(|&c| {
        (
            !active[chains[c][0]],
            Reverse(chains[c].len()),
            chains[c][0],
        )
    });
    let mut out: Vec<Vec<usize>> = vec![vec![]; bins];
    let mut load = vec![0usize; bins];
    for c in order {
        let bin = (0..bins).min_by_key(|&b| (load[b], b)).expect("bins >= 1");
        out[bin].extend(chains[c].iter().copied());
        load[bin] += chains[c].len();
    }
    for bin in out.iter_mut() {
        // A bin holding exactly one chain keeps that chain's order; a merged
        // bin must be re-walked so no Dependency runs backwards and nothing
        // unrelated is scheduled ahead of an active ticket.
        if bins < chains.len() {
            sort_tickets_topologically(bin, active, direct, reach);
        }
    }
    out
}

/// Order the tickets of one merged bin so every Dependency inside the bin runs
/// earlier in the list, and no ticket is placed before an active ticket unless
/// it transitively blocks that active ticket. Kahn's algorithm with the frontier
/// keyed by (helps-an-active, not-active, rank): a ticket that transitively
/// unblocks pending in-flight work leads, then active tickets themselves, and
/// among equals the one listed first by Position goes first.
fn sort_tickets_topologically(
    bin: &mut Vec<usize>,
    active: &[bool],
    direct: &[(usize, usize)],
    reach: &[Vec<u64>],
) {
    use std::collections::HashSet;
    let in_bin: HashSet<usize> = bin.iter().copied().collect();
    let mut succ: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut remaining: HashMap<usize, usize> = bin.iter().map(|&i| (i, 0)).collect();
    for &(f, t) in direct {
        if in_bin.contains(&f) && in_bin.contains(&t) {
            succ.entry(f).or_default().push(t);
            *remaining.get_mut(&t).expect("ticket in bin") += 1;
        }
    }
    // Active nodes in this bin (for helps computation).
    let bin_actives: Vec<usize> = bin.iter().filter(|&&i| active[i]).copied().collect();
    let mut emitted: HashSet<usize> = HashSet::new();
    let mut ready: Vec<usize> = bin
        .iter()
        .filter(|&&i| remaining[&i] == 0)
        .copied()
        .collect();
    let mut sorted = Vec::with_capacity(bin.len());
    while !ready.is_empty() {
        // Compute pending actives (in-bin actives not yet emitted).
        let pending_actives: Vec<usize> = bin_actives
            .iter()
            .filter(|&&a| !emitted.contains(&a))
            .copied()
            .collect();
        // Pick the best node from ready: minimize (not-helps, not-active, rank).
        let best_idx = ready
            .iter()
            .enumerate()
            .min_by_key(|(_, i)| {
                let i = **i;
                let helps = active[i]
                    || pending_actives
                        .iter()
                        .any(|&a| a != i && reaches(reach, i, a));
                (!helps, !active[i], i)
            })
            .map(|(idx, _)| idx)
            .expect("ready non-empty");
        let i = ready.remove(best_idx);
        sorted.push(i);
        emitted.insert(i);
        for &j in succ.get(&i).map(Vec::as_slice).unwrap_or_default() {
            let deg = remaining.get_mut(&j).expect("ticket in bin");
            *deg -= 1;
            if *deg == 0 {
                ready.push(j);
            }
        }
    }
    debug_assert_eq!(sorted.len(), bin.len());
    *bin = sorted;
}

/// Kahn's algorithm with the zero-indegree frontier kept sorted by rank, so
/// the resulting order is reproducible. A cycle would leave nodes unfired; the
/// database forbids one and graph::build checks it first.
fn topo_order(n: usize, succ: &[Vec<usize>], mut indegree: Vec<usize>) -> Vec<usize> {
    let mut frontier: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    let mut order = Vec::with_capacity(n);
    while let Some(&i) = frontier.first() {
        frontier.remove(0);
        order.push(i);
        for &j in &succ[i] {
            indegree[j] -= 1;
            if indegree[j] == 0 {
                let at = frontier.partition_point(|&x| x < j);
                frontier.insert(at, j);
            }
        }
    }
    debug_assert_eq!(order.len(), n);
    order
}

/// One bitset per node, propagated in reverse topological order:
/// `reach[u] = union over direct successors v of (reach[v] plus v itself)`.
fn transitive_closure(n: usize, succ: &[Vec<usize>], order: &[usize]) -> Vec<Vec<u64>> {
    let words = n.div_ceil(64).max(1);
    let mut reach: Vec<Vec<u64>> = vec![vec![0; words]; n];
    for &u in order.iter().rev() {
        for &v in &succ[u] {
            reach[u][v / 64] |= 1 << (v % 64);
            for w in 0..words {
                let bit = reach[v][w];
                reach[u][w] |= bit;
            }
        }
    }
    reach
}

fn reaches(reach: &[Vec<u64>], u: usize, v: usize) -> bool {
    (reach[u][v / 64] >> (v % 64)) & 1 == 1
}

/// Maximum bipartite matching of the comparability relation via Edmonds-Karp
/// on the unit-capacity network source -> left copy -> right copy -> sink.
/// Unit capacities make max flow exactly max cardinality.
fn matching(reach: &[Vec<u64>], n: usize) -> Vec<(usize, usize)> {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    enum Node {
        Source,
        Sink,
        Left(usize),
        Right(usize),
    }
    let source = Node::Source;
    let sink = Node::Sink;
    // edmonds_karp panics if source or sink is missing from `vertices`.
    let mut vertices = vec![source, sink];
    vertices.extend((0..n).map(Node::Left));
    vertices.extend((0..n).map(Node::Right));
    // Emit the arcs in (rank_u, rank_v) order so the internal adjacency is
    // built identically on every run.
    let mut caps: Vec<((Node, Node), i64)> = vec![];
    for i in 0..n {
        caps.push(((source, Node::Left(i)), 1));
    }
    for u in 0..n {
        for v in 0..n {
            if reaches(reach, u, v) {
                caps.push(((Node::Left(u), Node::Right(v)), 1));
            }
        }
    }
    for v in 0..n {
        caps.push(((Node::Right(v), sink), 1));
    }
    let (flows, total, _) =
        pathfinding::prelude::edmonds_karp_sparse(&vertices, &source, &sink, caps);
    // Flows are reported once per arc with positive value, so a matched pair
    // appears as `(Left(u), Right(v))`; anything cancelled reads as a negative
    // value on that arc and is skipped.
    let mut pairs: Vec<(usize, usize)> = flows
        .into_iter()
        .filter_map(|((from, to), flow)| match (from, to) {
            (Node::Left(u), Node::Right(v)) if flow > 0 => Some((u, v)),
            _ => None,
        })
        .collect();
    pairs.sort();
    debug_assert_eq!(pairs.len(), total as usize);
    pairs
}

pub fn render_text(s: &Streams, unicode: bool, color: bool) -> String {
    let _ = unicode; // no glyphs in this rendering; the flag shapes the signature like graph's
    let bold = |t: &str| {
        if color {
            format!("\x1b[1m{t}\x1b[0m")
        } else {
            t.to_string()
        }
    };
    let dim = |t: &str| {
        if color {
            format!("\x1b[2m{t}\x1b[0m")
        } else {
            t.to_string()
        }
    };
    let mut out = String::new();
    let tickets: usize = s.streams.iter().map(|st| st.items.len()).sum();
    let agents = s
        .agents
        .map(|a| a.to_string())
        .unwrap_or_else(|| "auto".to_string());
    out.push_str(&bold(&format!(
        "width: {}  agents: {agents}  tickets: {tickets}\n",
        s.width
    )));
    for st in &s.streams {
        let heading = if st.guess {
            format!("stream {} (guess)", st.batch)
        } else {
            format!("stream {}", st.batch)
        };
        out.push_str(&bold(&heading));
        out.push('\n');
        for it in &st.items {
            out.push_str(&format!("  {} {}\n", it.id, it.title));
        }
    }
    if !s.stalls.is_empty() {
        out.push_str(&bold("stalls:\n"));
        let batch_of: HashMap<&str, usize> = s
            .streams
            .iter()
            .flat_map(|st| st.items.iter().map(move |it| (it.id.as_str(), st.batch)))
            .collect();
        for stall in &s.stalls {
            out.push_str(&format!(
                "  {} waits on {} (stream {} -> {})\n",
                stall.blocked,
                stall.blocker,
                batch_of
                    .get(stall.blocker.as_str())
                    .copied()
                    .unwrap_or_default(),
                batch_of
                    .get(stall.blocked.as_str())
                    .copied()
                    .unwrap_or_default(),
            ));
        }
    }
    if !s.critical_path.is_empty() {
        out.push_str(&bold("critical path:\n"));
        let marks: Vec<String> = s
            .critical_path
            .iter()
            .map(|c| match c.batch {
                Some(b) => format!("{} (batch {b})", c.id),
                None => format!("{} (not planned)", c.id),
            })
            .collect();
        out.push_str(&format!("  {}\n", marks.join(" -> ")));
    }
    out.push_str(&bold("claim commands (paste one column per terminal):\n"));
    for st in &s.streams {
        out.push_str(&format!("# stream {}\n", st.batch));
        for it in &st.items {
            match it.status.as_str() {
                "draft" => {
                    out.push_str(&format!("scree ready {}\n", it.id));
                    out.push_str(&format!("scree start {}\n", it.id));
                }
                "active" => {
                    out.push_str(&format!("# {} already active\n", it.id));
                }
                _ => {
                    out.push_str(&format!("scree start {}\n", it.id));
                }
            }
        }
    }
    out.push_str(&dim(
        "note: tickets in different streams may still edit the same files; this plan sees Dependencies only.",
    ));
    out.push('\n');
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph;
    use crate::model::{Blocker, Ticket};
    use std::collections::HashSet;

    fn t(id: &str, status: &str, blockers: &[(&str, &str)]) -> Ticket {
        Ticket {
            archived_at: None,
            available: false,
            blocked: !blockers.is_empty(),
            blocking_decisions: vec![],
            blocked_by: blockers
                .iter()
                .map(|(b, s)| Blocker {
                    id: b.to_string(),
                    status: s.to_string(),
                    title: format!("title {b}"),
                    worktree: None,
                })
                .collect(),
            claim_touched_at: None,
            claimed_by: None,
            created_at: String::new(),
            criteria: Default::default(),
            done_at: None,
            for_who: "agent".into(),
            id: id.into(),
            parent: None,
            project: Default::default(),
            status: status.into(),
            subtasks: vec![],
            title: format!("title {id}"),
            updated_at: String::new(),
            worktree: None,
        }
    }

    fn streams(tickets: Vec<Ticket>, agents: Option<usize>) -> Streams {
        let list = ListResult { tickets };
        let g = graph::build(&list).unwrap();
        build(&list, &g, agents).unwrap()
    }

    /// Every open ticket appears exactly once, and for every direct edge the
    /// blocked end sits later in the same batch or the edge is listed as a
    /// stall. Additionally, no ticket is placed before an active ticket in the
    /// same batch unless it transitively blocks that active ticket.
    fn assert_postcondition(s: &Streams, tickets: &[Ticket]) {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut pos: HashMap<&str, (usize, usize)> = HashMap::new();
        for st in &s.streams {
            for (i, it) in st.items.iter().enumerate() {
                assert!(seen.insert(it.id.as_str()), "{} twice", it.id);
                pos.insert(it.id.as_str(), (st.batch, i));
            }
        }
        let open: Vec<&str> = tickets
            .iter()
            .filter(|t| Status::is_open(&t.status))
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(seen.len(), open.len(), "{:?}", s.streams);
        for t in tickets {
            if !Status::is_open(&t.status) {
                continue;
            }
            for b in &t.blocked_by {
                if !Status::is_open(&b.status) {
                    continue;
                }
                let (Some(&(fb, fi)), Some(&(tb, ti))) =
                    (pos.get(b.id.as_str()), pos.get(t.id.as_str()))
                else {
                    continue; // blocker outside S: an external wait
                };
                if fb == tb {
                    assert!(fi < ti, "{} must precede {} in batch {fb}", b.id, t.id);
                } else {
                    assert!(
                        s.stalls
                            .iter()
                            .any(|x| x.blocked == t.id && x.blocker == b.id),
                        "cross-batch edge {} -> {} missing from stalls",
                        b.id,
                        t.id
                    );
                }
            }
        }
        // Active anchoring: within each batch, no item may precede an active
        // ticket unless it transitively blocks that active ticket.
        for st in &s.streams {
            for (p, it) in st.items.iter().enumerate() {
                if it.status != "active" {
                    continue;
                }
                for (q, earlier) in st.items.iter().enumerate().take(p) {
                    assert!(
                        transitively_blocks(tickets, &earlier.id, &it.id),
                        "{} (pos {}) does not transitively block active {} (pos {}) in batch {}",
                        earlier.id,
                        q,
                        it.id,
                        p,
                        st.batch
                    );
                }
            }
        }
    }

    /// Does `blocker_id` transitively block `blocked_id`? Follow blocked_by
    /// links from `blocked_id` backwards; if we reach `blocker_id`, yes.
    fn transitively_blocks(tickets: &[Ticket], blocker_id: &str, blocked_id: &str) -> bool {
        use std::collections::VecDeque;
        let by_id: HashMap<&str, &Ticket> = tickets.iter().map(|t| (t.id.as_str(), t)).collect();
        let mut visited: HashSet<&str> = HashSet::new();
        let mut queue: VecDeque<&str> = VecDeque::new();
        queue.push_back(blocked_id);
        visited.insert(blocked_id);
        while let Some(cur) = queue.pop_front() {
            if cur == blocker_id {
                return true;
            }
            if let Some(t) = by_id.get(cur) {
                for b in &t.blocked_by {
                    if Status::is_open(&b.status) && visited.insert(b.id.as_str()) {
                        queue.push_back(b.id.as_str());
                    }
                }
            }
        }
        false
    }

    fn ids(s: &Streams) -> Vec<String> {
        s.streams
            .iter()
            .flat_map(|st| st.items.iter().map(|i| i.id.clone()))
            .collect()
    }

    #[test]
    fn single_chain_has_width_one() {
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[("A", "ready")]),
            t("C", "ready", &[("B", "ready")]),
        ];
        let s = streams(tickets.clone(), None);
        assert_eq!(s.width, 1);
        assert_eq!(s.streams.len(), 1);
        assert_eq!(ids(&s), ["A", "B", "C"]);
        assert!(s.stalls.is_empty());
        assert_postcondition(&s, &tickets);
    }

    #[test]
    fn antichain_has_width_n() {
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[]),
            t("C", "ready", &[]),
        ];
        let s = streams(tickets.clone(), None);
        assert_eq!(s.width, 3);
        assert_eq!(s.streams.len(), 3);
        assert_postcondition(&s, &tickets);
    }

    #[test]
    fn empty_input_yields_nothing() {
        let s = streams(vec![], None);
        assert_eq!(s.width, 0);
        assert!(s.streams.is_empty());
        assert!(s.stalls.is_empty());
    }

    #[test]
    fn diamond_closure_beats_direct_edges() {
        // D needs B and C; both need A. Matching on direct edges alone would
        // give 3 batches; the transitive closure gives 2 (A -> D, then B or C).
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[("A", "ready")]),
            t("C", "ready", &[("A", "ready")]),
            t("D", "ready", &[("B", "ready"), ("C", "ready")]),
        ];
        let s = streams(tickets.clone(), None);
        assert_eq!(s.width, 2, "{s:?}");
        assert_eq!(s.streams.len(), 2);
        assert_postcondition(&s, &tickets);
    }

    #[test]
    fn total_order_is_one_batch_regardless_of_agents() {
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[("A", "ready")]),
            t("C", "ready", &[("B", "ready")]),
            t("D", "ready", &[("C", "ready")]),
        ];
        for k in 1..=4 {
            let s = streams(tickets.clone(), Some(k));
            assert_eq!(s.streams.len(), 1, "k={k}");
            assert_eq!(ids(&s), ["A", "B", "C", "D"], "k={k}");
            assert!(s.stalls.is_empty(), "k={k}");
            assert_postcondition(&s, &tickets);
        }
    }

    #[test]
    fn active_ticket_stays_a_chain_head() {
        // A -> B(active): the matcher would happily append B behind A;
        // anchoring keeps B a head, so the plan costs one extra batch.
        let tickets = vec![t("A", "ready", &[]), t("B", "active", &[("A", "ready")])];
        let s = streams(tickets.clone(), None);
        assert_eq!(s.width, 1);
        assert_eq!(s.streams.len(), 2);
        assert_eq!(s.streams[0].items[0].id, "B", "the active chain leads");
        assert_eq!(s.stalls.len(), 1);
        assert_eq!(s.stalls[0].blocker, "A");
        assert_eq!(s.stalls[0].blocked, "B");
        assert_postcondition(&s, &tickets);
        // With agents=1, both chains merge into one bin; A must still come
        // before B (it blocks B transitively).
        let s1 = streams(tickets.clone(), Some(1));
        assert_eq!(ids(&s1), ["A", "B"]);
        assert_postcondition(&s1, &tickets);
    }

    #[test]
    fn active_ticket_not_preceded_by_unrelated_work_in_merged_bin() {
        // The four-ticket repro: LOCAL-1 ready, LOCAL-2 ready unconnected,
        // LOCAL-3 ready blocked by LOCAL-1, LOCAL-4 active blocked by LOCAL-3.
        // With --agents 1 all merge into one bin. Expected order:
        // [LOCAL-1, LOCAL-3, LOCAL-4, LOCAL-2] - nothing unrelated before the
        // active ticket unless it transitively blocks it.
        let tickets = vec![
            t("LOCAL-1", "ready", &[]),
            t("LOCAL-2", "ready", &[]),
            t("LOCAL-3", "ready", &[("LOCAL-1", "ready")]),
            t("LOCAL-4", "active", &[("LOCAL-3", "ready")]),
        ];
        let s = streams(tickets.clone(), Some(1));
        assert_eq!(
            ids(&s),
            ["LOCAL-1", "LOCAL-3", "LOCAL-4", "LOCAL-2"],
            "unrelated LOCAL-2 must not precede active LOCAL-4"
        );
        assert_postcondition(&s, &tickets);
    }

    #[test]
    fn settling_a_blocker_drops_it_from_the_plan() {
        let tickets = vec![t("A", "done", &[]), t("B", "ready", &[("A", "done")])];
        let s = streams(tickets.clone(), None);
        assert_eq!(s.width, 1);
        assert_eq!(ids(&s), ["B"]);
        assert!(s.stalls.is_empty());
        assert!(!s.streams[0].guess);
    }

    #[test]
    fn external_blocker_marks_its_batch_a_guess() {
        // X is an open blocker outside the listed set: the wait is unknown, so
        // the batch carrying B is a guess.
        let list = ListResult {
            tickets: vec![t("B", "ready", &[("X", "ready")])],
        };
        let g = graph::build(&list).unwrap();
        let s = build(&list, &g, None).unwrap();
        assert!(s.streams[0].guess);
        assert_eq!(ids(&s), ["B"]);
    }

    #[test]
    fn agents_below_width_packs_every_chain_once() {
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[]),
            t("C", "ready", &[]),
            t("D", "ready", &[]),
        ];
        let s = streams(tickets.clone(), Some(2));
        assert_eq!(s.streams.len(), 2);
        assert_eq!(s.streams[0].items.len(), 2);
        assert_eq!(s.streams[1].items.len(), 2);
        assert_postcondition(&s, &tickets);
    }

    #[test]
    fn packing_never_puts_a_successor_before_its_predecessor_in_a_bin() {
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[("A", "ready")]),
            t("C", "ready", &[]),
            t("D", "ready", &[("C", "ready")]),
            t("E", "ready", &[("A", "ready"), ("C", "ready")]),
        ];
        for k in 1..=3 {
            let s = streams(tickets.clone(), Some(k));
            assert!(s.streams.len() <= 3, "k={k}");
            assert_postcondition(&s, &tickets);
        }
    }

    #[test]
    fn width_matches_min_batches_on_hand_built_dags() {
        // Two chains sharing a root: {L1, L2} is the widest antichain.
        let tickets = vec![
            t("R", "ready", &[]),
            t("L1", "ready", &[("R", "ready")]),
            t("M1", "ready", &[("L1", "ready")]),
            t("L2", "ready", &[("R", "ready")]),
            t("M2", "ready", &[("L2", "ready")]),
        ];
        let s = streams(tickets.clone(), None);
        assert_eq!(s.width, 2);
        assert_postcondition(&s, &tickets);
    }

    #[test]
    fn cycles_surface_the_graph_error() {
        let list = ListResult {
            tickets: vec![
                t("A", "ready", &[("B", "ready")]),
                t("B", "ready", &[("A", "ready")]),
            ],
        };
        assert!(graph::build(&list).is_err());
    }

    #[test]
    fn renders_all_sections() {
        let tickets = vec![
            t("A", "ready", &[]),
            t("B", "ready", &[("A", "ready")]),
            t("C", "ready", &[("A", "ready")]),
        ];
        let s = streams(tickets, None);
        let text = render_text(&s, true, false);
        assert!(text.contains("width: 2"), "{text}");
        assert!(text.contains("stream 1"), "{text}");
        assert!(text.contains("waits on"), "{text}");
        assert!(text.contains("scree start A"), "{text}");
        assert!(text.contains("Dependencies only"), "{text}");
    }

    #[test]
    fn claim_commands_respect_status() {
        // A draft, a ready and an active ticket in one stream.
        let tickets = vec![
            t("DRAFT-1", "draft", &[]),
            t("READY-1", "ready", &[]),
            t("ACTIVE-1", "active", &[]),
        ];
        let s = streams(tickets, Some(1));
        let text = render_text(&s, true, false);

        // Draft: preceded by scree ready, then scree start.
        assert!(
            text.contains("scree ready DRAFT-1\nscree start DRAFT-1"),
            "draft should have ready before start:\n{text}"
        );
        // Ready: just scree start.
        assert!(
            text.contains("scree start READY-1"),
            "ready should have start command:\n{text}"
        );
        // Active: a comment, not a command.
        assert!(
            text.contains("# ACTIVE-1 already active"),
            "active should emit a comment:\n{text}"
        );
        assert!(
            !text.contains("scree start ACTIVE-1"),
            "active should NOT have a start command:\n{text}"
        );
    }
}
