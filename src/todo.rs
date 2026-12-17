//! Action items of the ongoing meeting. Claude adds and updates its own items; an item the user
//! wrote, edited or confirmed is theirs, and Claude can only propose a change, shown as a diff.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::analyze::Action;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Ours,
    Others,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Proposal {
    /// `None`: Claude would remove the item.
    pub action: Option<Action>,
    /// The result of "Unisci", waiting for the user's confirmation.
    pub merged: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Item {
    pub id: u32,
    pub side: Side,
    #[serde(flatten)]
    pub action: Action,
    /// Written, edited or confirmed by the user: Claude doesn't change it.
    pub mine: bool,
    /// Removed by the user: kept so that Claude doesn't propose it again.
    pub deleted: bool,
    pub proposal: Option<Proposal>,
    /// "Unisci" is running.
    pub merging: bool,
}

/// An item as Claude returns it: `id` of an existing item, or `None` for a new one.
#[derive(Deserialize)]
pub struct ProposedItem {
    pub id: Option<u32>,
    pub side: Side,
    #[serde(flatten)]
    pub action: Action,
}

/// A change from the overlay.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    Add { side: Side, task: String },
    Update { id: u32, task: String, owner: String, due: String },
    Done { id: u32, done: bool },
    Delete { id: u32 },
    KeepMine { id: u32 },
    AcceptProposal { id: u32 },
    Merge { id: u32 },
}

#[derive(Serialize, Deserialize, Default)]
pub struct TodoList {
    next_id: u32,
    pub items: Vec<Item>,
}

impl TodoList {
    pub fn load(path: &Path) -> TodoList {
        std::fs::read(path).ok().and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    /// What Claude sees: the live items with their ids, and the ones the user removed.
    pub fn for_claude(&self) -> (Vec<u32>, serde_json::Value) {
        let live: Vec<&Item> = self.items.iter().filter(|i| !i.deleted).collect();
        let items: Vec<serde_json::Value> = live
            .iter()
            .map(|i| serde_json::json!({"id": i.id, "side": i.side, "task": i.action.task, "owner": i.action.owner, "company": i.action.company, "due": i.action.due, "mine": i.mine}))
            .collect();
        let removed: Vec<&str> = self.items.iter().filter(|i| i.deleted).map(|i| i.action.task.as_str()).collect();
        (live.iter().map(|i| i.id).collect(), serde_json::json!({"items": items, "removed": removed}))
    }

    /// Applies Claude's full list to the current one. `sent` are the ids Claude was shown: an item
    /// missing from the answer is one Claude would remove. Changes the user made meanwhile win.
    pub fn apply_update(&mut self, sent: &[u32], proposed: Vec<ProposedItem>) {
        let mut returned = HashSet::new();
        for p in proposed {
            let existing = p.id.filter(|id| sent.contains(id)).and_then(|id| self.items.iter_mut().find(|i| i.id == id));
            let Some(item) = existing else {
                self.push(p.side, p.action, false);
                continue;
            };
            returned.insert(item.id);
            if item.deleted || item.action.done || item.merging {
                continue;
            }
            if same(&item.action, &p.action) {
                // Claude no longer wants the change it proposed.
                item.proposal = item.proposal.take().filter(|proposal| proposal.merged);
            } else if item.mine {
                item.proposal = Some(Proposal { action: Some(p.action), merged: false });
            } else {
                item.action = p.action;
                item.side = p.side;
            }
        }
        for id in sent.iter().filter(|id| !returned.contains(*id)) {
            let Some(item) = self.items.iter_mut().find(|i| i.id == *id) else { continue };
            if item.deleted || item.action.done || item.merging {
                continue;
            }
            if item.mine {
                item.proposal = Some(Proposal { action: None, merged: false });
            } else {
                item.deleted = true;
            }
        }
    }

    /// Applies a change from the overlay. For "Unisci" it returns the two versions to merge.
    pub fn apply_edit(&mut self, edit: Edit) -> Option<(u32, Action, Action)> {
        match edit {
            Edit::Add { side, task } => {
                if !task.trim().is_empty() {
                    self.push(side, Action { task: task.trim().to_string(), ..Action::default() }, true);
                }
            }
            Edit::Update { id, task, owner, due } => {
                let item = self.item(id)?;
                item.action.task = task.trim().to_string();
                item.action.owner = non_empty(owner);
                item.action.due = non_empty(due);
                item.mine = true;
            }
            Edit::Done { id, done } => self.item(id)?.action.done = done,
            Edit::Delete { id } => self.item(id)?.deleted = true,
            Edit::KeepMine { id } => {
                let item = self.item(id)?;
                item.proposal = None;
                item.mine = true;
            }
            Edit::AcceptProposal { id } => {
                let item = self.item(id)?;
                match item.proposal.take()?.action {
                    Some(action) => {
                        item.action = Action { done: item.action.done, ..action };
                        item.mine = true;
                    }
                    None => item.deleted = true,
                }
            }
            Edit::Merge { id } => {
                let item = self.item(id)?;
                let theirs = item.proposal.as_ref()?.action.clone()?;
                item.merging = true;
                return Some((id, item.action.clone(), theirs));
            }
        }
        None
    }

    /// Shows the merged version as a new diff to confirm; on failure the previous diff stays.
    pub fn merge_done(&mut self, id: u32, merged: Option<Action>) {
        let Some(item) = self.item(id) else { return };
        item.merging = false;
        if let Some(action) = merged {
            item.proposal = Some(Proposal { action: Some(action), merged: true });
        }
    }

    /// The user's items, split by side, as they stand: an unanswered proposal leaves the user's version.
    pub fn mine(&self) -> (Vec<Action>, Vec<Action>) {
        self.split(|i| i.mine)
    }

    /// Every item still in the list.
    pub fn kept(&self) -> (Vec<Action>, Vec<Action>) {
        self.split(|_| true)
    }

    pub fn is_empty(&self) -> bool {
        self.items.iter().all(|i| i.deleted)
    }

    fn split(&self, keep: impl Fn(&Item) -> bool) -> (Vec<Action>, Vec<Action>) {
        let chosen = |side| self.items.iter().filter(|i| !i.deleted && i.side == side && keep(i)).map(|i| i.action.clone()).collect();
        (chosen(Side::Ours), chosen(Side::Others))
    }

    fn item(&mut self, id: u32) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    fn push(&mut self, side: Side, action: Action, mine: bool) {
        self.next_id += 1;
        self.items.push(Item { id: self.next_id, side, action, mine, deleted: false, proposal: None, merging: false });
    }
}

fn same(a: &Action, b: &Action) -> bool {
    a.task == b.task && a.owner == b.owner && a.company == b.company && a.due == b.due
}

fn non_empty(text: String) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}
