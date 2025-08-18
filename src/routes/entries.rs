use std::collections::HashSet;
use std::str::FromStr;

use crate::auth::BearerAuthorization;
use chrono::{DateTime, Utc};
use entities::sea_orm_active_enums::DataTypes;
use poem::{Result, error::InternalServerError, web::Data};
use poem_openapi::{
    ApiResponse, Object, OpenApi,
    param::{Path, Query},
    payload::{Json, PlainText},
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, IntoActiveModel,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
    sea_query::{Expr, Value as SqValue},
};
use serde_json::Value as JsonValue;
use uuid::Uuid;

use super::ApiTags;

/// Helper to resolve relation/relationMany field values to full entry data
pub async fn resolve_related_value(
    db: &DatabaseConnection,
    field: &entities::fields::Model,
    ef: &entities::entry_fields::Model,
    depth: usize,
) -> anyhow::Result<JsonValue> {
    // Iterative approach using a stack for relations
    match field.data_type {
        DataTypes::Relation => {
            let mut current_id = ef.value.as_str().unwrap().to_string();
            let mut result = JsonValue::String(current_id.clone());
            let mut d = depth;
            while d > 0 {
                let related_entry = entities::entries::Entity::find()
                    .filter(entities::entries::Column::Id.eq(current_id.clone()))
                    .one(db)
                    .await?;
                if let Some(related_entry) = related_entry {
                    let entry_fields = entities::entry_fields::Entity::find()
                        .filter(entities::entry_fields::Column::EntryId.eq(related_entry.id.clone()))
                        .all(db)
                        .await?;
                    let field_ids: Vec<_> = entry_fields.iter().map(|ef| ef.field_id).collect();
                    let fields_models = if field_ids.is_empty() {
                        Vec::new()
                    } else {
                        entities::fields::Entity::find()
                            .filter(entities::fields::Column::Id.is_in(field_ids))
                            .all(db)
                            .await?
                    };
                    let field_map: std::collections::HashMap<_, _> = fields_models.into_iter().map(|f| (f.id, f)).collect();
                    let mut fields = serde_json::Map::new();
                    for ef in &entry_fields {
                        if let Some(field) = field_map.get(&ef.field_id) {
                            if d > 1 && (field.data_type == DataTypes::Relation || field.data_type == DataTypes::RelationMany) {
                                fields.insert(field.name.clone(), JsonValue::String(ef.value.to_string()));
                            } else {
                                fields.insert(field.name.clone(), ef.value.clone());
                            }
                        }
                    }
                    let mut obj = serde_json::Map::new();
                    obj.insert("id".to_string(), JsonValue::String(related_entry.id.to_string()));
                    obj.insert("fields".to_string(), JsonValue::Object(fields));
                    result = JsonValue::Object(obj);
                    // For next iteration, try to go deeper if possible (only for single relation)
                    let next = entry_fields.iter().find_map(|ef| {
                        if let Some(field) = field_map.get(&ef.field_id) {
                            if field.data_type == DataTypes::Relation {
                                return ef.value.as_str().map(|s| s.to_string());
                            }
                        }
                        None
                    });
                    if let Some(next_id) = next {
                        current_id = next_id;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
                d -= 1;
            }
            Ok(result)
        }
        DataTypes::RelationMany => {
            let ids: Vec<_> = ef.value
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let mut arr = Vec::new();
            for id in ids {
                let mut current_id = id.clone();
                let mut result = JsonValue::String(current_id.clone());
                let mut d = depth;
                while d > 0 {
                    let related_entry = entities::entries::Entity::find()
                        .filter(entities::entries::Column::Id.eq(current_id.clone()))
                        .one(db)
                        .await?;
                    if let Some(related_entry) = related_entry {
                        let entry_fields = entities::entry_fields::Entity::find()
                            .filter(entities::entry_fields::Column::EntryId.eq(related_entry.id.clone()))
                            .all(db)
                            .await?;
                        let field_ids: Vec<_> = entry_fields.iter().map(|ef| ef.field_id).collect();
                        let fields_models = if field_ids.is_empty() {
                            Vec::new()
                        } else {
                            entities::fields::Entity::find()
                                .filter(entities::fields::Column::Id.is_in(field_ids))
                                .all(db)
                                .await?
                        };
                        let field_map: std::collections::HashMap<_, _> = fields_models.into_iter().map(|f| (f.id, f)).collect();
                        let mut fields = serde_json::Map::new();
                        for ef in &entry_fields {
                            if let Some(field) = field_map.get(&ef.field_id) {
                                if d > 1 && (field.data_type == DataTypes::Relation || field.data_type == DataTypes::RelationMany) {
                                    fields.insert(field.name.clone(), JsonValue::String(ef.value.to_string()));
                                } else {
                                    fields.insert(field.name.clone(), ef.value.clone());
                                }
                            }
                        }
                        let mut obj = serde_json::Map::new();
                        obj.insert("id".to_string(), JsonValue::String(related_entry.id.to_string()));
                        obj.insert("fields".to_string(), JsonValue::Object(fields));
                        result = JsonValue::Object(obj);
                        let next = entry_fields.iter().find_map(|ef| {
                            if let Some(field) = field_map.get(&ef.field_id) {
                                if field.data_type == DataTypes::Relation {
                                    return ef.value.as_str().map(|s| s.to_string());
                                }
                            }
                            None
                        });
                        if let Some(next_id) = next {
                            current_id = next_id;
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                    d -= 1;
                }
                arr.push(result);
            }
            Ok(JsonValue::Array(arr))
        }
        _ => Ok(ef.value.clone()),
    }
}

pub struct EntriesApi;

#[derive(Debug, serde::Deserialize, Object)]
struct EntryValue {
    #[oai(validator(min_length = 1))]
    field_name: String,
    value: JsonValue,
}

#[derive(Debug, serde::Deserialize, Object)]
struct CreateEntryRequest {
    // The collection to which this entry belongs
    #[oai(validator(min_length = 1))]
    collection_name: String,
    values: Vec<EntryValue>,

    #[oai(validator(min_length = 1))]
    identifier: String,
}

#[derive(Debug, serde::Serialize, Object)]
struct EntryFieldResponse {
    field_id: String,
    name: String,
    value: JsonValue,
    created_at: DateTime<Utc>,
}

#[derive(Debug, serde::Serialize, Object)]
struct EntryResponse {
    id: String,
    created_at: DateTime<Utc>,
    fields: Vec<EntryFieldResponse>,
}

#[derive(ApiResponse)]
enum CreateEntryResponse {
    #[oai(status = 201)]
    Created(PlainText<String>),
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteEntryResponse {
    #[oai(status = 200)]
    Deleted(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
}

// Types for patching an entry
#[derive(Debug, serde::Deserialize, Object)]
struct PatchEntryRequest {
    #[oai(validator(min_length = 1))]
    identifier: Option<String>,
    values: Option<Vec<EntryValue>>,
}

#[derive(ApiResponse)]
enum PatchEntryResponse {
    #[oai(status = 200)]
    Updated(PlainText<String>),
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
}

#[derive(Object)]
struct EntrySearch {
    #[oai(validator(min_length = 1))]
    field_name: String,
    value: String,
}

#[derive(Object)]
struct SearchEntryRequest {
    #[oai(validator(min_length = 1))]
    collection: Option<String>,
    limit: Option<u64>,
    offset: Option<u64>,
    fields: Option<Vec<EntrySearch>>,
}

#[OpenApi(prefix_path = "/entries", tag = "ApiTags::Entries")]
impl EntriesApi {
    /// Create an entry
    #[oai(method = "post", path = "/")]
    async fn create_entry(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        req: Json<CreateEntryRequest>,
    ) -> Result<CreateEntryResponse> {
        if !claims.has_permission("create", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let res = entities::collections::Entity::find()
            .find_with_related(entities::fields::Entity)
            .filter(entities::collections::Column::Name.eq(req.collection_name.clone()))
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        let (collection, fields) = res.into_iter().next().ok_or_else(|| {
            poem::Error::from_string("Collection not found", poem::http::StatusCode::NOT_FOUND)
        })?;

        // Validate provided fields before starting a transaction:
        // - detect duplicate field names
        // - detect unknown fields (not defined on the collection)
        // - detect missing fields (require all collection fields)
        let mut problems: Vec<String> = Vec::new();

        let mut seen = HashSet::new();
        let mut duplicates: Vec<String> = Vec::new();
        for v in &req.values {
            if !seen.insert(v.field_name.as_str()) {
                duplicates.push(v.field_name.clone());
            }
        }
        if !duplicates.is_empty() {
            problems.push(format!("Duplicate fields: {}", duplicates.join(", ")));
        }

        let allowed: HashSet<&str> = fields.iter().map(|f| f.name.as_str()).collect();

        let unknown: Vec<String> = req
            .values
            .iter()
            .filter(|v| !allowed.contains(v.field_name.as_str()))
            .map(|v| v.field_name.clone())
            .collect();
        if !unknown.is_empty() {
            problems.push(format!("Unknown fields: {}", unknown.join(", ")));
        }

        let required_names: HashSet<&str> = allowed.clone();
        let provided: HashSet<&str> = req.values.iter().map(|v| v.field_name.as_str()).collect();

        let missing: Vec<String> = required_names
            .difference(&provided)
            .cloned()
            .map(|s| s.to_string())
            .collect();
        if !missing.is_empty() {
            problems.push(format!("Missing fields: {}", missing.join(", ")));
        }

        if !problems.is_empty() {
            let msg = problems.join("; ");
            return Ok(CreateEntryResponse::BadRequest(PlainText(msg)));
        }

        let trx = db.0.begin().await.map_err(InternalServerError)?;

        // create entry
        let entry = entities::entries::ActiveModel {
            indentifier: Set(req.identifier.clone()),
            collection_id: Set(collection.id.clone()),
            created_by: Set(Uuid::from_str(&claims.sub).map_err(InternalServerError)?),

            ..Default::default()
        };
        let entry = entry.insert(&trx).await.map_err(InternalServerError)?;

        // create entry fields
        for v in req.values.iter() {
            let field = entities::fields::Entity::find()
                .filter(entities::fields::Column::CollectionId.eq(collection.id.clone()))
                .filter(entities::fields::Column::Name.eq(v.field_name.clone()))
                .one(db.0)
                .await
                .map_err(InternalServerError)?
                .ok_or_else(|| {
                    poem::Error::from_string("Field not found", poem::http::StatusCode::BAD_REQUEST)
                })?;

            let ef = match field.data_type {
                DataTypes::Relation => {
                    let value = v.value.as_str().ok_or_else(|| {
                        poem::Error::from_string(
                            "Relation field value must be a string",
                            poem::http::StatusCode::BAD_REQUEST,
                        )
                    })?;

                    let related_entry = entities::entries::Entity::find()
                        .filter(entities::entries::Column::Indentifier.eq(value))
                        .one(db.0)
                        .await
                        .map_err(InternalServerError)?
                        .ok_or_else(|| {
                            poem::Error::from_string(
                                "Related entry not found",
                                poem::http::StatusCode::BAD_REQUEST,
                            )
                        })?;

                    entities::entry_fields::ActiveModel {
                        entry_id: Set(entry.id.clone()),
                        field_id: Set(field.id.clone()),
                        value: Set(JsonValue::String(related_entry.id.to_string())),
                        ..Default::default()
                    }
                }
                DataTypes::RelationMany => {
                    let arr = v.value.as_array().ok_or_else(|| {
                        poem::Error::from_string(
                            "RelationMany field value must be an array of strings",
                            poem::http::StatusCode::BAD_REQUEST,
                        )
                    })?;

                    let mut related: Vec<String> = Vec::new();
                    for val in arr {
                        let s = val.as_str().ok_or_else(|| {
                            poem::Error::from_string(
                                "RelationMany field value must be an array of strings",
                                poem::http::StatusCode::BAD_REQUEST,
                            )
                        })?;
                        let related_entries = entities::entries::Entity::find()
                            .filter(entities::entries::Column::Indentifier.eq(s))
                            .all(db.0)
                            .await
                            .map_err(InternalServerError)?;
                        related = related_entries
                            .into_iter()
                            .map(|e| e.indentifier.to_string())
                            .collect();
                    }

                    entities::entry_fields::ActiveModel {
                        entry_id: Set(entry.id.clone()),
                        field_id: Set(field.id.clone()),
                        value: Set(JsonValue::Array(
                            related.into_iter().map(JsonValue::String).collect(),
                        )),
                        ..Default::default()
                    }
                }
                _ => entities::entry_fields::ActiveModel {
                    entry_id: Set(entry.id.clone()),
                    field_id: Set(field.id.clone()),
                    value: Set(v.value.clone()),
                    ..Default::default()
                },
            };

            ef.insert(&trx).await.map_err(InternalServerError)?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(CreateEntryResponse::Created(PlainText(
            entry.id.to_string(),
        )))
    }

    // Get an entry by id (entry-focused)
    #[oai(method = "get", path = "/:identifier")]
    async fn get_entry(
        &self,
        db: Data<&DatabaseConnection>,
        identifier: Path<String>,
        depth: Query<Option<usize>>,
    ) -> Result<Json<EntryResponse>> {
        let depth = depth.0.unwrap_or(1);
        let entries_with_fields = entities::entries::Entity::find()
            .filter(entities::entries::Column::Indentifier.eq(identifier.0.clone()))
            .find_with_related(entities::entry_fields::Entity)
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        let (entry, entry_fields) = entries_with_fields.into_iter().next().ok_or_else(|| {
            poem::Error::from_string("Entry not found", poem::http::StatusCode::NOT_FOUND)
        })?;

        // Collect unique field IDs from entry_fields and batch-load field metadata to avoid N+1 queries
        let field_ids: Vec<Uuid> = {
            let mut set = std::collections::HashSet::new();
            for ef in &entry_fields {
                set.insert(ef.field_id);
            }
            set.into_iter().collect()
        };

        let fields_models = if field_ids.is_empty() {
            Vec::new()
        } else {
            entities::fields::Entity::find()
                .filter(entities::fields::Column::Id.is_in(field_ids))
                .all(db.0)
                .await
                .map_err(InternalServerError)?
        };

        let field_map: std::collections::HashMap<Uuid, entities::fields::Model> =
            fields_models.into_iter().map(|f| (f.id, f)).collect();

        let mut fields = vec![];
        for ef in entry_fields {
            if let Some(field) = field_map.get(&ef.field_id) {
                let value = resolve_related_value(db.0, field, &ef, depth).await.map_err(|e| {
                    poem::Error::from_string(
                        e.to_string(),
                        poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                    )
                })?;
                fields.push(EntryFieldResponse {
                    field_id: ef.field_id.to_string(),
                    name: field.name.clone(),
                    value,
                    created_at: ef.created_at.and_utc(),
                });
            }
        }

        let resp = EntryResponse {
            id: entry.id.to_string(),
            created_at: entry.created_at.and_utc(),
            fields,
        };

        Ok(Json(resp))
    }

    // List entries, optionally filtered by collection name: GET /entries?collection=<name>
    #[oai(method = "get", path = "/")]
    async fn list_entries(
        &self,
        db: Data<&DatabaseConnection>,
        collection: Query<Option<String>>,
        limit: Query<Option<u64>>,
        offset: Query<Option<u64>>,
    ) -> Result<Json<Vec<String>>> {
        let limit = limit.0.unwrap_or(100);
        let offset = offset.0.unwrap_or(0);

        if let Some(collection_name) = collection.0 {
            let collection = entities::collections::Entity::find()
                .filter(entities::collections::Column::Name.eq(collection_name.clone()))
                .one(db.0)
                .await
                .map_err(InternalServerError)?
                .ok_or_else(|| {
                    poem::Error::from_string(
                        "Collection not found",
                        poem::http::StatusCode::NOT_FOUND,
                    )
                })?;

            // get field ids for collection
            let fields = entities::fields::Entity::find()
                .filter(entities::fields::Column::CollectionId.eq(collection.id.clone()))
                .all(db.0)
                .await
                .map_err(InternalServerError)?;

            let field_ids: Vec<Uuid> = fields.into_iter().map(|f| f.id).collect();

            if field_ids.is_empty() {
                return Ok(Json(Vec::new()));
            }

            let entry_fields = entities::entry_fields::Entity::find()
                .filter(entities::entry_fields::Column::FieldId.is_in(field_ids))
                .paginate(*db, limit)
                .fetch_page(offset)
                // .all(db.0)
                .await
                .map_err(InternalServerError)?;

            let mut entry_ids = entry_fields
                .into_iter()
                .map(|ef| ef.entry_id.to_string())
                .collect::<Vec<_>>();

            entry_ids.sort();
            entry_ids.dedup();

            Ok(Json(entry_ids))
        } else {
            // return all entry ids
            let entries = entities::entries::Entity::find()
                .paginate(*db, limit)
                .fetch_page(offset)
                .await
                .map_err(InternalServerError)?;

            let ids = entries.into_iter().map(|e| e.id.to_string()).collect();
            Ok(Json(ids))
        }
    }

    // Delete entry by id (entry-focused)
    #[oai(method = "delete", path = "/:id")]
    async fn delete_entry(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        id: Path<String>,
    ) -> Result<DeleteEntryResponse> {
        if !claims.has_permission("delete", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let entry_id = Uuid::from_str(&id.0).map_err(InternalServerError)?;

        let entry_opt = entities::entries::Entity::find_by_id(entry_id)
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let entry = if let Some(e) = entry_opt {
            e
        } else {
            return Ok(DeleteEntryResponse::NotFound);
        };

        let trx = db.0.begin().await.map_err(InternalServerError)?;

        // delete related entry_fields
        entities::entry_fields::Entity::delete_many()
            .filter(entities::entry_fields::Column::EntryId.eq(entry.id.clone()))
            .exec(&trx)
            .await
            .map_err(InternalServerError)?;

        // delete entry
        entities::entries::Entity::delete_by_id(entry.id)
            .exec(&trx)
            .await
            .map_err(InternalServerError)?;

        trx.commit().await.map_err(InternalServerError)?;

        Ok(DeleteEntryResponse::Deleted(PlainText(
            entry.id.to_string(),
        )))
    }

    // PATCH: update only the identifier of an entry
    #[oai(method = "patch", path = "/:id")]
    async fn patch_entry_identifier(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        id: Path<String>,
        req: Json<PatchEntryRequest>,
    ) -> Result<PatchEntryResponse> {
        if !claims.has_permission("update", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let entry_id = match Uuid::from_str(&id.0) {
            Ok(u) => u,
            Err(_) => {
                return Ok(PatchEntryResponse::BadRequest(PlainText(
                    "Invalid UUID".into(),
                )));
            }
        };

        let entry_opt = entities::entries::Entity::find_by_id(entry_id)
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let entry = if let Some(e) = entry_opt {
            e
        } else {
            return Ok(PatchEntryResponse::NotFound);
        };

        // Only update identifier
        if let Some(new_ident) = &req.identifier {
            let trx = db.0.begin().await.map_err(InternalServerError)?;
            let mut am = entry.clone().into_active_model();
            am.indentifier = Set(new_ident.clone());
            am.update(&trx).await.map_err(InternalServerError)?;
            trx.commit().await.map_err(InternalServerError)?;
        }

        Ok(PatchEntryResponse::Updated(PlainText(entry.id.to_string())))
    }

    // PUT: add or update a field value for an entry
    #[oai(method = "put", path = "/:id/fields/:field_name")]
    async fn put_entry_field(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        id: Path<String>,
        field_name: Path<String>,
        req: Json<EntryValue>,
    ) -> Result<PatchEntryResponse> {
        if !claims.has_permission("update", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let entry_id = match Uuid::from_str(&id.0) {
            Ok(u) => u,
            Err(_) => {
                return Ok(PatchEntryResponse::BadRequest(PlainText(
                    "Invalid UUID".into(),
                )));
            }
        };

        let entry_opt = entities::entries::Entity::find_by_id(entry_id)
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let entry = if let Some(e) = entry_opt {
            e
        } else {
            return Ok(PatchEntryResponse::NotFound);
        };

        // Find the field by name in the entry's collection
        let field_opt = entities::fields::Entity::find()
            .filter(entities::fields::Column::CollectionId.eq(entry.collection_id.clone()))
            .filter(entities::fields::Column::Name.eq(field_name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let field = if let Some(f) = field_opt {
            f
        } else {
            return Ok(PatchEntryResponse::BadRequest(PlainText("Field not found".to_string())));
        };

        let trx = db.0.begin().await.map_err(InternalServerError)?;

        // Try to find existing entry_field
        let ef_opt = entities::entry_fields::Entity::find()
            .filter(entities::entry_fields::Column::EntryId.eq(entry.id.clone()))
            .filter(entities::entry_fields::Column::FieldId.eq(field.id.clone()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?;

        if let Some(existing) = ef_opt {
            let mut am = existing.into_active_model();
            am.value = Set(req.value.clone());
            am.update(&trx).await.map_err(InternalServerError)?;
        } else {
            let new_ef = entities::entry_fields::ActiveModel {
                entry_id: Set(entry.id.clone()),
                field_id: Set(field.id.clone()),
                value: Set(req.value.clone()),
                ..Default::default()
            };
            new_ef.insert(&trx).await.map_err(InternalServerError)?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(PatchEntryResponse::Updated(PlainText(entry.id.to_string())))
    }



    // Get multiple entries by identifiers (batch)
    #[oai(method = "post", path = "/batch")]
    async fn batch_get_entries(
        &self,
        db: Data<&DatabaseConnection>,
        ids: Json<Vec<String>>,
        depth: Query<Option<usize>>
    ) -> Result<Json<Vec<EntryResponse>>> {
        let depth = depth.0.unwrap_or(1);
        let identifiers = ids.0;
        if identifiers.is_empty() {
            return Ok(Json(Vec::new()));
        }

        let entries_with_fields = entities::entries::Entity::find()
            .filter(entities::entries::Column::Indentifier.is_in(identifiers.clone()))
            .find_with_related(entities::entry_fields::Entity)
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        if entries_with_fields.is_empty() {
            return Ok(Json(Vec::new()));
        }

        // Collect unique field IDs across all entry_fields to batch-load metadata
        let mut field_id_set = std::collections::HashSet::new();
        for (_entry, entry_fields) in &entries_with_fields {
            for ef in entry_fields {
                field_id_set.insert(ef.field_id);
            }
        }

        let field_ids: Vec<Uuid> = field_id_set.into_iter().collect();

        let fields_models = if field_ids.is_empty() {
            Vec::new()
        } else {
            entities::fields::Entity::find()
                .filter(entities::fields::Column::Id.is_in(field_ids))
                .all(db.0)
                .await
                .map_err(InternalServerError)?
        };

        let field_map: std::collections::HashMap<Uuid, entities::fields::Model> =
            fields_models.into_iter().map(|f| (f.id, f)).collect();

        let mut responses: Vec<EntryResponse> = Vec::new();

        for (entry, entry_fields) in entries_with_fields {
            let mut fields: Vec<EntryFieldResponse> = Vec::new();
            for ef in entry_fields {
                if let Some(field) = field_map.get(&ef.field_id) {
                    let value = resolve_related_value(db.0, field, &ef, depth).await.map_err(|e| {
                        poem::Error::from_string(
                            e.to_string(),
                            poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    })?;
                    fields.push(EntryFieldResponse {
                        field_id: ef.field_id.to_string(),
                        name: field.name.clone(),
                        value: value,
                        created_at: ef.created_at.and_utc(),
                    });
                }
            }

            responses.push(EntryResponse {
                id: entry.id.to_string(),
                created_at: entry.created_at.and_utc(),
                fields,
            });
        }

        Ok(Json(responses))
    }

    #[oai(method = "post", path = "/search")]
    async fn search_entries(
        &self,
        db: Data<&DatabaseConnection>,
        req: Json<SearchEntryRequest>,
    ) -> Result<Json<Vec<Uuid>>> {
        let search_criteria = req.0;

        let limit = search_criteria.limit.unwrap_or(100);
        let offset = search_criteria.offset.unwrap_or(0);
        let start = offset.saturating_mul(limit);

        let mut query = entities::entry_fields::Entity::find()
            .left_join(entities::fields::Entity)
            .left_join(entities::entries::Entity)
            .order_by_asc(entities::entries::Column::CreatedAt);

        // Apply field-specific filters
        if let Some(searches) = search_criteria.fields {
            for search in searches {
                query = query.filter(
                    Expr::cust_with_values(
                        "to_tsvector('english', value) @@ to_tsquery('english', $1)",
                        vec![SqValue::String(Some(Box::new(search.value)))],
                    )
                    .and(entities::fields::Column::Name.eq(search.field_name)),
                );
            }
        }

        // Execute query on entry_fields (joined with entries)
        let entry_fields = query.all(db.0).await.map_err(InternalServerError)?;

        // Collect unique entry ids
        let mut entry_id_set = std::collections::HashSet::new();
        for ef in &entry_fields {
            // ef is a Model from entry_fields entity; get entry_id field
            entry_id_set.insert(ef.entry_id);
        }

        if entry_id_set.is_empty() {
            return Ok(Json(Vec::new()));
        }

        let entry_ids: Vec<Uuid> = entry_id_set.into_iter().collect();

        // Load entries matching collected ids, apply optional collection name filter, order, and paginate using limit/offset
        let mut entries_q = entities::entries::Entity::find()
            .filter(entities::entries::Column::Id.is_in(entry_ids));

        if let Some(collection_name) = search_criteria.collection {
            // either filter by collection id or join collections and filter by name — join here
            entries_q = entries_q
                .left_join(entities::collections::Entity)
                .filter(entities::collections::Column::Name.eq(collection_name));
        }

        let entries = entries_q
            .order_by_asc(entities::entries::Column::CreatedAt)
            .limit(limit)
            .offset(start)
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        let ids = entries.into_iter().map(|e| e.id).collect::<Vec<_>>();

        Ok(Json(ids))
    }
}
