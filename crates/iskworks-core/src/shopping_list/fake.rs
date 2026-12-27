//! An in-memory [`ShoppingListRepository`] for tests. Builds it knows are
//! registered with [`FakeShoppingList::with_build`]; any other is refused.
//! It doesn't model Epics replacing a Build: that is a storage query.

use std::collections::HashMap;
use std::sync::Mutex;

use super::*;

#[derive(Default)]
pub struct FakeShoppingList {
    settings: Mutex<HashMap<WorkspaceId, ShoppingListSettings>>,
    entries: Mutex<Vec<(WorkspaceId, ShoppingEntry)>>,
    builds: Vec<(WorkspaceId, BuildId, String)>,
    purchases: Vec<ShoppingPurchase>,
    recorded_purchases: Vec<ShoppingPurchase>,
    syncs: Vec<CharacterTradeSync>,
}

impl FakeShoppingList {
    #[must_use]
    pub fn with_build(mut self, workspace_id: WorkspaceId, build_id: BuildId, name: &str) -> Self {
        self.builds.push((workspace_id, build_id, name.to_string()));
        self
    }

    /// Buys that aren't in Inventory, in any workspace.
    #[must_use]
    pub fn with_purchases(mut self, purchases: Vec<ShoppingPurchase>) -> Self {
        self.purchases = purchases;
        self
    }

    /// Buys that are in Inventory, in any workspace.
    #[must_use]
    pub fn with_recorded_purchases(mut self, purchases: Vec<ShoppingPurchase>) -> Self {
        self.recorded_purchases = purchases;
        self
    }

    #[must_use]
    pub fn with_trade_syncs(mut self, syncs: Vec<CharacterTradeSync>) -> Self {
        self.syncs = syncs;
        self
    }

    fn insert(&self, workspace_id: WorkspaceId, entry: ShoppingEntry) -> ShoppingEntryId {
        let id = entry.id;
        self.entries.lock().unwrap().push((workspace_id, entry));
        id
    }
}

fn held(lines: Vec<ShoppingLine>, added_at: DateTime<Utc>) -> Vec<ShoppingEntryLine> {
    lines
        .into_iter()
        .map(|line| ShoppingEntryLine {
            type_id: line.type_id,
            quantity: line.quantity,
            added_at,
        })
        .collect()
}

fn entry(kind: ShoppingEntryKind, new: NewShoppingEntry) -> ShoppingEntry {
    let added_at = Utc::now();
    ShoppingEntry {
        id: ShoppingEntryId(Uuid::new_v4()),
        kind,
        build_id: None,
        fit_id: None,
        label: new.label,
        quantity: new.quantity,
        added_at,
        lines: held(new.lines, added_at),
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

    async fn add_shopping_build(
        &self,
        workspace_id: WorkspaceId,
        build_id: BuildId,
    ) -> Result<ShoppingEntryId, StoreError> {
        let (_, _, name) = self
            .builds
            .iter()
            .find(|(workspace, build, _)| *workspace == workspace_id && *build == build_id)
            .ok_or(StoreError::NotFound)?;
        self.entries
            .lock()
            .unwrap()
            .retain(|(_, entry)| entry.build_id != Some(build_id));
        let new = NewShoppingEntry {
            label: name.clone(),
            quantity: 1,
            lines: Vec::new(),
        };
        Ok(self.insert(
            workspace_id,
            ShoppingEntry {
                build_id: Some(build_id),
                ..entry(ShoppingEntryKind::Build, new)
            },
        ))
    }

    async fn add_shopping_fit(
        &self,
        workspace_id: WorkspaceId,
        fit_id: FitId,
        new: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, StoreError> {
        if let Some((_, existing)) = self
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .find(|(workspace, entry)| *workspace == workspace_id && entry.fit_id == Some(fit_id))
        {
            existing.label = new.label;
            existing.lines = held(new.lines, existing.added_at);
            existing.quantity += new.quantity;
            return Ok(existing.id);
        }
        Ok(self.insert(
            workspace_id,
            ShoppingEntry {
                fit_id: Some(fit_id),
                ..entry(ShoppingEntryKind::Fit, new)
            },
        ))
    }

    async fn add_shopping_invention(
        &self,
        workspace_id: WorkspaceId,
        new: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, StoreError> {
        Ok(self.insert(workspace_id, entry(ShoppingEntryKind::Invention, new)))
    }

    async fn add_shopping_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), StoreError> {
        let held: BTreeMap<i64, u64> = self
            .shopping_entries(workspace_id)
            .await?
            .into_iter()
            .filter(|entry| entry.kind == ShoppingEntryKind::Items)
            .flat_map(|entry| entry.lines)
            .map(|line| (line.type_id, line.quantity))
            .collect();
        for line in lines {
            let quantity = held.get(&line.type_id).copied().unwrap_or(0) + line.quantity;
            self.set_shopping_item(workspace_id, line.type_id, quantity)
                .await?;
        }
        Ok(())
    }

    async fn set_shopping_item(
        &self,
        workspace_id: WorkspaceId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().unwrap();
        let position = entries.iter().position(|(workspace, entry)| {
            *workspace == workspace_id && entry.kind == ShoppingEntryKind::Items
        });
        let position = position.unwrap_or_else(|| {
            let new = NewShoppingEntry {
                label: "Items".into(),
                quantity: 1,
                lines: Vec::new(),
            };
            entries.push((workspace_id, entry(ShoppingEntryKind::Items, new)));
            entries.len() - 1
        });
        let lines = &mut entries[position].1.lines;
        let since = lines
            .iter()
            .find(|line| line.type_id == type_id)
            .map_or_else(Utc::now, |line| line.added_at);
        lines.retain(|line| line.type_id != type_id);
        if quantity > 0 {
            lines.extend(held(vec![ShoppingLine { type_id, quantity }], since));
        }
        if lines.is_empty() {
            entries.remove(position);
        }
        Ok(())
    }

    async fn set_shopping_quantity(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        quantity: u64,
    ) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().unwrap();
        let (_, entry) = entries
            .iter_mut()
            .find(|(workspace, entry)| *workspace == workspace_id && entry.id == id)
            .ok_or(StoreError::NotFound)?;
        if !entry.kind.has_quantity() {
            return Err(fixed_quantity());
        }
        entry.quantity = quantity;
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

    async fn market_purchases(
        &self,
        _: WorkspaceId,
        type_ids: &[i64],
        since: DateTime<Utc>,
        recorded: bool,
    ) -> Result<Vec<ShoppingPurchase>, StoreError> {
        let purchases = if recorded {
            &self.recorded_purchases
        } else {
            &self.purchases
        };
        Ok(purchases
            .iter()
            .filter(|buy| type_ids.contains(&buy.type_id) && buy.transacted_at >= since)
            .cloned()
            .collect())
    }

    async fn trade_syncs(&self, _: WorkspaceId) -> Result<Vec<CharacterTradeSync>, StoreError> {
        Ok(self.syncs.clone())
    }
}
