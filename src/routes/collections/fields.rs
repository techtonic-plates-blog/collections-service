use std::{ops::Deref, str::FromStr};

use entities::sea_orm_active_enums::DataTypes;
use poem::{Result, error::InternalServerError, web::Data};
use poem_openapi::{param::Path, payload::Json, ApiResponse, Object, OpenApi};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, ModelTrait,
    QueryFilter, TransactionTrait,
};
use uuid::Uuid;

use crate::{auth::BearerAuthorization};

#[derive(Object)]
struct PutFieldRequest {
    data_type: DataTypes,
}
#[derive(ApiResponse)]
enum PutFieldResponse {
    #[oai(status = 200)]
    Ok,
    #[oai(status = 404)]
    NotFound,
}

pub struct CollectionFieldsApi;

#[OpenApi(
    prefix_path = "/collections",
    tag = "crate::routes::ApiTags::Collections"
)]
impl CollectionFieldsApi {
    #[oai(path = "/:collection/:field_name", method = "put")]
    async fn put_field(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        field_name: Path<String>,
        field: Json<PutFieldRequest>,
    ) -> Result<PutFieldResponse> {
        if !claims.has_permission("update", "collection") {
            return Err(poem::Error::from_string(
                "Permission denied",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(InternalServerError)?;

        let Some(collection) = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(collection.deref()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(PutFieldResponse::NotFound);
        };

        if collection.created_by != Uuid::from_str(&claims.sub).map_err(InternalServerError)? {
            if !claims.has_permission_with_scope("update", "collection", "any") {
                return Err(poem::Error::from_string(
                    "Permission denied",
                    poem::http::StatusCode::FORBIDDEN,
                ));
            }
        }

        let existing_field = entities::fields::Entity::find()
            .filter(entities::fields::Column::CollectionId.eq(collection.id))
            .filter(entities::fields::Column::Name.eq(field_name.clone()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?;

        if let Some(existing_field) = existing_field {
            existing_field
                .delete(&trx)
                .await
                .map_err(InternalServerError)?;
        }

        let field = entities::fields::ActiveModel {
            collection_id: Set(collection.id),
            name: Set(field_name.clone()),
            data_type: Set(field.data_type.clone()),
            ..Default::default()
        };

        field.insert(&trx).await.map_err(InternalServerError)?;

        trx.commit().await.map_err(InternalServerError)?;

        Ok(PutFieldResponse::Ok)
    }

}
