use std::str::FromStr;

use crate::auth::BearerAuthorization;
use entities::{sea_orm_active_enums::DataTypes};
use migration::Expr;
use poem::{Result, error::InternalServerError, web::Data};
use poem_openapi::{
    ApiResponse, Object, OpenApi,
    param::{Path, Query},
    payload::{Json, PlainText},
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, ModelTrait, QueryFilter, Set,
    TransactionTrait, Value,
};

use uuid::Uuid;

use super::ApiTags;

pub struct CollectionsApi;

#[derive(Debug, Object)]
struct CreateCollectionRequest {
    #[oai(validator(min_length = 1))]
    name: String,
    fields: Vec<CollectionField>,
}

#[derive(Debug, serde::Serialize, Object)]
struct FieldResponse {
    id: String,
    name: String,
    data_type: DataTypes,
    created_at: String,
}

#[derive(Debug, serde::Serialize, Object)]
struct CollectionResponse {
    id: String,
    name: String,
    created_by: String,
    created_at: String,
    fields: Vec<FieldResponse>,
}

#[derive(Debug, Object)]
struct BatchGetRequest {
    names: Vec<String>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Object)]
struct CollectionField {
    #[oai(validator(min_length = 1))]
    name: String,
    data_type: DataTypes,
}

#[derive(ApiResponse)]
enum CreateCollectionResponse {
    /// Returns the created collection id
    #[oai(status = 201)]
    Created(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteCollectionResponse {
    /// Returns the deleted collection id
    #[oai(status = 200)]
    Deleted(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
}

#[derive(ApiResponse)]
enum PutFieldsResponse {
    /// Returns the updated fields
    #[oai(status = 200)]
    Put(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteFieldResponse {
    /// Returns the deleted field id
    #[oai(status = 200)]
    Deleted(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
}

#[derive(Debug, Object)]
struct PatchCollectionRequest {
    #[oai(validator(min_length = 1))]
    name: String,
}

#[derive(ApiResponse)]
enum PatchCollectionResponse {
    /// Returns the updated collection id
    #[oai(status = 200)]
    Updated(PlainText<String>),
}

#[OpenApi(prefix_path = "/collections", tag = "ApiTags::Collections")]
impl CollectionsApi {
    #[oai(method = "post", path = "/")]
    async fn create_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        req: Json<CreateCollectionRequest>,
    ) -> Result<CreateCollectionResponse> {
        if !claims.has_permission("create", "collection") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(InternalServerError)?;

        let collection = entities::collections::ActiveModel {
            name: Set(req.name.clone()),
            created_by: Set(Uuid::from_str(&claims.0.sub).map_err(InternalServerError)?),
            ..Default::default()
        };
        let collection = collection.insert(&trx).await.map_err(InternalServerError)?;

        for field in req.fields.iter() {
            let field_model = entities::fields::ActiveModel {
                collection_id: Set(collection.id.clone()),
                name: Set(field.name.clone()),
                data_type: Set(field.data_type.clone()),
                ..Default::default()
            };
            field_model
                .insert(&trx)
                .await
                .map_err(InternalServerError)?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(CreateCollectionResponse::Created(PlainText(
            collection.id.to_string(),
        )))
    }

    #[oai(method = "get", path = "/:name")]
    async fn get_collection(
        &self,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
    ) -> Result<Json<CollectionResponse>> {
        // Find collection by name instead of by UUID
        let collection = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0.clone()))
            .find_with_related(entities::fields::Entity)
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        let (collection, fields) = collection.into_iter().next().ok_or_else(|| {
            poem::Error::from_string("Collection not found", poem::http::StatusCode::NOT_FOUND)
        })?;

        let resp = CollectionResponse {
            id: collection.id.to_string(),
            name: collection.name,
            created_by: collection.created_by.to_string(),
            created_at: collection.created_at.to_string(),
            fields: fields
                .into_iter()
                .map(|f| FieldResponse {
                    id: f.id.to_string(),
                    name: f.name,
                    data_type: f.data_type,
                    created_at: f.created_at.to_string(),
                })
                .collect(),
        };

        Ok(Json(resp))
    }

    #[oai(method = "get", path = "/")]
    async fn list_collections(
        &self,
        db: Data<&DatabaseConnection>,
        search: Query<Option<String>>,
    ) -> Result<Json<Vec<String>>> {
        let mut query = entities::collections::Entity::find();

        if let Some(term) = search.0 {
            query = query.filter(Expr::cust_with_values(
                "name @@ to_tsquery('english', $1",
                vec![Value::String(Some(Box::new(term)))],
            ));
        }

        let cols = query.all(db.0).await.map_err(InternalServerError)?;

        let names = cols.into_iter().map(|c| c.name.to_string()).collect();

        Ok(Json(names))
    }

    #[oai(method = "post", path = "/batch")]
    async fn batch_get_collections(
        &self,
        db: Data<&DatabaseConnection>,
        req: Json<BatchGetRequest>,
    ) -> Result<Json<Vec<CollectionResponse>>> {
        // Parse ids into Uuid list, skipping invalid ids

        let collections = entities::collections::Entity::find()
            .find_with_related(entities::fields::Entity)
            .filter(entities::collections::Column::Name.is_in(req.names.clone()))
            .all(db.0)
            .await
            .map_err(InternalServerError)?;

        let result = collections
            .into_iter()
            .map(|(collection, fields)| {
                let fields_resp = fields
                    .into_iter()
                    .map(|f| FieldResponse {
                        id: f.id.to_string(),
                        name: f.name,
                        data_type: f.data_type,
                        created_at: f.created_at.to_string(),
                    })
                    .collect();

                CollectionResponse {
                    id: collection.id.to_string(),
                    name: collection.name,
                    created_by: collection.created_by.to_string(),
                    created_at: collection.created_at.to_string(),
                    fields: fields_resp,
                }
            })
            .collect();

        Ok(Json(result))
    }

    #[oai(method = "delete", path = "/:name")]
    async fn delete_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
    ) -> Result<DeleteCollectionResponse> {
        if !claims.has_permission("delete", "collection") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let collection_opt = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let collection = if let Some(c) = collection_opt {
            c
        } else {
            return Ok(DeleteCollectionResponse::NotFound);
        };

        entities::collections::Entity::delete_by_id(collection.id)
            .exec(db.0)
            .await
            .map_err(InternalServerError)?;

        Ok(DeleteCollectionResponse::Deleted(PlainText(
            collection.id.to_string(),
        )))
    }

    #[oai(method = "put", path = "/:name/fields")]
    async fn add_fields_to_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
        req: Json<CollectionField>,
    ) -> Result<PutFieldsResponse> {
        if !claims.has_permission("update", "collection") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let collection = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?
            .ok_or_else(|| {
                poem::Error::from_string("Collection not found", poem::http::StatusCode::NOT_FOUND)
            })?;

        let trx = db.0.begin().await.map_err(InternalServerError)?;

        let existing_field = entities::fields::Entity::find()
            .left_join(entities::collections::Entity)
            .filter(entities::fields::Column::Name.eq(req.name.clone()))
            .filter(entities::collections::Column::Name.eq(name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        if let Some(existing_field) = existing_field {
            existing_field
                .delete(&trx)
                .await
                .map_err(InternalServerError)?;
        }

        let field = entities::fields::ActiveModel {
            collection_id: Set(collection.id.clone()),
            name: Set(req.name.clone()),
            data_type: Set(req.data_type.clone()),
            ..Default::default()
        };
        let field = field.insert(&trx).await.map_err(InternalServerError)?;

        let entries = entities::entries::Entity::find()
            .filter(entities::entries::Column::CollectionId.eq(collection.id.clone()))
            .all(&trx)
            .await
            .map_err(InternalServerError)?;
        for entry in entries {
            let entry_field = entities::entry_fields::ActiveModel {
                entry_id: Set(entry.id.clone()),
                field_id: Set(field.id.clone()),
                value: Set(serde_json::Value::Null),
                ..Default::default()
            };
            entry_field
                .insert(&trx)
                .await
                .map_err(InternalServerError)?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(PutFieldsResponse::Put(PlainText(field.name.to_string())))
    }

    #[oai(method = "delete", path = "/:name/fields/:field_name")]
    async fn delete_field_from_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
        field_name: Path<String>,
    ) -> Result<DeleteFieldResponse> {
        if !claims.has_permission("update", "collection") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let field_opt = entities::fields::Entity::find()
            .left_join(entities::collections::Entity)
            .filter(entities::collections::Column::Name.eq(name.0.clone()))
            .filter(entities::fields::Column::Name.eq(field_name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?;

        let field = if let Some(f) = field_opt {
            f
        } else {
            return Ok(DeleteFieldResponse::NotFound);
        };
        let trx = db.begin().await.map_err(InternalServerError)?;

        entities::fields::Entity::delete_by_id(field.id)
            .exec(&trx)
            .await
            .map_err(InternalServerError)?;

        let entries = entities::entries::Entity::find()
            .filter(entities::entries::Column::CollectionId.eq(field.collection_id.clone()))
            .all(&trx)
            .await
            .map_err(InternalServerError)?;

        for entry in entries {
            entities::entry_fields::Entity::delete_many()
                .filter(entities::entry_fields::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_fields::Column::FieldId.eq(field.id.clone()))
                .exec(&trx)
                .await
                .map_err(InternalServerError)?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(DeleteFieldResponse::Deleted(PlainText(
            field.id.to_string(),
        )))
    }

    #[oai(method = "patch", path = "/:name")]
    async fn patch_collection_name(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
        req: Json<PatchCollectionRequest>,
    ) -> Result<PatchCollectionResponse> {
        if !claims.has_permission("update", "collection") {
            return Err(poem::Error::from_string(
                "Forbidden",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let collection = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0.clone()))
            .one(db.0)
            .await
            .map_err(InternalServerError)?
            .ok_or_else(|| {
                poem::Error::from_string("Collection not found", poem::http::StatusCode::NOT_FOUND)
            })?;

        let updated = entities::collections::ActiveModel {
            id: Set(collection.id.clone()),
            name: Set(req.name.clone()),
            ..Default::default()
        }
        .update(db.0)
        .await
        .map_err(InternalServerError)?;

        Ok(PatchCollectionResponse::Updated(PlainText(
            updated.id.to_string(),
        )))
    }
}
