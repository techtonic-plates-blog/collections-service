//! Core Entry API endpoints for create, get, list, delete, patch, and put operations

use poem::{Result, error::InternalServerError, web::Data};
use poem_openapi::{
    OpenApi,
    param::{Path, Query},
    payload::{Json, PlainText},
};
use uuid::Uuid;
use crate::auth::BearerAuthorization;
use crate::routes::entries::entries_types::*;
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait, ActiveModelTrait, IntoActiveModel
};
use serde_json::Value as JsonValue;
use std::str::FromStr;

pub struct EntriesApi;

#[OpenApi(prefix_path = "/entries", tag = "crate::routes::ApiTags::Entries")]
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

        let mut seen = std::collections::HashSet::new();
        let mut duplicates: Vec<String> = Vec::new();
        for v in &req.values {
            if !seen.insert(v.field_name.as_str()) {
                duplicates.push(v.field_name.clone());
            }
        }
        if !duplicates.is_empty() {
            problems.push(format!("Duplicate fields: {}", duplicates.join(", ")));
        }

        let allowed: std::collections::HashSet<&str> =
            fields.iter().map(|f| f.name.as_str()).collect();

        let unknown: Vec<String> = req
            .values
            .iter()
            .filter(|v| !allowed.contains(v.field_name.as_str()))
            .map(|v| v.field_name.clone())
            .collect();
        if !unknown.is_empty() {
            problems.push(format!("Unknown fields: {}", unknown.join(", ")));
        }

        let required_names: std::collections::HashSet<&str> = allowed.clone();
        let provided: std::collections::HashSet<&str> =
            req.values.iter().map(|v| v.field_name.as_str()).collect();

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
            indentifier: sea_orm::Set(req.identifier.clone()),
            collection_id: sea_orm::Set(collection.id.clone()),
            created_by: sea_orm::Set(
                uuid::Uuid::from_str(&claims.sub).map_err(InternalServerError)?,
            ),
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
                entities::sea_orm_active_enums::DataTypes::Relation => {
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
                        entry_id: sea_orm::Set(entry.id.clone()),
                        field_id: sea_orm::Set(field.id.clone()),
                        value: sea_orm::Set(JsonValue::String(related_entry.id.to_string())),
                        ..Default::default()
                    }
                }
                entities::sea_orm_active_enums::DataTypes::RelationMany => {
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
                        entry_id: sea_orm::Set(entry.id.clone()),
                        field_id: sea_orm::Set(field.id.clone()),
                        value: sea_orm::Set(JsonValue::Array(
                            related.into_iter().map(JsonValue::String).collect(),
                        )),
                        ..Default::default()
                    }
                }
                _ => entities::entry_fields::ActiveModel {
                    entry_id: sea_orm::Set(entry.id.clone()),
                    field_id: sea_orm::Set(field.id.clone()),
                    value: sea_orm::Set(v.value.clone()),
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

    /// Get an entry by collection name and identifier
    #[oai(method = "get", path = "/:collection/:identifier")]
    async fn get_entry(
        &self,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        identifier: Path<String>,
        depth: Query<Option<usize>>,
    ) -> Result<Json<EntryResponse>> {
        let depth = depth.0.unwrap_or(1);

        let entries_with_fields = entities::entries::Entity::find()
            .left_join(entities::collections::Entity)
            .filter(entities::entries::Column::Indentifier.eq(identifier.0.clone()))
            .filter(entities::collections::Column::Name.eq(collection.0.clone()))
            .find_with_related(entities::entry_fields::Entity)
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        let (entry, entry_fields) = entries_with_fields.into_iter().next().ok_or_else(|| {
            poem::Error::from_string("Entry not found", poem::http::StatusCode::NOT_FOUND)
        })?;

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
                let value = crate::routes::entries::entries_types::resolve_related_value(
                    db.0, field, &ef, depth,
                )
                .await
                .map_err(|e| {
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

    /// List entries, optionally filtered by collection name
    #[oai(method = "get", path = "/")]
    async fn list_entries(
        &self,
        db: Data<&DatabaseConnection>,
        collection: Query<Option<String>>,
        limit: Query<Option<u64>>,
        offset: Query<Option<u64>>,
    ) -> Result<Json<Vec<EntryListItem>>> {
        let limit = limit.0.unwrap_or(100);
        let offset = offset.0.unwrap_or(0);

        let mut results = Vec::new();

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

            let entries = entities::entries::Entity::find()
                .filter(entities::entries::Column::CollectionId.eq(collection.id.clone()))
                .order_by_asc(entities::entries::Column::CreatedAt)
                .limit(limit)
                .offset(offset)
                .all(db.0)
                .await
                .map_err(InternalServerError)?;

            for entry in entries {
                results.push(EntryListItem {
                    collection: collection_name.clone(),
                    identifier: entry.indentifier,
                });
            }
        } else {
            let entries = entities::entries::Entity::find()
                .order_by_asc(entities::entries::Column::CreatedAt)
                .limit(limit)
                .offset(offset)
                .all(db.0)
                .await
                .map_err(InternalServerError)?;

            let collection_ids: Vec<Uuid> = entries.iter().map(|e| e.collection_id).collect();
            let collections = if collection_ids.is_empty() {
                Vec::new()
            } else {
                entities::collections::Entity::find()
                    .filter(entities::collections::Column::Id.is_in(collection_ids.clone()))
                    .all(db.0)
                    .await
                    .map_err(InternalServerError)?
            };
            let collection_map: std::collections::HashMap<Uuid, String> =
                collections.into_iter().map(|c| (c.id, c.name)).collect();

            for entry in entries {
                let collection_name = collection_map
                    .get(&entry.collection_id)
                    .cloned()
                    .unwrap_or_default();
                results.push(EntryListItem {
                    collection: collection_name,
                    identifier: entry.indentifier,
                });
            }
        }
        Ok(Json(results))
    }

    /// Delete entry by collection name and identifier
    #[oai(method = "delete", path = "/:collection/:identifier")]
    async fn delete_entry(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        identifier: Path<String>,
    ) -> Result<DeleteEntryResponse> {
        if !claims.has_permission("delete", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let entry_opt = entities::entries::Entity::find()
            .left_join(entities::collections::Entity)
            .filter(entities::entries::Column::Indentifier.eq(identifier.0.clone()))
            .filter(entities::collections::Column::Name.eq(collection.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let entry = if let Some(e) = entry_opt {
            e
        } else {
            return Ok(DeleteEntryResponse::NotFound);
        };

        let trx = db.0.begin().await.map_err(InternalServerError)?;

        entities::entry_fields::Entity::delete_many()
            .filter(entities::entry_fields::Column::EntryId.eq(entry.id.clone()))
            .exec(&trx)
            .await
            .map_err(InternalServerError)?;

        entities::entries::Entity::delete_by_id(entry.id)
            .exec(&trx)
            .await
            .map_err(InternalServerError)?;

        trx.commit().await.map_err(InternalServerError)?;

        Ok(DeleteEntryResponse::Deleted(PlainText(
            entry.id.to_string(),
        )))
    }

    /// PATCH: update only the identifier of an entry
    #[oai(method = "patch", path = "/:collection/:identifier")]
    async fn patch_entry_identifier(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        identifier: Path<String>,
        req: Json<PatchEntryRequest>,
    ) -> Result<PatchEntryResponse> {
        if !claims.has_permission("update", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let entry_opt = entities::entries::Entity::find()
            .left_join(entities::collections::Entity)
            .filter(entities::entries::Column::Indentifier.eq(identifier.0.clone()))
            .filter(entities::collections::Column::Name.eq(collection.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let entry = if let Some(e) = entry_opt {
            e
        } else {
            return Ok(PatchEntryResponse::NotFound);
        };

        if let Some(new_ident) = &req.identifier {
            let trx = db.0.begin().await.map_err(InternalServerError)?;
            let mut am = entry.clone().into_active_model();
            am.indentifier = sea_orm::Set(new_ident.clone());
            am.update(&trx).await.map_err(InternalServerError)?;
            trx.commit().await.map_err(InternalServerError)?;
        }

        Ok(PatchEntryResponse::Updated(PlainText(entry.id.to_string())))
    }

    /// PUT: add or update a field value for an entry
    #[oai(method = "put", path = "/:collection/:identifier/fields/:field_name")]
    async fn put_entry_field(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        identifier: Path<String>,
        field_name: Path<String>,
        req: Json<EntryValue>,
    ) -> Result<PatchEntryResponse> {
        if !claims.has_permission("update", "entry") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let entry_opt = entities::entries::Entity::find()
            .left_join(entities::collections::Entity)
            .filter(entities::entries::Column::Indentifier.eq(identifier.0.clone()))
            .filter(entities::collections::Column::Name.eq(collection.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let entry = if let Some(e) = entry_opt {
            e
        } else {
            return Ok(PatchEntryResponse::NotFound);
        };

        let field_opt = entities::fields::Entity::find()
            .filter(entities::fields::Column::CollectionId.eq(entry.collection_id.clone()))
            .filter(entities::fields::Column::Name.eq(field_name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let field = if let Some(f) = field_opt {
            f
        } else {
            return Ok(PatchEntryResponse::BadRequest(PlainText(
                "Field not found".to_string(),
            )));
        };

        let trx = db.0.begin().await.map_err(InternalServerError)?;

        let ef_opt = entities::entry_fields::Entity::find()
            .filter(entities::entry_fields::Column::EntryId.eq(entry.id.clone()))
            .filter(entities::entry_fields::Column::FieldId.eq(field.id.clone()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?;

        if let Some(existing) = ef_opt {
            let mut am = existing.into_active_model();
            am.value = sea_orm::Set(req.value.clone());
            am.update(&trx).await.map_err(InternalServerError)?;
        } else {
            let new_ef = entities::entry_fields::ActiveModel {
                entry_id: sea_orm::Set(entry.id.clone()),
                field_id: sea_orm::Set(field.id.clone()),
                value: sea_orm::Set(req.value.clone()),
                ..Default::default()
            };
            new_ef.insert(&trx).await.map_err(InternalServerError)?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(PatchEntryResponse::Updated(PlainText(entry.id.to_string())))
    }
}
