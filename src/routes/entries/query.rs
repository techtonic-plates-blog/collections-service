use poem::{Result, error::InternalServerError, web::Data};
use poem_openapi::{OpenApi, param::Query, payload::Json};
use sea_orm::{DatabaseConnection, EntityTrait, ColumnTrait, QueryFilter, QueryOrder, QuerySelect};
use crate::routes::entries::entries_types::*;
use uuid::Uuid;

pub struct EntryQueryApi;

#[OpenApi(prefix_path = "/entries", tag = "crate::routes::ApiTags::Entries")]
impl EntryQueryApi {
    /// Get multiple entries by collection name and identifier (batch)
    #[oai(method = "post", path = "/batch")]
    async fn batch_get_entries(
        &self,
        db: Data<&DatabaseConnection>,
        items: Json<Vec<EntryListItem>>,
        depth: Query<Option<usize>>
    ) -> Result<Json<Vec<EntryResponse>>> {
        let depth = depth.0.unwrap_or(1);
        let batch_items = items.0;
        if batch_items.is_empty() {
            return Ok(Json(Vec::new()));
        }

        
        let mut queries = Vec::new();
        for item in &batch_items {
            queries.push((item.collection.clone(), item.identifier.clone()));
        }

        
        let collection_names: Vec<String> = batch_items.iter().map(|i| i.collection.clone()).collect();
        let collections = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.is_in(collection_names.clone()))
            .all(db.0)
            .await
            .map_err(InternalServerError)?;
        let collection_map: std::collections::HashMap<String, Uuid> =
            collections.into_iter().map(|c| (c.name, c.id)).collect();

        
        let mut entry_filters = Vec::new();
        for (collection_name, identifier) in queries {
            if let Some(collection_id) = collection_map.get(&collection_name) {
                entry_filters.push((collection_id.clone(), identifier));
            }
        }
        if entry_filters.is_empty() {
            return Ok(Json(Vec::new()));
        }

        
        let mut entry_ids = Vec::new();
        for (collection_id, identifier) in &entry_filters {
            let entries = entities::entries::Entity::find()
                .filter(entities::entries::Column::CollectionId.eq(collection_id.clone()))
                .filter(entities::entries::Column::Indentifier.eq(identifier.clone()))
                .all(db.0)
                .await
                .map_err(InternalServerError)?;
            for entry in entries {
                entry_ids.push(entry.id);
            }
        }
        if entry_ids.is_empty() {
            return Ok(Json(Vec::new()));
        }

        let entries_with_fields = entities::entries::Entity::find()
            .filter(entities::entries::Column::Id.is_in(entry_ids.clone()))
            .find_with_related(entities::entry_fields::Entity)
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        if entries_with_fields.is_empty() {
            return Ok(Json(Vec::new()));
        }

        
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

    /// Search entries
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
                    sea_orm::sea_query::Expr::cust_with_values(
                        "to_tsvector('english', value) @@ to_tsquery('english', $1)",
                        vec![sea_orm::sea_query::Value::String(Some(Box::new(search.value)))]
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
            entry_id_set.insert(ef.entry_id);
        }

        if entry_id_set.is_empty() {
            return Ok(Json(Vec::new()));
        }

        let entry_ids: Vec<Uuid> = entry_id_set.into_iter().collect();

        
        let mut entries_q = entities::entries::Entity::find()
            .filter(entities::entries::Column::Id.is_in(entry_ids));

        if let Some(collection_name) = search_criteria.collection {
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
