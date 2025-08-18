use std::str::FromStr;

use crate::auth::BearerAuthorization;
use chrono::{DateTime, Utc};
use entities::sea_orm_active_enums::DataTypes;
use migration::Expr;
use poem::{Result, error::InternalServerError, web::Data};
use poem_openapi::{
    ApiResponse, Enum, Object, OpenApi,
    param::{Path, Query},
    payload::{Json, PlainText},
};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, TransactionTrait,
};
use typst_as_lib::TypstEngine;
use uuid::Uuid;

#[derive(Object)]
struct CreateEntryRequestField {
    field_name: String,
    value: serde_json::Value,
}

#[derive(Object)]
struct CreateEntryRequest {
    name: String,
    fields: Vec<CreateEntryRequestField>,
}

#[derive(ApiResponse)]
enum CreateEntryResponse {
    #[oai(status = 200)]
    Ok(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
}

#[derive(Enum, PartialEq, Eq)]
enum PatchEntryFieldOps {
    Add,
    Remove,
    Replace,
}

#[derive(Object)]
struct PatchEntryFieldRequest {
    op: PatchEntryFieldOps,
    value: serde_json::Value,
}

#[derive(Object)]
struct GetEntryData {
    entry: entities::entries::Model,
    values: Vec<serde_json::Value>,
}

#[derive(ApiResponse)]
enum GetEntryResponse {
    #[oai(status = 200)]
    Ok(Json<GetEntryData>),
    #[oai(status = 404)]
    NotFound,
}

pub struct EntriesApi;

#[derive(Object)]
struct ReplaceEntryFieldRequest {
    value: serde_json::Value,
}

#[derive(ApiResponse)]
enum ReplaceEntryFieldResponse {
    #[oai(status = 200)]
    Ok(PlainText<String>),
    #[oai(status = 404)]
    NotFound,
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListEntriesResponse {
    #[oai(status = 200)]
    Ok(Json<Vec<String>>),
    #[oai(status = 404)]
    NotFound,
}

#[OpenApi(prefix_path = "/collections", tag = "crate::routes::ApiTags::Entries")]
impl EntriesApi {
    #[oai(path = "/:collection/entries", method = "post")]
    async fn create_entry(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        req: Json<CreateEntryRequest>,
    ) -> Result<CreateEntryResponse> {
        if !claims.has_permission("create", "entry") {
            return Err(poem::Error::from_string(
                "Permission denied",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(InternalServerError)?;

        let Some(collection) = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(collection.clone()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(CreateEntryResponse::NotFound);
        };

        if collection.created_by != Uuid::from_str(&claims.sub).map_err(InternalServerError)? {
            if !claims.has_permission_with_scope("create", "entry", "any") {
                return Err(poem::Error::from_string(
                    "Permission denied",
                    poem::http::StatusCode::FORBIDDEN,
                ));
            }
        }

        let entry = entities::entries::ActiveModel {
            name: Set(req.name.clone()),
            collection_id: Set(collection.id),
            created_by: Set(Uuid::from_str(&claims.sub).map_err(InternalServerError)?),
            ..Default::default()
        };

        let entry = entry.insert(&trx).await.map_err(InternalServerError)?;

        let field_names = req
            .fields
            .iter()
            .map(|f| f.field_name.clone())
            .collect::<Vec<_>>();

        let fields = entities::fields::Entity::find()
            .filter(entities::fields::Column::Name.is_in(field_names.clone()))
            .all(&trx)
            .await
            .map_err(InternalServerError)?;
        let found_field_names = fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>();

        let non_existant = field_names
            .into_iter()
            .filter(|f| !found_field_names.contains(f))
            .collect::<Vec<_>>();

        if !non_existant.is_empty() {
            let mut message = String::new();
            for field in non_existant {
                message.push_str(&format!("Field '{}' does not exist\n", field));
            }

            return Ok(CreateEntryResponse::BadRequest(PlainText(message)));
        }

        for field in fields {
            let value = req
                .fields
                .iter()
                .find(|f| f.field_name == field.name)
                .unwrap()
                .value
                .clone();
            create_entry_field_value(&trx, &entry.id, &field, &value).await?;
        }

        trx.commit().await.map_err(InternalServerError)?;

        Ok(CreateEntryResponse::Ok(PlainText(entry.name)))
    }

    #[oai(path = "/:collection/entries/:id/:field", method = "put")]
    async fn replace_entry_field(
        &self,
        claims: BearerAuthorization,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        id: Path<String>,
        field: Path<String>,
        value: Json<ReplaceEntryFieldRequest>,
    ) -> Result<ReplaceEntryFieldResponse> {
        if !claims.has_permission("update", "entry") {
            return Err(poem::Error::from_string(
                "Permission denied",
                poem::http::StatusCode::FORBIDDEN,
            ));
        }

        let trx = db.begin().await.map_err(InternalServerError)?;

        let Some(collection) = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(collection.clone()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(ReplaceEntryFieldResponse::NotFound);
        };

        let Some(entry) = entities::entries::Entity::find()
            .filter(entities::entries::Column::Id.eq(id.clone()))
            .filter(entities::entries::Column::CollectionId.eq(collection.id))
            .one(&trx)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(ReplaceEntryFieldResponse::NotFound);
        };

        let Some(field_model) = entities::fields::Entity::find()
            .filter(entities::fields::Column::Name.eq(field.clone()))
            .one(&trx)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(ReplaceEntryFieldResponse::BadRequest(PlainText(format!(
                "Field '{}' does not exist",
                field.0
            ))));
        };

        // Remove existing value
        match field_model.data_type {
            entities::sea_orm_active_enums::DataTypes::Text => {
                let _ = entities::entry_text_values::Entity::delete_many()
                    .filter(entities::entry_text_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_text_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::TypstText => {
                let _ = entities::entry_typst_text_values::Entity::delete_many()
                    .filter(entities::entry_typst_text_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_typst_text_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::Boolean => {
                let _ = entities::entry_boolean_values::Entity::delete_many()
                    .filter(entities::entry_boolean_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_boolean_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::Number => {
                let _ = entities::entry_number_values::Entity::delete_many()
                    .filter(entities::entry_number_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_number_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::Relation => {
                let _ = entities::entry_relation_values::Entity::delete_many()
                    .filter(
                        entities::entry_relation_values::Column::FromEntryId.eq(entry.id.clone()),
                    )
                    .filter(entities::entry_relation_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::DateTime => {
                let _ = entities::entry_date_time_values::Entity::delete_many()
                    .filter(entities::entry_date_time_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_date_time_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::TextList => {
                let _ = entities::entry_text_list_values::Entity::delete_many()
                    .filter(entities::entry_text_list_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_text_list_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::NumberList => {
                let _ = entities::entry_number_list_values::Entity::delete_many()
                    .filter(
                        entities::entry_number_list_values::Column::EntryId.eq(entry.id.clone()),
                    )
                    .filter(entities::entry_number_list_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            entities::sea_orm_active_enums::DataTypes::Object => {
                let _ = entities::entry_object_values::Entity::delete_many()
                    .filter(entities::entry_object_values::Column::EntryId.eq(entry.id.clone()))
                    .filter(entities::entry_object_values::Column::FieldId.eq(field_model.id))
                    .exec(&trx)
                    .await;
            }
            
        }

        create_entry_field_value(&trx, &entry.id, &field_model, &value.value).await?;

        trx.commit().await.map_err(InternalServerError)?;
        Ok(ReplaceEntryFieldResponse::Ok(PlainText(entry.name)))
    }

    #[oai(path = "/:collection/entries/", method = "get")]
    async fn list_entries(
        &self,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        page_size: Query<Option<u64>>,
        page: Query<Option<u64>>,
    ) -> Result<ListEntriesResponse> {
        let page_size = page_size.0.unwrap_or(20).min(100);
        let page = page.0.unwrap_or(1).max(1);

        let Some(collection) = entities::collections::Entity::find()
            .filter(entities::collections::Column::Name.eq(collection.clone()))
            .one(*db)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(ListEntriesResponse::NotFound);
        };

        let mut query = entities::entries::Entity::find()
            .filter(entities::entries::Column::CollectionId.eq(collection.id));
        /*
        if let Some(text) = text_search.0 {
            query = query
                .left_join(entities::entry_text_values::Entity)
                .filter(Expr::cust_with_values(
                    "to_tsvector('english', value) @@ to_tsquery('english', $1)",
                    vec![sea_orm::Value::from(text.clone())],
                ))
                .left_join(entities::entry_typst_text_values::Entity)
                .filter(Expr::cust_with_values(
                    "to_tsvector('english', rendered) @@ to_tsquery('english', $1)",
                    vec![sea_orm::Value::from(text)],
                ));
        }

        if let Some(date) = date_after.0 {
            query = query.left_join(entities::entry_date_time_values::Entity)
                .filter(entities::entry_date_time_values::Column::Value.gte(date.naive_utc()));
        }
        if let Some(date) = date_before.0 {
            query = query.left_join(entities::entry_date_time_values::Entity)
                .filter(entities::entry_date_time_values::Column::Value.lte(date.naive_utc()));
        } */

        let entries = query
            .paginate(*db, page_size)
            .fetch_page(page - 1)
            .await
            .map_err(InternalServerError)?
            .into_iter()
            .map(|e| e.name)
            .collect::<Vec<_>>();

        Ok(ListEntriesResponse::Ok(Json(entries)))
    }

    #[oai(path = "/:collection/entries/:id", method = "get")]
    async fn get_entry(
        &self,
        db: Data<&DatabaseConnection>,
        collection: Path<String>,
        id: Path<String>,
    ) -> Result<GetEntryResponse> {
        let Some(entry) = entities::entries::Entity::find()
            .filter(entities::entries::Column::Name.eq(id.clone()))
            .left_join(entities::collections::Entity)
            .filter(entities::collections::Column::Name.eq(collection.clone()))
            .one(*db)
            .await
            .map_err(InternalServerError)?
        else {
            return Ok(GetEntryResponse::NotFound);
        };

        let fields = entities::fields::Entity::find()
            .filter(entities::fields::Column::CollectionId.eq(entry.collection_id))
            .all(*db)
            .await
            .map_err(InternalServerError)?;

        let mut values = Vec::new();

        for field in fields {
            let value = get_entry_field_value(&db, &entry, &field).await?;
            values.push(value);
        }

        Ok(GetEntryResponse::Ok(Json(GetEntryData { entry, values })))
    }
}

async fn get_entry_field_value(
    db: &DatabaseConnection,
    entry: &entities::entries::Model,
    field: &entities::fields::Model,
) -> Result<serde_json::Value, poem::Error> {
    match field.data_type {
        DataTypes::Text => {
            if let Some(v) = entities::entry_text_values::Entity::find()
                .filter(entities::entry_text_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_text_values::Column::FieldId.eq(field.id))
                .find_also_related(entities::fields::Entity)
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v.0).unwrap_or(serde_json::Value::Null);
                if let Some(field) = v.1 {
                    value["field_name"] = serde_json::Value::String(field.name);
                }
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::TypstText => {
            if let Some(v) = entities::entry_typst_text_values::Entity::find()
                .filter(entities::entry_typst_text_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_typst_text_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::Boolean => {
            if let Some(v) = entities::entry_boolean_values::Entity::find()
                .filter(entities::entry_boolean_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_boolean_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::Number => {
            if let Some(v) = entities::entry_number_values::Entity::find()
                .filter(entities::entry_number_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_number_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::Relation => {
            let rels = entities::entry_relation_values::Entity::find()
                .filter(entities::entry_relation_values::Column::FromEntryId.eq(entry.id.clone()))
                .filter(entities::entry_relation_values::Column::FieldId.eq(field.id))
                .all(db)
                .await
                .map_err(InternalServerError)?;
            let mut value = serde_json::to_value(rels).unwrap_or(serde_json::Value::Null);
            value["field_name"] = serde_json::Value::String(field.name.clone());
            Ok(value)
        }
        DataTypes::DateTime => {
            if let Some(v) = entities::entry_date_time_values::Entity::find()
                .filter(entities::entry_date_time_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_date_time_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::TextList => {
            if let Some(v) = entities::entry_text_list_values::Entity::find()
                .filter(entities::entry_text_list_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_text_list_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::NumberList => {
            if let Some(v) = entities::entry_number_list_values::Entity::find()
                .filter(entities::entry_number_list_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_number_list_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        DataTypes::Object => {
            if let Some(v) = entities::entry_object_values::Entity::find()
                .filter(entities::entry_object_values::Column::EntryId.eq(entry.id.clone()))
                .filter(entities::entry_object_values::Column::FieldId.eq(field.id))
                .one(db)
                .await
                .map_err(InternalServerError)?
            {
                let mut value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
                value["field_name"] = serde_json::Value::String(field.name.clone());
                Ok(value)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
    }
}

async fn create_entry_field_value(
    trx: &sea_orm::DatabaseTransaction,
    entry_id: &Uuid,
    field_model: &entities::fields::Model,
    value: &serde_json::Value,
) -> Result<(), poem::Error> {
    use entities::sea_orm_active_enums::DataTypes;
    match field_model.data_type {
        DataTypes::Text => {
            let text: String = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string("Invalid text format", poem::http::StatusCode::BAD_REQUEST)
            })?;
            entities::entry_text_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(Some(text)),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::TypstText => {
            let raw: String = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid typst text format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            let template = TypstEngine::builder().main_file(raw.clone()).build();
            let out = template.compile().output;
            let doc = out.map_err(|why| {
                poem::Error::from_string(
                    format!("Typst compilation failed: {}", why),
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            
        

            let rendered = typst_html::html(&doc).map_err(|_| {
                poem::Error::from_string(
                    "Error creating typst",
                    poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                )
            })?;
            entities::entry_typst_text_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                raw: Set(raw),
                rendered: Set(rendered),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::Boolean => {
            let v: bool = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid boolean format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            entities::entry_boolean_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(Some(v)),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::Number => {
            let v: f64 = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid number format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            entities::entry_number_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(Some(v)),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::Relation => {
            let v: Vec<String> = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid relation format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            let to_entries = entities::entries::Entity::find()
                .filter(entities::entries::Column::Id.is_in(v.clone()))
                .all(trx)
                .await
                .map_err(InternalServerError)?;
            if to_entries.is_empty() {
                return Err(poem::Error::from_string(
                    "No entries found for the given relation",
                    poem::http::StatusCode::BAD_REQUEST,
                ));
            }
            for to_entry in to_entries {
                entities::entry_relation_values::ActiveModel {
                    from_entry_id: Set(entry_id.clone()),
                    field_id: Set(field_model.id),
                    to_entry_id: Set(to_entry.id),
                    ..Default::default()
                }
                .insert(trx)
                .await
                .map_err(InternalServerError)?;
            }
        }
        DataTypes::DateTime => {
            let date: DateTime<Utc> = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string("Invalid date format", poem::http::StatusCode::BAD_REQUEST)
            })?;
            entities::entry_date_time_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(Some(date.naive_utc())),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::TextList => {
            let list: Vec<String> = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid text list format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            entities::entry_text_list_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(Some(list)),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::NumberList => {
            let list: Vec<f64> = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid number list format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            entities::entry_number_list_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(Some(list)),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
        DataTypes::Object => {
            entities::entry_object_values::ActiveModel {
                entry_id: Set(entry_id.clone()),
                field_id: Set(field_model.id),
                value: Set(value.clone()),
                ..Default::default()
            }
            .insert(trx)
            .await
            .map_err(InternalServerError)?;
        }
    }
    Ok(())
}
