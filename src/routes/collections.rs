use std::str::FromStr;

use chrono::{DateTime, Utc};
use entities::sea_orm_active_enums::DataTypes;
use poem::{
    Result,
    error::InternalServerError,
    web::{Data, Query},
};
use poem_openapi::{
    ApiResponse, Enum, Object, OpenApi,
    param::Path,
    payload::{Json, PlainText},
};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel, ModelTrait, PaginatorTrait, QueryFilter, QueryOrder, TransactionTrait,
    sea_query::Expr,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::BearerAuthorization;

mod entries;
mod fields;

#[derive(Object)]
struct CollectionField {
    name: String,
    data_type: DataTypes,
}

#[derive(Object)]
struct CreateCollectionRequest {
    name: String,
    fields: Vec<CollectionField>,
}

#[derive(ApiResponse)]
enum CreateCollectionResponse {
    #[oai(status = 201)]
    Created(PlainText<String>),
}

#[derive(Enum, Serialize, Deserialize)]
enum ListCollectionOrderBy {
    Asc,
    Desc,
}
#[derive(ApiResponse)]
enum ListCollectionsResponse {
    #[oai(status = 200)]
    Ok(Json<Vec<String>>),
}

#[derive(ApiResponse)]
enum GetCollectionResponse {
    #[oai(status = 200)]
    Ok(Json<entities::collections::Model>),
    #[oai(status = 404)]
    NotFound,
}

#[derive(ApiResponse)]
enum DeleteCollectionResponse {
    #[oai(status = 204)]
    NoContent,
    #[oai(status = 404)]
    NotFound,
}

#[derive(Object)]
struct PatchCollectionRequest {
    name: String,
}
#[derive(ApiResponse)]
enum PatchCollectionResponse {
    #[oai(status = 200)]
    Ok,
    #[oai(status = 404)]
    NotFound,
}

pub struct CollectionsApi;

#[OpenApi(
    prefix_path = "/collections",
    tag = "crate::routes::ApiTags::Collections"
)]
impl CollectionsApi {
    #[oai(path = "/", method = "post")]
    async fn create_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        req: Json<CreateCollectionRequest>,
    ) -> Result<CreateCollectionResponse> {
        if !claims.has_permission("create", "collection") {
            return Err(poem::Error::from_string(
                "Permission denied",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(|e| {
            poem::Error::from_string(
                format!("Database transaction error: {}", e),
                poem::http::StatusCode::INTERNAL_SERVER_ERROR,
            )
        })?;

        let collection = entities::collections::ActiveModel {
            name: Set(req.name.clone()),
            created_by: Set(uuid::Uuid::from_str(&claims.sub).map_err(InternalServerError)?), // Assuming at least one field is provided
            ..Default::default()
        };

        let inserted_collection = collection.insert(&trx).await.map_err(InternalServerError)?;

        let fields = {
            let mut f = vec![];
            for field in &req.fields {
                f.push(entities::fields::ActiveModel {
                    name: Set(field.name.clone()),
                    data_type: Set(field.data_type.clone()),
                    collection_id: Set(inserted_collection.id.clone()), // Use inserted_collection.id
                    ..Default::default()
                });
            }
            f
        };

        entities::fields::Entity::insert_many(fields)
            .exec(&trx)
            .await
            .map_err(InternalServerError)?;

        trx.commit().await.map_err(InternalServerError)?;

        Ok(CreateCollectionResponse::Created(PlainText(format!(
            "{}",
            inserted_collection.name
        ))))
    }

    #[oai(path = "/", method = "get")]
    async fn list_collections(
        &self,
        db: Data<&DatabaseConnection>,
        name: Query<Option<String>>,
        start_date: Query<Option<DateTime<Utc>>>,
        end_date: Query<Option<DateTime<Utc>>>,
        page_size: Query<Option<u64>>,
        page: Query<Option<u64>>,
        order_by: Query<Option<ListCollectionOrderBy>>,
    ) -> Result<ListCollectionsResponse> {
        let page = page.0.unwrap_or(1);
        let page_size = page_size.0.unwrap_or(10);

        let mut query = entities::collections::Entity::find();

        if let Some(name) = name.0 {
            query = query.filter(Expr::cust_with_values(
                "to_tsvector('english', name) @@ to_tsquery('english', $1)",
                vec![sea_orm::Value::String(Some(Box::new(name)))],
            ));
        }
        if let Some(start_date) = start_date.0 {
            query = query.filter(entities::collections::Column::CreatedAt.gte(start_date));
        }
        if let Some(end_date) = end_date.0 {
            query = query.filter(entities::collections::Column::CreatedAt.lte(end_date));
        }

        if let Some(order) = order_by.0 {
            query = match order {
                ListCollectionOrderBy::Asc => query.order_by(
                    entities::collections::Column::CreatedAt,
                    sea_orm::Order::Asc,
                ),
                ListCollectionOrderBy::Desc => query.order_by(
                    entities::collections::Column::CreatedAt,
                    sea_orm::Order::Desc,
                ),
            };
        }
        let collections = query
            .paginate(*db, page_size)
            .fetch_page(page - 1)
            .await
            .map_err(InternalServerError)?
            .into_iter()
            .map(|e| e.name)
            .collect::<Vec<_>>();

        Ok(ListCollectionsResponse::Ok(Json(collections)))
    }

    #[oai(path = "/:name", method = "get")]
    async fn get_collection(
        &self,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
    ) -> Result<GetCollectionResponse> {
        let collection = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0))
            .one(*db)
            .await
            .map_err(InternalServerError)?;
        if let Some(collection) = collection {
            Ok(GetCollectionResponse::Ok(Json(collection)))
        } else {
            Ok(GetCollectionResponse::NotFound)
        }
    }

    #[oai(path = "/:name", method = "delete")]
    async fn delete_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
    ) -> Result<DeleteCollectionResponse> {
        if !claims.has_permission("delete", "collection") {
            return Err(poem::Error::from_string(
                "Permission denied",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(InternalServerError)?;

        let collection = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0))
            .one(&trx)
            .await
            .map_err(InternalServerError)?;

        if let Some(collection) = collection {
            if collection.created_by != Uuid::from_str(&claims.sub).map_err(InternalServerError)? {
                if !claims.has_permission_with_scope("delete", "collection", "any") {
                    return Err(poem::Error::from_string(
                        "Permission denied",
                        poem::http::StatusCode::FORBIDDEN,
                    ));
                }
            }

            collection.delete(&trx).await.map_err(InternalServerError)?;
            trx.commit().await.map_err(InternalServerError)?;
            Ok(DeleteCollectionResponse::NoContent)
        } else {
            Ok(DeleteCollectionResponse::NotFound)
        }
    }

    #[oai(path = "/:name", method = "patch")]
    async fn patch_collection(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        name: Path<String>,
        req: Json<PatchCollectionRequest>,
    ) -> Result<PatchCollectionResponse> {
        if !claims.has_permission("update", "collection") {
            return Err(poem::Error::from_string(
                "Permission denied",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(InternalServerError)?;

        let Some(collection) = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(name.0))
            .one(&trx)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(PatchCollectionResponse::NotFound);
        };

        if collection.created_by != Uuid::from_str(&claims.sub).map_err(InternalServerError)? {
            if !claims.has_permission_with_scope("update", "collection", "any") {
                return Err(poem::Error::from_string(
                    "Permission denied",
                    poem::http::StatusCode::FORBIDDEN,
                ));
            }
        }

        let mut active_model = collection.into_active_model();

        active_model.name = Set(req.name.clone());

        active_model
            .update(&trx)
            .await
            .map_err(InternalServerError)?;

        Ok(PatchCollectionResponse::Ok)
    }
}

pub fn api() -> impl OpenApi {
    (
        CollectionsApi,
        fields::CollectionFieldsApi,
        entries::EntriesApi,
    )
}
