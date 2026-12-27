//! An in-memory [`ShoppingListRepository`] for tests. It takes any Build, fit
//! or Epic, and doesn't model a Build becoming an Epic: those are storage
//! queries.

use std::collections::HashMap;
use std::sync::Mutex;

use super::*;

#[derive(Default)]
pub struct FakeShoppingList {
    settings: Mutex<HashMap<WorkspaceId, ShoppingListSettings>>,
    entries: Mutex<Vec<(WorkspaceId, ShoppingEntry)>>,
    /// What each entry's lines took from stock.
    from_stock: Mutex<HashMap<(ShoppingEntryId, i64), u64>>,
    purchases: Vec<ShoppingPurchase>,
    syncs: Vec<CharacterTradeSync>,
}

impl FakeShoppingList {
    /// Buys that aren't in Inventory, in any workspace.
    #[must_use]
    pub fn with_purchases(mut self, purchases: Vec<ShoppingPurchase>) -> Self {
        self.purchases = purchases;
        self
    }

    #[must_use]
    pub fn with_trade_syncs(mut self, syncs: Vec<CharacterTradeSync>) -> Self {
        self.syncs = syncs;
        self
    }

    /// Adds to the entry `same` finds, or to a new one.
    fn add(
        &self,
        workspace_id: WorkspaceId,
        new: ShoppingEntry,
        lines: Vec<MissingLine>,
        same: impl Fn(&ShoppingEntry) -> bool,
    ) {
        let mut entries = self.entries.lock().unwrap();
        let found = entries
            .iter()
            .position(|(workspace, entry)| *workspace == workspace_id && same(entry));
        let index = match found {
            Some(index) => {
                let entry = &mut entries[index].1;
                if matches!(
                    entry.kind,
                    ShoppingEntryKind::Build | ShoppingEntryKind::Fit
                ) {
                    entry.quantity += new.quantity;
                }
                index
            }
            None => {
                entries.push((workspace_id, new));
                entries.len() - 1
            }
        };
        let entry = &mut entries[index].1;
        for line in lines {
            *self
                .from_stock
                .lock()
                .unwrap()
                .entry((entry.id, line.type_id))
                .or_default() += line.from_stock;
            match entry
                .lines
                .iter_mut()
                .find(|held| held.type_id == line.type_id)
            {
                Some(held) => held.quantity += line.quantity,
                None => entry.lines.push(ShoppingEntryLine {
                    type_id: line.type_id,
                    quantity: line.quantity,
                    bought: 0,
                    added_at: Utc::now(),
                }),
            }
        }
    }
}

fn entry(kind: ShoppingEntryKind, label: String, quantity: u64) -> ShoppingEntry {
    ShoppingEntry {
        id: ShoppingEntryId(Uuid::new_v4()),
        kind,
        build_id: None,
        fit_id: None,
        order_id: None,
        label,
        quantity,
        added_at: Utc::now(),
        lines: Vec::new(),
    }
}

#[async_trait]
impl ShoppingListRepository for FakeShoppingList {
    async fn shopping_settings(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<ShoppingListSettings, StoreError> {
        Ok(self
            .settings
            .lock()
            .unwrap()
            .get(&workspace_id)
            .copied()
            .unwrap_or_default())
    }

    async fn save_shopping_settings(
        &self,
        workspace_id: WorkspaceId,
        settings: ShoppingListSettings,
    ) -> Result<(), StoreError> {
        self.settings.lock().unwrap().insert(workspace_id, settings);
        Ok(())
    }

    async fn shopping_entries(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingEntry>, StoreError> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|(workspace, _)| *workspace == workspace_id)
            .map(|(_, entry)| entry.clone())
            .collect())
    }

    async fn shopping_claims(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingLine>, StoreError> {
        let from_stock = self.from_stock.lock().unwrap();
        Ok(self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|(workspace, entry)| {
                *workspace == workspace_id
                    && !matches!(
                        entry.kind,
                        ShoppingEntryKind::Epic | ShoppingEntryKind::Items
                    )
            })
            .flat_map(|(_, entry)| entry.lines.iter().map(move |line| (entry.id, line)))
            .map(|(id, line)| ShoppingLine {
                type_id: line.type_id,
                quantity: line.bought + from_stock.get(&(id, line.type_id)).copied().unwrap_or(0),
            })
            .collect())
    }

    async fn add_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        addition: ShoppingAddition,
    ) -> Result<(), StoreError> {
        let kind = match addition.origin {
            ShoppingOrigin::Build(_) => ShoppingEntryKind::Build,
            ShoppingOrigin::Fit(_) => ShoppingEntryKind::Fit,
            ShoppingOrigin::Epic(_) => ShoppingEntryKind::Epic,
            ShoppingOrigin::Invention => ShoppingEntryKind::Invention,
        };
        let mut new = entry(kind, addition.label, addition.quantity);
        match addition.origin {
            ShoppingOrigin::Build(id) => new.build_id = Some(id),
            ShoppingOrigin::Fit(id) => new.fit_id = Some(id),
            ShoppingOrigin::Epic(id) => new.order_id = Some(id),
            ShoppingOrigin::Invention => {}
        }
        let origin = (new.build_id, new.fit_id, new.order_id);
        self.add(workspace_id, new, addition.lines, |entry| {
            origin != (None, None, None) && origin == (entry.build_id, entry.fit_id, entry.order_id)
        });
        Ok(())
    }

    async fn add_shopping_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), StoreError> {
        let lines = lines
            .into_iter()
            .map(|line| MissingLine {
                type_id: line.type_id,
                quantity: line.quantity,
                from_stock: 0,
            })
            .collect();
        let new = entry(ShoppingEntryKind::Items, "Items".into(), 1);
        self.add(workspace_id, new, lines, |entry| {
            entry.kind == ShoppingEntryKind::Items
        });
        Ok(())
    }

    async fn set_shopping_line(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().unwrap();
        let line = entries
            .iter_mut()
            .filter(|(workspace, entry)| *workspace == workspace_id && entry.id == id)
            .flat_map(|(_, entry)| &mut entry.lines)
            .find(|line| line.type_id == type_id)
            .ok_or(StoreError::NotFound)?;
        line.quantity = quantity;
        line.bought = line.bought.min(quantity);
        let from_stock = self.from_stock.lock().unwrap();
        for (_, entry) in entries.iter_mut().filter(|(_, entry)| entry.id == id) {
            entry.lines.retain(|line| {
                line.quantity > 0 || from_stock.get(&(id, line.type_id)).copied().unwrap_or(0) > 0
            });
        }
        entries.retain(|(_, entry)| entry.id != id || !entry.lines.is_empty());
        Ok(())
    }

    async fn set_shopping_bought(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        bought: bool,
    ) -> Result<(), StoreError> {
        for (_, entry) in self
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .filter(|(workspace, _)| *workspace == workspace_id)
        {
            for line in &mut entry.lines {
                if type_ids.contains(&line.type_id) {
                    line.bought = if bought { line.quantity } else { 0 };
                }
            }
        }
        Ok(())
    }

    async fn remove_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
    ) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().unwrap();
        let before = entries.len();
        entries.retain(|(workspace, entry)| !(*workspace == workspace_id && entry.id == id));
        if entries.len() == before {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn clear_shopping_list(&self, workspace_id: WorkspaceId) -> Result<(), StoreError> {
        self.entries
            .lock()
            .unwrap()
            .retain(|(workspace, _)| *workspace != workspace_id);
        Ok(())
    }

    async fn unrecorded_purchases(
        &self,
        _: WorkspaceId,
        type_ids: &[i64],
        since: DateTime<Utc>,
    ) -> Result<Vec<ShoppingPurchase>, StoreError> {
        Ok(self
            .purchases
            .iter()
            .filter(|buy| type_ids.contains(&buy.type_id) && buy.transacted_at >= since)
            .cloned()
            .collect())
    }

    async fn trade_syncs(&self, _: WorkspaceId) -> Result<Vec<CharacterTradeSync>, StoreError> {
        Ok(self.syncs.clone())
    }
}
