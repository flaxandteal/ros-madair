// SPDX-License-Identifier: AGPL-3.0-or-later
//! The candidate set: items with labels and parent links, and what is derived
//! from them once (distinct label strings with their inverted lists, every
//! item's ancestors over ALL its parents, how many items lie beneath each).

use std::collections::HashMap;

use crate::bm25::Bm25;
use crate::lex::Lex;

/// What kind of label matched. Reported with every candidate, so a caller sees
/// whether a hit was on the name or on something weaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelKind {
    /// A preferred label, or a schema element's display name.
    Preferred,
    /// An alternative label.
    Alternative,
    /// A hidden label (a known misspelling or legacy form): matched, and
    /// weighted, as an alternative label is; never an item's display label
    /// ([`Index::label`]).
    Hidden,
    /// A schema alias or slug.
    Alias,
    /// An ontology class or property label on a schema element.
    Ontology,
    /// The item's own identifier, used when it has no label at all.
    Identifier,
}

impl LabelKind {
    /// The wording used in responses.
    pub fn as_str(&self) -> &'static str {
        match self {
            LabelKind::Preferred => "preferred label",
            LabelKind::Alternative => "alternative label",
            LabelKind::Hidden => "hidden label",
            LabelKind::Alias => "alias",
            LabelKind::Ontology => "ontology label",
            LabelKind::Identifier => "identifier",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub text: String,
    pub kind: LabelKind,
}

impl Label {
    pub fn new(kind: LabelKind, text: impl Into<String>) -> Self {
        Label {
            text: text.into(),
            kind,
        }
    }
}

/// One thing a guess can resolve to (a concept, a model, a field), or a node
/// that only gives context (a collection, a model above its fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub labels: Vec<Label>,
    /// Ids of the items directly above this one. Several are allowed; unknown
    /// ids are ignored.
    pub parents: Vec<String>,
    /// A scope note or description, for the description channel.
    pub note: Option<String>,
    /// `false` for an item that is only ever context (never a candidate).
    pub selectable: bool,
}

impl Item {
    pub fn new(id: impl Into<String>) -> Self {
        Item {
            id: id.into(),
            labels: Vec::new(),
            parents: Vec::new(),
            note: None,
            selectable: true,
        }
    }
    pub fn label(mut self, kind: LabelKind, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.trim().is_empty() {
            self.labels.push(Label { text, kind });
        }
        self
    }
    pub fn parent(mut self, id: impl Into<String>) -> Self {
        self.parents.push(id.into());
        self
    }
    pub fn note(mut self, note: impl Into<String>) -> Self {
        let note = note.into();
        if !note.trim().is_empty() {
            self.note = Some(note);
        }
        self
    }
    pub fn context_only(mut self) -> Self {
        self.selectable = false;
        self
    }
}

/// How the index is built.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexOptions {
    /// What a match on anything but a preferred label is worth, relative to a
    /// preferred-label match. The spike's 0.95: enough to keep the concept NAMED
    /// "gold" above one that merely lists it as a synonym, while still listing both.
    pub secondary_weight: f32,
}

impl Default for IndexOptions {
    fn default() -> Self {
        IndexOptions {
            secondary_weight: 0.95,
        }
    }
}

/// One label of one item, as the matcher sees it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub string: u32,
    pub weight: f32,
    /// Index into the item's `labels`.
    pub label: u32,
}

/// An item owning a string.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Owner {
    pub item: u32,
    pub weight: f32,
    pub label: u32,
}

/// One ancestor of an item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ancestor {
    pub item: u32,
    /// Shortest number of parent steps to it (1 = a parent).
    pub distance: u32,
}

pub struct Index {
    items: Vec<Item>,
    by_id: HashMap<String, usize>,
    pub(crate) lex: Lex,
    /// The distinct label strings, in the order `lex` and `entries` number them.
    pub(crate) strings: Vec<String>,
    pub(crate) entries: Vec<Vec<Entry>>,
    pub(crate) owners: HashMap<u32, Vec<Owner>>,
    parents: Vec<Vec<u32>>,
    children: Vec<Vec<u32>>,
    ancestors: Vec<Vec<Ancestor>>,
    /// Items beneath each item, itself included.
    beneath: Vec<u32>,
    pub(crate) notes: Option<Bm25>,
    has_notes: bool,
}

impl Index {
    pub fn build(items: Vec<Item>, options: &IndexOptions) -> Self {
        let n = items.len();
        let mut by_id = HashMap::with_capacity(n);
        for (i, item) in items.iter().enumerate() {
            // First wins on a duplicated id; later copies are unreachable by id
            // but still candidates.
            by_id.entry(item.id.clone()).or_insert(i);
        }

        let mut strings: Vec<String> = Vec::new();
        let mut string_ids: HashMap<String, u32> = HashMap::new();
        let mut intern = |s: &str, strings: &mut Vec<String>| -> u32 {
            if let Some(&i) = string_ids.get(s) {
                return i;
            }
            let i = strings.len() as u32;
            strings.push(s.to_string());
            string_ids.insert(s.to_string(), i);
            i
        };
        let mut entries: Vec<Vec<Entry>> = Vec::with_capacity(n);
        let mut owners: HashMap<u32, Vec<Owner>> = HashMap::new();
        for (i, item) in items.iter().enumerate() {
            let mut mine: Vec<Entry> = Vec::with_capacity(item.labels.len());
            for (l, label) in item.labels.iter().enumerate() {
                let weight = if label.kind == LabelKind::Preferred {
                    1.0
                } else {
                    options.secondary_weight
                };
                let string = intern(&label.text, &mut strings);
                // One entry per (item, string): the heaviest.
                match mine.iter_mut().find(|e| e.string == string) {
                    Some(e) if e.weight >= weight => {}
                    Some(e) => {
                        e.weight = weight;
                        e.label = l as u32;
                    }
                    None => mine.push(Entry {
                        string,
                        weight,
                        label: l as u32,
                    }),
                }
            }
            for e in &mine {
                owners.entry(e.string).or_default().push(Owner {
                    item: i as u32,
                    weight: e.weight,
                    label: e.label,
                });
            }
            entries.push(mine);
        }

        let mut parents: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut children: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (i, item) in items.iter().enumerate() {
            for p in &item.parents {
                if let Some(&pi) = by_id.get(p) {
                    if pi != i && !parents[i].contains(&(pi as u32)) {
                        parents[i].push(pi as u32);
                        children[pi].push(i as u32);
                    }
                }
            }
        }

        // Every ancestor over every parent, at its shortest distance (breadth
        // first, so a cycle in bad data terminates).
        let mut ancestors: Vec<Vec<Ancestor>> = Vec::with_capacity(n);
        let mut beneath = vec![1u32; n];
        let mut seen = vec![u32::MAX; n];
        for i in 0..n {
            let mut out: Vec<Ancestor> = Vec::new();
            let mut frontier: Vec<u32> = parents[i].clone();
            let mut distance = 1u32;
            seen[i] = i as u32;
            while !frontier.is_empty() {
                let mut next = Vec::new();
                for a in frontier {
                    if seen[a as usize] == i as u32 {
                        continue;
                    }
                    seen[a as usize] = i as u32;
                    out.push(Ancestor { item: a, distance });
                    next.extend_from_slice(&parents[a as usize]);
                }
                frontier = next;
                distance += 1;
            }
            for a in &out {
                beneath[a.item as usize] += 1;
            }
            ancestors.push(out);
        }

        let has_notes = items.iter().any(|i| i.note.is_some());
        let lex = Lex::new(&strings);
        let mut index = Index {
            items,
            by_id,
            lex,
            strings,
            entries,
            owners,
            parents,
            children,
            ancestors,
            beneath,
            notes: None,
            has_notes,
        };
        if has_notes {
            // The description channel. An item without a note is described by
            // its label and nearest ancestors, as the spike did, so it is not
            // unreachable there.
            let docs: Vec<String> = (0..n)
                .map(|i| match &index.items[i].note {
                    Some(note) => note.clone(),
                    None => {
                        let near: Vec<&str> = index.ancestors[i]
                            .iter()
                            .take(3)
                            .map(|a| index.label(a.item as usize))
                            .collect();
                        if near.is_empty() {
                            index.label(i).to_string()
                        } else {
                            format!("{} ({})", index.label(i), near.join("; "))
                        }
                    }
                })
                .collect();
            index.notes = Some(Bm25::new(&docs));
        }
        index
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn item(&self, i: usize) -> &Item {
        &self.items[i]
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    /// The distinct label strings of the index, exactly as the items gave them:
    /// what a vector table is looked up by (see [`crate::vector`]).
    pub fn strings(&self) -> &[String] {
        &self.strings
    }

    /// Whether any item carries a scope note (so descriptions can be matched).
    pub fn has_notes(&self) -> bool {
        self.has_notes
    }

    /// The display label: the first preferred label, else the first label that
    /// is not hidden, else the id. A [`LabelKind::Hidden`] label is matched
    /// against a guess like any other secondary label and is NEVER the display
    /// label: an item whose only labels are hidden is shown by its id.
    pub fn label(&self, i: usize) -> &str {
        let item = &self.items[i];
        item.labels
            .iter()
            .find(|l| l.kind == LabelKind::Preferred)
            .or_else(|| item.labels.iter().find(|l| l.kind != LabelKind::Hidden))
            .map(|l| l.text.as_str())
            .unwrap_or(item.id.as_str())
    }

    pub fn parents(&self, i: usize) -> &[u32] {
        &self.parents[i]
    }

    pub fn children(&self, i: usize) -> &[u32] {
        &self.children[i]
    }

    /// Every ancestor, nearest first.
    pub fn ancestors(&self, i: usize) -> &[Ancestor] {
        &self.ancestors[i]
    }

    /// Items beneath `i`, itself included.
    pub fn beneath(&self, i: usize) -> u32 {
        self.beneath[i]
    }

    /// How much an ancestor narrows the candidate set, in `[0, 1]`:
    /// `ln(total / beneath) / ln(total)`. A root over everything is 0; a parent
    /// of two leaves in a large vocabulary is near 1.
    pub fn narrowing(&self, i: usize) -> f32 {
        let total = self.items.len() as f32;
        if total <= 1.0 {
            return 1.0;
        }
        ((total / self.beneath[i] as f32).ln() / total.ln()).clamp(0.0, 1.0)
    }

    /// One chain of labels from a root down to `i`, following each item's FIRST
    /// parent. Use [`paths`](Self::paths) for every chain.
    pub fn path(&self, i: usize) -> Vec<usize> {
        let mut chain = vec![i];
        let mut at = i;
        while let Some(&p) = self.parents[at].first() {
            if chain.contains(&(p as usize)) {
                break;
            }
            chain.push(p as usize);
            at = p as usize;
        }
        chain.reverse();
        chain
    }

    /// Every root-to-item chain, up to `limit` of them.
    pub fn paths(&self, i: usize, limit: usize) -> Vec<Vec<usize>> {
        let mut done: Vec<Vec<usize>> = Vec::new();
        let mut open: Vec<Vec<usize>> = vec![vec![i]];
        while let Some(chain) = open.pop() {
            if done.len() >= limit {
                break;
            }
            let at = *chain.last().unwrap();
            let ups: Vec<usize> = self.parents[at]
                .iter()
                .map(|p| *p as usize)
                .filter(|p| !chain.contains(p))
                .collect();
            if ups.is_empty() {
                let mut c = chain;
                c.reverse();
                done.push(c);
            } else {
                // Reverse so the first parent's chain comes out first.
                for p in ups.into_iter().rev() {
                    let mut c = chain.clone();
                    c.push(p);
                    open.push(c);
                }
            }
        }
        done
    }

    /// A chain rendered as `A > B > C`.
    pub fn render(&self, chain: &[usize]) -> String {
        chain
            .iter()
            .map(|&i| self.label(i))
            .collect::<Vec<_>>()
            .join(" > ")
    }

    /// The item's first chain rendered as `A > B > C`.
    pub fn path_string(&self, i: usize) -> String {
        self.render(&self.path(i))
    }
}
