use crate::{Atlas, AtlasError, Result, Viewer, checked_text, new_id};
use atlas_domain::*;
use atlas_storage::BoardChange;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

const MAX_ITEMS_PER_CHANGE: usize = 500;

/// One set of changes, applied together. Undo sends the reverse set.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BoardPatch {
    pub nodes: Vec<BoardNode>,
    pub edges: Vec<BoardEdge>,
    pub delete_nodes: Vec<String>,
    pub delete_edges: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct NodeView {
    #[serde(flatten)]
    pub node: BoardNode,
    /// The newest revision of the pinned record.
    pub latest_revision: Option<u32>,
    /// The provider changed the record after it was pinned.
    pub outdated: bool,
    pub withdrawn: bool,
    /// The card repeats something the reader may not see, so only its place on the board is told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_shared: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct BoardView {
    pub board: Board,
    pub nodes: Vec<NodeView>,
    pub edges: Vec<BoardEdge>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Operand {
    pub record_id: String,
    pub revision: u32,
    pub title: String,
    pub value: f64,
    pub event_time: Timestamp,
    pub source_id: String,
}

/// A calculation that anyone can repeat from the named revisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Comparison {
    /// `value` or the name of an attribute such as `depth_km`.
    pub field: String,
    pub unit: Option<String>,
    pub left: Operand,
    pub right: Operand,
    /// Left minus right.
    pub difference: f64,
    /// Left divided by right; `null` if right is zero.
    pub ratio: Option<f64>,
    pub distance_km: Option<f64>,
    /// Left event time minus right event time.
    pub time_apart_secs: i64,
    pub formula: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Json,
    Markdown,
    Geojson,
}

fn node_type_of(kind: &str) -> NodeType {
    match kind {
        kinds::WATER_LEVEL => NodeType::Measurement,
        kinds::WATER_FORECAST | kinds::UV_INDEX => NodeType::Forecast,
        kinds::WEATHER => NodeType::WeatherEvent,
        kinds::SATELLITE_SCENE => NodeType::SatelliteImage,
        kinds::FLIGHT | "airport_activity" | kinds::ROAD_CLOSURE => NodeType::TransportationEvent,
        _ => NodeType::PublicEvent,
    }
}

fn unit_of(r: &Record, field: &str) -> Option<String> {
    if field == "value" {
        return r.unit.clone();
    }
    // Attribute names end in their unit, as in `depth_km`.
    let suffix = field.rsplit_once('_')?.1;
    [("km", "km"), ("deg", "°"), ("s", "s"), ("minutes", "min"), ("percentage", "%"), ("m", "m")]
        .iter()
        .find(|(s, _)| *s == suffix)
        .map(|(_, u)| (*u).to_owned())
}

fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

impl Atlas {
    pub fn boards(&self) -> Result<Vec<Board>> {
        Ok(self.0.db.boards()?)
    }

    pub fn create_board(&self, title: &str, description: &str, actor: &str) -> Result<Board> {
        let now = self.now();
        let board = Board {
            id: new_id("board"),
            title: checked_text("the title", title, 160)?,
            description: description.trim().chars().take(4000).collect(),
            created_at: now,
            updated_at: now,
        };
        self.0.db.put_board(&board)?;
        self.log_research(&board.id, actor, "create_board", format!("Board “{}” created", board.title));
        Ok(board)
    }

    pub fn update_board(&self, id: &str, title: &str, description: &str) -> Result<Board> {
        let old = self.0.db.board(id)?.board;
        let board = Board {
            title: checked_text("the title", title, 160)?,
            description: description.trim().chars().take(4000).collect(),
            updated_at: self.now(),
            ..old
        };
        self.0.db.put_board(&board)?;
        Ok(board)
    }

    pub fn delete_board(&self, id: &str, actor: &str) -> Result<()> {
        let title = self.0.db.board(id)?.board.title;
        if self.0.db.missions()?.iter().any(|m| m.board_id == id && !m.state.is_final()) {
            return Err(AtlasError::Conflict("a running mission writes to this board; cancel it first".into()));
        }
        self.0.db.delete_board(id)?;
        self.log_research(id, actor, "delete_board", format!("Board “{title}” deleted"));
        Ok(())
    }

    fn log_research(&self, project: &str, actor: &str, operation: &str, message: String) {
        self.log_derived(project, actor, operation, message, &[]);
    }

    /// For messages that repeat something from these sources.
    pub(crate) fn log_derived(&self, project: &str, actor: &str, operation: &str, message: String, sources: &[String]) {
        let mut a = Activity::new(Stream::Research, actor, operation, message, self.now());
        a.project_id = Some(project.to_owned());
        a.derived_from = sources.to_vec();
        self.log(vec![a]);
    }

    /// The card as `viewer` may see it, or `None` if it repeats something they may not.
    pub(crate) fn card_for(&self, viewer: &Viewer, node: &BoardNode) -> Option<BoardNode> {
        // The operator keeps what was pinned, even after its source was removed.
        if viewer.is_operator() {
            return Some(node.clone());
        }
        let mut node = node.clone();
        if let Some(r) = node.record.take() {
            let d = self.check(viewer, &r.source_id).ok()?;
            node.record = Some(viewer.project(&d.policy, r).ok()?);
        } else if node.source_id.as_ref().is_some_and(|s| !self.may_see(viewer, s)) {
            return None;
        }
        if node.node_type == NodeType::Calculation
            && let Ok(c) = serde_json::from_value::<Comparison>(node.data.clone())
            && ![&c.left, &c.right].iter().all(|o| self.may_see_field(viewer, &o.source_id, &c.field))
        {
            return None;
        }
        node.derived_from.iter().all(|s| self.may_see_field(viewer, s, "value")).then_some(node)
    }

    /// Refuses a calculation with numbers the viewer could not read directly.
    fn check_operand(&self, viewer: &Viewer, id: &str, field: &str) -> Result<()> {
        let r = self.record(viewer, id)?;
        let visible = if field == "value" { r.record.value.is_some() } else { r.record.attributes.contains_key(field) };
        if visible { Ok(()) } else { Err(AtlasError::Invalid(format!("“{}” has no field {field}", r.record.title))) }
    }

    pub fn board(&self, viewer: &Viewer, id: &str) -> Result<BoardView> {
        if !viewer.boards {
            return Err(AtlasError::Forbidden("boards are not shared with this client".into()));
        }
        let c = self.0.db.board(id)?;
        let mut nodes = Vec::new();
        let mut hidden = BTreeSet::new();
        for original in c.nodes {
            let (mut latest_revision, mut withdrawn) = (None, false);
            if let Some(rid) = &original.record_id {
                // A pinned revision outlives the retention period of its source.
                if let Ok(hit) = self.0.db.record(rid) {
                    latest_revision = Some(hit.revision);
                    withdrawn = hit.record.status == RecordStatus::Withdrawn;
                }
            }
            // The card stays, its contents follow the policy of every source behind it.
            let node = self.card_for(viewer, &original).unwrap_or_else(|| {
                hidden.insert(original.id.clone());
                BoardNode { title: NOT_SHARED.into(), body: String::new(), record: None, data: Value::Null, ..original }
            });
            let outdated = matches!((latest_revision, node.record_revision), (Some(l), Some(p)) if l > p);
            let not_shared = hidden.contains(&node.id);
            nodes.push(NodeView { node, latest_revision, outdated, withdrawn, not_shared });
        }
        let mut edges = c.edges;
        for e in edges.iter_mut().filter(|e| hidden.contains(&e.from) || hidden.contains(&e.to)) {
            // The reason of a connection often repeats numbers from both ends.
            (e.justification, e.source, e.uncertainty) = (NOT_SHARED.into(), None, None);
        }
        Ok(BoardView { board: c.board, nodes, edges })
    }

    /// Applies changes from the interface. Whatever a card says about its origin is decided here:
    /// record contents come from the database and calculations are repeated.
    pub fn change_board(&self, viewer: &Viewer, id: &str, patch: BoardPatch, actor: &str) -> Result<()> {
        if patch.nodes.len() + patch.edges.len() + patch.delete_nodes.len() + patch.delete_edges.len() > MAX_ITEMS_PER_CHANGE {
            return Err(AtlasError::Invalid(format!("more than {MAX_ITEMS_PER_CHANGE} changes at once")));
        }
        let now = self.now();
        let existing = self.0.db.board(id)?;
        // What was removed counts as known, so that undoing a removal brings back the original.
        let (removed_nodes, removed_edges) = self.0.db.removed_from_board(id)?;
        let old_nodes: BTreeMap<_, _> = removed_nodes.into_iter().chain(existing.nodes).map(|n| (n.id.clone(), n)).collect();
        let old_edges: BTreeMap<_, _> = removed_edges.into_iter().chain(existing.edges).map(|e| (e.id.clone(), e)).collect();
        let mut nodes = Vec::new();
        for n in patch.nodes {
            nodes.push(self.accept_node(viewer, id, n, &old_nodes, actor, now)?);
        }
        let parents: BTreeMap<&str, Option<&str>> =
            old_nodes.values().chain(&nodes).map(|n| (n.id.as_str(), n.parent_id.as_deref())).collect();
        for n in &nodes {
            let mut seen = vec![n.id.as_str()];
            let mut at = n.parent_id.as_deref();
            while let Some(p) = at {
                if seen.contains(&p) {
                    return Err(AtlasError::Invalid("a group cannot contain itself".into()));
                }
                seen.push(p);
                at = *parents.get(p).ok_or_else(|| AtlasError::NotFound(format!("group {p}")))?;
            }
        }
        let mut edges = Vec::new();
        for e in patch.edges {
            if e.from == e.to {
                return Err(AtlasError::Invalid("a card cannot be connected to itself".into()));
            }
            let old = old_edges.get(&e.id);
            let given = |s: EvidenceStatus| matches!(s, EvidenceStatus::Computed | EvidenceStatus::Verified);
            let computed = given(e.status);
            if let Some(o) = old {
                let hidden = |id: &String| old_nodes.get(id).is_some_and(|n| self.card_for(viewer, n).is_none());
                // What the application stated stays as it was stated: with other ends or another
                // reason it would be a new claim. And whoever may not see a card sends back a
                // placeholder instead of the reason.
                if computed && o.status == e.status || hidden(&o.from) || hidden(&o.to) {
                    edges.push(o.clone());
                    continue;
                }
            }
            // "Verified" and "computed" are given by the application, never claimed.
            if computed && old.is_none_or(|o| o.status != e.status) {
                if !self.edge_is_computed(&e, &nodes, &old_nodes) {
                    return Err(AtlasError::Invalid("only the application can mark a connection as computed or verified".into()));
                }
                // The words come from the application as well, whatever was sent.
                let (status, reason) = match e.relation {
                    Relation::CalculatedFrom => (EvidenceStatus::Computed, "Operand of the calculation"),
                    _ => (EvidenceStatus::Verified, "Retrieved from this source"),
                };
                let (justification, source, uncertainty) = (reason.to_owned(), None, None);
                edges.push(BoardEdge {
                    board_id: id.to_owned(),
                    status,
                    justification,
                    source,
                    uncertainty,
                    created_by: actor.to_owned(),
                    created_at: now,
                    ..e
                });
                continue;
            }
            edges.push(BoardEdge {
                board_id: id.to_owned(),
                justification: checked_text("the reason", &e.justification, 2000)?,
                // A statement of the application that somebody changed is theirs from now on.
                created_by: old.filter(|o| !given(o.status)).map_or_else(|| actor.to_owned(), |o| o.created_by.clone()),
                created_at: old.map_or(now, |o| o.created_at),
                ..e
            });
        }
        let change = BoardChange {
            board_id: id,
            delete_nodes: &patch.delete_nodes,
            delete_edges: &patch.delete_edges,
            nodes: &nodes,
            edges: &edges,
        };
        Ok(self.0.db.change_board(&change, now)?)
    }

    fn edge_is_computed(&self, e: &BoardEdge, new: &[BoardNode], old: &BTreeMap<String, BoardNode>) -> bool {
        let node = |id: &str| new.iter().find(|n| n.id == id).or_else(|| old.get(id));
        let (Some(from), Some(to)) = (node(&e.from), node(&e.to)) else { return false };
        match e.relation {
            Relation::CalculatedFrom => {
                from.node_type == NodeType::Calculation
                    && to.record_id.as_ref().is_some_and(|r| from.data.to_string().contains(&json!(r).to_string()))
            }
            Relation::OriginatesFrom => to.node_type == NodeType::DataSource && to.source_id.is_some() && to.source_id == from.source_id,
            _ => false,
        }
    }

    fn accept_node(
        &self,
        viewer: &Viewer,
        board: &str,
        n: BoardNode,
        old: &BTreeMap<String, BoardNode>,
        actor: &str,
        now: Timestamp,
    ) -> Result<BoardNode> {
        if !(n.x.is_finite() && n.y.is_finite()) {
            return Err(AtlasError::Invalid("the position is not a number".into()));
        }
        let title = checked_text("the title", &n.title, 300)?;
        let body: String = n.body.chars().take(20_000).collect();
        if let Some(o) = old.get(&n.id) {
            // Only what a person may edit is taken over.
            let shown = self.card_for(viewer, o).is_some();
            // The words of an agent stay its own.
            let agent = o.created_by.starts_with("agent:") && o.record_id.is_none();
            let calculated = o.node_type == NodeType::Calculation;
            let own = shown && !agent && o.record_id.is_none() && !calculated && o.node_type != NodeType::DataSource;
            return Ok(BoardNode {
                title: if own { title } else { o.title.clone() },
                // Who cannot see a remark sends it back empty.
                body: if shown && !agent && o.node_type != NodeType::DataSource { body } else { o.body.clone() },
                x: n.x,
                y: n.y,
                width: n.width,
                height: n.height,
                parent_id: n.parent_id,
                class: if own && human(n.class) { n.class } else { o.class },
                node_type: if own && plain(n.node_type) { n.node_type } else { o.node_type },
                data: if own { n.data } else { o.data.clone() },
                updated_at: now,
                ..o.clone()
            });
        }
        let mut node = BoardNode {
            board_id: board.to_owned(),
            title,
            body,
            created_at: now,
            updated_at: now,
            created_by: actor.to_owned(),
            record: None,
            derived_from: vec![],
            ..n
        };
        if let Some(rid) = node.record_id.clone() {
            self.record(viewer, &rid)?;
            let (record, revision) = self.revision_of(&rid, node.record_revision)?;
            node.node_type = node_type_of(&record.kind);
            node.class = if matches!(node.node_type, NodeType::Measurement | NodeType::PublicEvent) {
                EvidenceClass::Observation
            } else {
                EvidenceClass::OriginalEvidence
            };
            node.title = record.title.clone();
            node.source_id = Some(record.source_id.clone());
            node.record_revision = Some(revision);
            node.record = Some(record);
        } else if node.node_type == NodeType::Calculation {
            let given: Comparison = serde_json::from_value(node.data.clone())
                .map_err(|_| AtlasError::Invalid("this is not a calculation the application can repeat".into()))?;
            for o in [&given.left, &given.right] {
                self.check_operand(viewer, &o.record_id, &given.field)?;
            }
            let again = self.calculate(
                (&given.left.record_id, Some(given.left.revision)),
                (&given.right.record_id, Some(given.right.revision)),
                &given.field,
            )?;
            node.derived_from = sources_of(&again);
            node.data = serde_json::to_value(again).map_err(|e| AtlasError::Internal(e.to_string()))?;
            node.class = EvidenceClass::Calculation;
        } else if node.node_type == NodeType::DataSource {
            let d = self.check(viewer, node.source_id.as_deref().unwrap_or_default())?;
            node.title = d.name;
            node.class = EvidenceClass::OriginalEvidence;
        } else if !plain(node.node_type) || !(human(node.class) || node.class == EvidenceClass::ModelExplanation) {
            return Err(AtlasError::Invalid("a card without a stored record cannot be presented as evidence".into()));
        } else {
            node.source_id = None;
            node.record_revision = None;
        }
        Ok(node)
    }

    fn revision_of(&self, id: &str, revision: Option<u32>) -> Result<(Record, u32)> {
        let hit = self.0.db.record(id)?;
        if revision.is_none_or(|r| r == hit.revision) {
            return Ok((hit.record, hit.revision));
        }
        let all = self.0.db.revisions(id)?;
        let found = all.into_iter().find(|r| Some(r.revision) == revision);
        found.map(|r| (r.record, r.revision)).ok_or_else(|| AtlasError::NotFound(format!("this revision of {id}")))
    }

    /// Pins a record as it is now, together with the source it comes from.
    pub fn pin_record(&self, viewer: &Viewer, board: &str, record_id: &str, at: [f64; 2], actor: &str) -> Result<BoardNode> {
        // Pinning copies the record, so the right to read it is needed as well.
        self.record(viewer, record_id)?;
        let content = self.0.db.board(board)?;
        let (record, revision) = self.revision_of(record_id, None)?;
        if let Some(n) = content.nodes.iter().find(|n| n.record_id.as_deref() == Some(record_id) && n.record_revision == Some(revision)) {
            return Ok(n.clone()); // Pinned already.
        }
        let now = self.now();
        let blank = |node_type, title: &str, [x, y]: [f64; 2]| BoardNode {
            id: new_id("card"),
            board_id: board.to_owned(),
            node_type,
            class: EvidenceClass::Annotation,
            title: title.to_owned(),
            body: String::new(),
            x,
            y,
            width: None,
            height: None,
            parent_id: None,
            record_id: None,
            record_revision: None,
            record: None,
            source_id: None,
            derived_from: vec![],
            data: Value::Null,
            created_by: actor.to_owned(),
            created_at: now,
            updated_at: now,
        };
        let card = BoardNode {
            record_id: Some(record_id.to_owned()),
            record_revision: Some(revision),
            ..blank(node_type_of(&record.kind), &record.title, at)
        };
        let card = self.accept_node(viewer, board, card, &BTreeMap::new(), actor, now)?;
        let source = content.nodes.iter().find(|n| n.node_type == NodeType::DataSource && n.source_id == card.source_id).cloned();
        let mut nodes = vec![card.clone()];
        let source = match source {
            Some(s) => s,
            None => {
                let d = self.descriptor(&record.source_id)?;
                let s = BoardNode {
                    source_id: Some(d.id.clone()),
                    class: EvidenceClass::OriginalEvidence,
                    body: d.license.attribution,
                    ..blank(NodeType::DataSource, &d.name, [at[0], at[1] - 190.0])
                };
                nodes.push(s.clone());
                s
            }
        };
        let mut edges = vec![edge(
            board,
            &card.id,
            &source.id,
            Relation::OriginatesFrom,
            EvidenceStatus::Verified,
            format!("Retrieved from {} at {}", source.title, record.retrieved_at.format("%Y-%m-%d %H:%M UTC")),
            actor,
            now,
        )];
        edges[0].record_revision = Some(revision);
        // An earlier pin of the same record stays and is linked as its predecessor.
        if let Some(earlier) = content.nodes.iter().filter(|n| n.record_id.as_deref() == Some(record_id)).max_by_key(|n| n.record_revision)
        {
            let mut e = edge(
                board,
                &card.id,
                &earlier.id,
                Relation::Updates,
                EvidenceStatus::Unconfirmed,
                format!("Revision {revision} replaces revision {}", earlier.record_revision.unwrap_or(0)),
                actor,
                now,
            );
            e.record_revision = Some(revision);
            edges.push(e);
        }
        self.0.db.put_board_items(&nodes, &edges, now)?;
        self.log_derived(
            board,
            actor,
            "pin",
            format!("Pinned “{}” (revision {revision})", card.title),
            std::slice::from_ref(&record.source_id),
        );
        Ok(card)
    }

    pub(crate) fn calculate(&self, left: (&str, Option<u32>), right: (&str, Option<u32>), field: &str) -> Result<Comparison> {
        if left.0 == right.0 && left.1 == right.1 {
            return Err(AtlasError::Invalid("choose two different cards".into()));
        }
        let (a, ra) = self.revision_of(left.0, left.1)?;
        let (b, rb) = self.revision_of(right.0, right.1)?;
        let value = |r: &Record| if field == "value" { r.value } else { r.attributes.get(field).and_then(Value::as_f64) };
        let need = |r: &Record| value(r).ok_or_else(|| AtlasError::Invalid(format!("“{}” has no numeric field {field}", r.title)));
        let (x, y) = (need(&a)?, need(&b)?);
        let unit = unit_of(&a, field);
        if field == "value" && (a.unit != b.unit || a.kind != b.kind) {
            return Err(AtlasError::Invalid(format!(
                "a {} in {} cannot be compared with a {} in {}",
                a.kind,
                a.unit.as_deref().unwrap_or("no unit"),
                b.kind,
                b.unit.as_deref().unwrap_or("no unit")
            )));
        }
        let operand = |r: &Record, revision, value| Operand {
            record_id: r.id.clone(),
            revision,
            title: r.title.clone(),
            value,
            event_time: r.event_time,
            source_id: r.source_id.clone(),
        };
        let position = |r: &Record| r.geometry.as_ref().map(Geometry::center);
        let u = unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
        let difference = round(x - y);
        Ok(Comparison {
            field: field.to_owned(),
            difference,
            ratio: (y != 0.0).then(|| round(x / y)),
            distance_km: position(&a).zip(position(&b)).map(|(p, q)| (haversine_km(p, q) * 10.0).round() / 10.0),
            time_apart_secs: (a.event_time - b.event_time).num_seconds(),
            formula: format!("{x}{u} − {y}{u} = {difference}{u}"),
            left: operand(&a, ra, x),
            right: operand(&b, rb, y),
            unit,
        })
    }

    pub fn compare_records(&self, viewer: &Viewer, left: &str, right: &str, field: &str) -> Result<Comparison> {
        for id in [left, right] {
            self.check_operand(viewer, id, field)?;
        }
        self.calculate((left, None), (right, None), field)
    }

    /// Adds a calculation card that is linked to both of its inputs.
    pub fn compare_cards(&self, viewer: &Viewer, board: &str, left: &str, right: &str, field: &str, actor: &str) -> Result<BoardNode> {
        let content = self.0.db.board(board)?;
        let card = |id: &str| {
            let n = content.nodes.iter().find(|n| n.id == id).ok_or_else(|| AtlasError::NotFound("card".into()))?;
            let r = n.record_id.as_deref().ok_or_else(|| AtlasError::Invalid(format!("“{}” is not a pinned record", n.title)))?;
            Ok::<_, AtlasError>((n, r, n.record_revision))
        };
        let (l, r) = (card(left)?, card(right)?);
        for id in [l.1, r.1] {
            self.check_operand(viewer, id, field)?;
        }
        let c = self.calculate((l.1, l.2), (r.1, r.2), field)?;
        let now = self.now();
        let label = field.trim_end_matches("_km").replace('_', " ");
        let sign = if c.difference > 0.0 { "+" } else { "" };
        let node = BoardNode {
            id: new_id("card"),
            board_id: board.to_owned(),
            node_type: NodeType::Calculation,
            class: EvidenceClass::Calculation,
            title: format!(
                "Difference in {label}: {sign}{}{}",
                c.difference,
                c.unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default()
            ),
            body: String::new(),
            x: (l.0.x + r.0.x) / 2.0,
            y: l.0.y.max(r.0.y) + 230.0,
            width: None,
            height: None,
            parent_id: None,
            record_id: None,
            record_revision: None,
            record: None,
            source_id: None,
            derived_from: sources_of(&c),
            data: serde_json::to_value(&c).map_err(|e| AtlasError::Internal(e.to_string()))?,
            created_by: "tool:compare".into(),
            created_at: now,
            updated_at: now,
        };
        let input = |n: &BoardNode, side: &str| {
            let mut e = edge(
                board,
                &node.id,
                &n.id,
                Relation::CalculatedFrom,
                EvidenceStatus::Computed,
                format!("{side} operand: {}", c.formula),
                "tool:compare",
                now,
            );
            e.record_revision = n.record_revision;
            e
        };
        self.0.db.put_board_items(std::slice::from_ref(&node), &[input(l.0, "First"), input(r.0, "Second")], now)?;
        self.log_derived(board, actor, "compare", format!("{} · {}", node.title, c.formula), &node.derived_from);
        Ok(node)
    }

    pub fn export_board(&self, viewer: &Viewer, id: &str, format: ExportFormat) -> Result<String> {
        // Exports leave the installation, so each source has to agree.
        let v = self.board(&viewer.passing_to(Audience::Export), id)?;
        let used = v.nodes.iter().filter(|n| !n.not_shared).flat_map(|n| n.node.source_id.iter().chain(&n.node.derived_from));
        let used = self.attribution(used.cloned());
        let pretty = |v: &Value| serde_json::to_string_pretty(v).map_err(|e| AtlasError::Internal(e.to_string()));
        match format {
            ExportFormat::Json => pretty(&json!({"format": "atlas-board/1", "exported_at": self.now(), "board": v, "attribution": used})),
            ExportFormat::Geojson => {
                let features: Vec<_> = v
                    .nodes
                    .iter()
                    .filter_map(|n| Some((n, n.node.record.as_ref()?)))
                    .filter_map(|(n, r)| Some(json!({"type": "Feature", "id": r.id, "geometry": r.geometry.as_ref()?, "properties": {
                        "title": r.title, "kind": r.kind, "value": r.value, "unit": r.unit, "event_time": r.event_time, "revision": n.node.record_revision, "source_id": r.source_id, "url": r.url}})))
                    .collect();
                pretty(&json!({"type": "FeatureCollection", "features": features, "attribution": used}))
            }
            ExportFormat::Markdown => Ok(markdown(&v, &used, self.now())),
        }
    }
}

const NOT_SHARED: &str = "Content not shared";

fn sources_of(c: &Comparison) -> Vec<String> {
    let both: BTreeSet<_> = [&c.left, &c.right].map(|o| o.source_id.clone()).into();
    both.into_iter().collect()
}

/// Classes a person may give to their own cards.
fn human(c: EvidenceClass) -> bool {
    matches!(c, EvidenceClass::HumanHypothesis | EvidenceClass::Annotation | EvidenceClass::VerifiedConclusion)
}

/// Card types that make no claim about stored data.
fn plain(t: NodeType) -> bool {
    use NodeType::*;
    matches!(t, Location | Document | Announcement | Question | Hypothesis | Counterevidence | Finding | OpenQuestion | Note | Group)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn edge(
    board: &str,
    from: &str,
    to: &str,
    relation: Relation,
    status: EvidenceStatus,
    justification: String,
    by: &str,
    at: Timestamp,
) -> BoardEdge {
    BoardEdge {
        id: new_id("link"),
        board_id: board.to_owned(),
        from: from.to_owned(),
        to: to.to_owned(),
        relation,
        status,
        justification,
        source: None,
        record_revision: None,
        uncertainty: None,
        created_by: by.to_owned(),
        created_at: at,
    }
}

fn markdown(v: &BoardView, used: &[crate::Attribution], now: Timestamp) -> String {
    let name = |t: &dyn erased::Tag| t.tag();
    let mut s = format!("# {}\n\n{}\n\nExported {}\n\n## Cards\n", v.board.title, v.board.description, now.format("%Y-%m-%d %H:%M UTC"));
    for n in v.nodes.iter().filter(|n| n.node.node_type != NodeType::Group) {
        let n_ = &n.node;
        let _ = write!(s, "\n### {}\n\n*{}, {}*\n", n_.title, name(&n_.node_type), name(&n_.class));
        if let Some(r) = &n_.record {
            let value = r.value.map(|v| format!(", {v} {}", r.unit.as_deref().unwrap_or(""))).unwrap_or_default();
            let _ = write!(s, "\n{}{value}, revision {}", r.event_time.format("%Y-%m-%d %H:%M UTC"), n_.record_revision.unwrap_or(1));
            if let Some(u) = &r.url {
                let _ = write!(s, " — <{u}>");
            }
            if n.outdated {
                s.push_str("\n\n**The provider has changed this record since it was pinned.**");
            }
            s.push('\n');
        }
        if let Ok(c) = serde_json::from_value::<Comparison>(n_.data.clone()) {
            let _ = write!(s, "\n{} (first: {}, second: {})\n", c.formula, c.left.title, c.right.title);
        }
        if !n_.body.is_empty() {
            let _ = write!(s, "\n{}\n", n_.body);
        }
    }
    s.push_str("\n## Connections\n\n");
    let title = |id: &str| v.nodes.iter().find(|n| n.node.id == id).map_or("?", |n| n.node.title.as_str());
    for e in &v.edges {
        let _ = writeln!(
            s,
            "- “{}” {} “{}” ({}): {}",
            title(&e.from),
            name(&e.relation).replace('_', " "),
            title(&e.to),
            name(&e.status),
            e.justification
        );
    }
    s.push_str("\nA connection records evidence or closeness in time and place. It does not state a cause.\n\n## Sources\n\n");
    for a in used {
        let _ = writeln!(s, "- {} ({}): {}", a.name, a.license, a.text);
    }
    s
}

mod erased {
    /// The serialised name of a plain enum value.
    pub trait Tag {
        fn tag(&self) -> String;
    }

    impl<T: serde::Serialize> Tag for T {
        fn tag(&self) -> String {
            serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
        }
    }
}
