//! Shared types and helper for entry APIs

use chrono::{DateTime, Utc};
use serde_json::Value as JsonValue;
use poem_openapi::{Object, ApiResponse, payload::{PlainText}};
use sea_orm::{DatabaseConnection, EntityTrait, ColumnTrait, QueryFilter};
use entities::sea_orm_active_enums::DataTypes;
use entities::{fields, entry_fields, entries};
use anyhow::Result;


#[derive(Debug, serde::Serialize, Object)]
pub struct EntryListItem {
    pub collection: String,
    pub identifier: String,
}

#[derive(Debug, serde::Deserialize, Object)]
pub struct EntryValue {
    #[oai(validator(min_length = 1))]
    pub field_name: String,
    pub value: JsonValue,
}

#[derive(Debug, serde::Deserialize, Object)]
pub struct CreateEntryRequest {
    #[oai(validator(min_length = 1))]
    pub collection_name: String,
    pub values: Vec<EntryValue>,
    #[oai(validator(min_length = 1))]
    pub identifier: String,
}

#[derive(Debug, serde::Serialize, Object)]
pub struct EntryFieldResponse {
    pub field_id: String,
    pub name: String,
    pub value: JsonValue,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, serde::Serialize, Object)]
pub struct EntryResponse {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub fields: Vec<EntryFieldResponse>,
}

#[derive(ApiResponse)]
pub enum CreateEntryResponse {
    #[oai(status = 201)]
    Created(PlainText<String>),
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
}

#[derive(ApiResponse)]
pub enum DeleteEntryResponse {
    #[oai(status = 200)]
    Deleted(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
}

#[derive(Debug, serde::Deserialize, Object)]
pub struct PatchEntryRequest {
    #[oai(validator(min_length = 1))]
    pub identifier: Option<String>,
    pub values: Option<Vec<EntryValue>>,
}

#[derive(ApiResponse)]
pub enum PatchEntryResponse {
    #[oai(status = 200)]
    Updated(PlainText<String>),
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
}

#[derive(Object)]
pub struct EntrySearch {
    #[oai(validator(min_length = 1))]
    pub field_name: String,
    pub value: String,
}

#[derive(Object)]
pub struct SearchEntryRequest {
    #[oai(validator(min_length = 1))]
    pub collection: Option<String>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    pub fields: Option<Vec<EntrySearch>>,
}


// Helper to traverse a single relation chain
pub async fn traverse_single_relation(
    db: &DatabaseConnection,
    start_id: &str,
    max_depth: usize,
) -> Result<JsonValue> {
    let mut current_id = start_id.to_string();
    let mut result = JsonValue::String(current_id.clone());
    let mut remaining_depth = max_depth;
    while remaining_depth > 0 {
        let related_entry = entries::Entity::find()
            .filter(entries::Column::Id.eq(current_id.clone()))
            .one(db)
            .await?;
        if let Some(related_entry) = related_entry {
            let entry_fields = entry_fields::Entity::find()
                .filter(entry_fields::Column::EntryId.eq(related_entry.id.clone()))
                .all(db)
                .await?;
            let field_ids: Vec<_> = entry_fields.iter().map(|entry_field| entry_field.field_id).collect();
            let fields_models = if field_ids.is_empty() {
                Vec::new()
            } else {
                fields::Entity::find()
                    .filter(fields::Column::Id.is_in(field_ids))
                    .all(db)
                    .await?
            };
            let field_map: std::collections::HashMap<_, _> = fields_models.into_iter().map(|f| (f.id, f)).collect();
            let mut fields_json = serde_json::Map::new();
            for entry_field in &entry_fields {
                if let Some(field) = field_map.get(&entry_field.field_id) {
                    if remaining_depth > 1 && (field.data_type == DataTypes::Relation || field.data_type == DataTypes::RelationMany) {
                        fields_json.insert(field.name.clone(), JsonValue::String(entry_field.value.to_string()));
                    } else {
                        fields_json.insert(field.name.clone(), entry_field.value.clone());
                    }
                }
            }
            let mut entry_obj = serde_json::Map::new();
            entry_obj.insert("id".to_string(), JsonValue::String(related_entry.id.to_string()));
            entry_obj.insert("fields".to_string(), JsonValue::Object(fields_json));
            result = JsonValue::Object(entry_obj);
            // Find next relation id if possible
            let next_id = entry_fields.iter().find_map(|entry_field| {
                if let Some(field) = field_map.get(&entry_field.field_id) {
                    if field.data_type == DataTypes::Relation {
                        return entry_field.value.as_str().map(|s| s.to_string());
                    }
                }
                None
            });
            if let Some(next_id) = next_id {
                current_id = next_id;
            } else {
                break;
            }
        } else {
            break;
        }
        remaining_depth -= 1;
    }
    Ok(result)
}

// Helper to traverse multiple relations
pub async fn traverse_many_relations(
    db: &DatabaseConnection,
    ids: &[String],
    max_depth: usize,
) -> Result<JsonValue> {
    let mut results = Vec::new();
    for id in ids {
        let value = traverse_single_relation(db, id, max_depth).await?;
        results.push(value);
    }
    Ok(JsonValue::Array(results))
}

pub async fn resolve_related_value(
    db: &DatabaseConnection,
    field: &fields::Model,
    ef: &entry_fields::Model,
    depth: usize,
) -> Result<JsonValue> {
    match field.data_type {
        DataTypes::Relation => {
            // Use safe extraction for single relation id
            let id = match ef.value.as_str() {
                Some(s) => s,
                None => return Ok(JsonValue::Null),
            };
            traverse_single_relation(db, id, depth).await
        }
        DataTypes::RelationMany => {
            // Use safe extraction for array of relation ids
            let ids = match ef.value.as_array() {
                Some(arr) => arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect::<Vec<_>>(),
                None => return Ok(JsonValue::Null),
            };
            traverse_many_relations(db, &ids, depth).await
        }
        _ => Ok(ef.value.clone()),
    }
}
