use chrono::{DateTime, Utc};
use entities::sea_orm_active_enums::DataTypes;
use poem::{Result, error::InternalServerError};

use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, QueryFilter, Related, Select,
};
use serde::Serialize;
use typst_as_lib::TypstEngine;
use uuid::Uuid;

macro_rules! get_value_entity {
    (Text) => {
        entities::entry_text_values::Entity
    };
    (TypstText) => {
        entities::entry_typst_text_values::Entity
    };
    (Boolean) => {
        entities::entry_boolean_values::Entity
    };
    (Number) => {
        entities::entry_number_values::Entity
    };
    (Relation) => {
        entities::entry_relation_values::Entity
    };
    (DateTime) => {
        entities::entry_date_time_values::Entity
    };
    (TextList) => {
        entities::entry_text_list_values::Entity
    };
    (NumberList) => {
        entities::entry_number_list_values::Entity
    };
    (Object) => {
        entities::entry_object_values::Entity
    };
}
macro_rules! get_value_column {
    (Text) => {
        entities::entry_text_values::Column
    };
    (TypstText) => {
        entities::entry_typst_text_values::Column
    };
    (Boolean) => {
        entities::entry_boolean_values::Column
    };
    (Number) => {
        entities::entry_number_values::Column
    };
    (Relation) => {
        entities::entry_relation_values::Column
    };
    (DateTime) => {
        entities::entry_date_time_values::Column
    };
    (TextList) => {
        entities::entry_text_list_values::Column
    };
    (NumberList) => {
        entities::entry_number_list_values::Column
    };
    (Object) => {
        entities::entry_object_values::Column
    };
}

macro_rules! get_value_active_model {
    (Text) => {
        entities::entry_text_values::ActiveModel
    };
    (TypstText) => {
        entities::entry_typst_text_values::ActiveModel
    };
    (Boolean) => {
        entities::entry_boolean_values::ActiveModel
    };
    (Number) => {
        entities::entry_number_values::ActiveModel
    };
    (Relation) => {
        entities::entry_relation_values::ActiveModel
    };
    (DateTime) => {
        entities::entry_date_time_values::ActiveModel
    };
    (TextList) => {
        entities::entry_text_list_values::ActiveModel
    };
    (NumberList) => {
        entities::entry_number_list_values::ActiveModel
    };
    (Object) => {
        entities::entry_object_values::ActiveModel
    };
}

macro_rules! create_simple_value {
    ($trx:expr, $entry_id:expr, $field_model:expr, $value:expr, $type:ident, $rust_type:ty) => {{
        let v: $rust_type = serde_json::from_value($value.clone()).map_err(|_| {
            poem::Error::from_string(
                concat!("Invalid ", stringify!($type), " format"),
                poem::http::StatusCode::BAD_REQUEST,
            )
        })?;
        
        let mut model = <get_value_active_model!($type) as ActiveModelTrait>::default();
        model.entry_id = Set($entry_id.clone());
        model.field_id = Set($field_model.id);
        model.value = Set(Some(v));
        model.insert($trx).await.map_err(InternalServerError)?;

        Ok(())
    }};
}

pub async fn create_entry_field_value(
    trx: &sea_orm::DatabaseTransaction,
    entry_id: &Uuid,
    field_model: &entities::fields::Model,
    value: &serde_json::Value,
) -> Result<(), poem::Error> {
    use entities::sea_orm_active_enums::DataTypes;
    
    match field_model.data_type {
        DataTypes::Text => create_simple_value!(trx, entry_id, field_model, value, Text, String),
        DataTypes::Boolean => create_simple_value!(trx, entry_id, field_model, value, Boolean, bool),
        DataTypes::Number => create_simple_value!(trx, entry_id, field_model, value, Number, f64),
        DataTypes::TextList => create_simple_value!(trx, entry_id, field_model, value, TextList, Vec<String>),
        DataTypes::NumberList => create_simple_value!(trx, entry_id, field_model, value, NumberList, Vec<f64>),
        
        DataTypes::TypstText => {
            let raw: String = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid typst text format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            
            let rendered = compile_typst_text(&raw)?;
            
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
            
            Ok(())
        }
        
        DataTypes::Relation => {
            let to_entry_ids: Vec<String> = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid relation format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
            })?;
            
            create_relation(trx, entry_id, field_model.id, &to_entry_ids).await
        }
        
        DataTypes::DateTime => {
            let date: DateTime<Utc> = serde_json::from_value(value.clone()).map_err(|_| {
                poem::Error::from_string(
                    "Invalid date format",
                    poem::http::StatusCode::BAD_REQUEST,
                )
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
            
            Ok(())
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
            
            Ok(())
        }
    }
}

fn model_to_value_with_field_name(
    model: (impl Serialize, Option<entities::fields::Model>),
) -> anyhow::Result<serde_json::Value> {
    let mut value = serde_json::to_value(model.0)?;
    if let Some(field) = model.1 {
        value["field_name"] = serde_json::Value::String(field.name);
    }

    Ok(value)
}

pub async fn get_model_and_value<E>(
    db: &impl ConnectionTrait,
    select: Select<E>,
) -> anyhow::Result<serde_json::Value>
where
    E: EntityTrait + Related<entities::fields::Entity>,
    E::Model: Serialize,
{
    if let Some(v) = select
        .find_also_related(entities::fields::Entity)
        .one(db)
        .await?
    {
        model_to_value_with_field_name(v)
    } else {
        Ok(serde_json::Value::Null)
    }
}

pub async fn get_entry_field_value(
    db: &DatabaseConnection,
    entry: &entities::entries::Model,
    field: &entities::fields::Model,
) -> Result<serde_json::Value, poem::Error> {
    match field.data_type {
        DataTypes::Text => get_model_and_value(
            db,
            <get_value_entity!(Text)>::find()
                .filter(<get_value_column!(Text)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(Text)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::TypstText => get_model_and_value(
            db,
            <get_value_entity!(TypstText)>::find()
                .filter(<get_value_column!(TypstText)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(TypstText)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::Boolean => get_model_and_value(
            db,
            <get_value_entity!(Boolean)>::find()
                .filter(<get_value_column!(Boolean)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(Boolean)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::Number => get_model_and_value(
            db,
            <get_value_entity!(Number)>::find()
                .filter(<get_value_column!(Number)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(Number)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::Relation => get_model_and_value(
            db,
            <get_value_entity!(Relation)>::find()
                .filter(<get_value_column!(Relation)>::FromEntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(Relation)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::DateTime => get_model_and_value(
            db,
            <get_value_entity!(DateTime)>::find()
                .filter(<get_value_column!(DateTime)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(DateTime)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::TextList => get_model_and_value(
            db,
            <get_value_entity!(TextList)>::find()
                .filter(<get_value_column!(TextList)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(TextList)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::NumberList => get_model_and_value(
            db,
            <get_value_entity!(NumberList)>::find()
                .filter(<get_value_column!(NumberList)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(NumberList)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
        DataTypes::Object => get_model_and_value(
            db,
            <get_value_entity!(Object)>::find()
                .filter(<get_value_column!(Object)>::EntryId.eq(entry.id.clone()))
                .filter(<get_value_column!(Object)>::FieldId.eq(field.id)),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        }),
    }
}


/// Deletes all existing values for a specific field of an entry
pub async fn delete_existing_field_values(
    trx: &impl ConnectionTrait,
    field: &entities::fields::Model,
    entry_id: &Uuid,
) -> Result<(), poem::Error> {
    match field.data_type {
        DataTypes::Text => {
            <get_value_entity!(Text)>::delete_many()
                .filter(<get_value_column!(Text)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(Text)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::TypstText => {
            <get_value_entity!(TypstText)>::delete_many()
                .filter(<get_value_column!(TypstText)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(TypstText)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::Boolean => {
            <get_value_entity!(Boolean)>::delete_many()
                .filter(<get_value_column!(Boolean)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(Boolean)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::Number => {
            <get_value_entity!(Number)>::delete_many()
                .filter(<get_value_column!(Number)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(Number)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::Relation => {
            <get_value_entity!(Relation)>::delete_many()
                .filter(<get_value_column!(Relation)>::FromEntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(Relation)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::DateTime => {
            <get_value_entity!(DateTime)>::delete_many()
                .filter(<get_value_column!(DateTime)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(DateTime)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::TextList => {
            <get_value_entity!(TextList)>::delete_many()
                .filter(<get_value_column!(TextList)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(TextList)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::NumberList => {
            <get_value_entity!(NumberList)>::delete_many()
                .filter(<get_value_column!(NumberList)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(NumberList)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
        DataTypes::Object => {
            <get_value_entity!(Object)>::delete_many()
                .filter(<get_value_column!(Object)>::EntryId.eq(entry_id.clone()))
                .filter(<get_value_column!(Object)>::FieldId.eq(field.id))
                .exec(trx)
                .await
        }
    }
    .map_err(InternalServerError)?;

    Ok(())
}
/// Compiles Typst text and returns the rendered HTML
pub fn compile_typst_text(raw: &str) -> Result<String, poem::Error> {
    let template = TypstEngine::builder().main_file(raw.to_string()).build();
    let out = template.compile().output;
    let doc = out.map_err(|why| {
        poem::Error::from_string(
            format!("Typst compilation failed: {}", why),
            poem::http::StatusCode::BAD_REQUEST,
        )
    })?;

    typst_html::html(&doc).map_err(|_| {
        poem::Error::from_string(
            "Error creating typst",
            poem::http::StatusCode::INTERNAL_SERVER_ERROR,
        )
    })
}

/// Creates a relation between entries
async fn create_relation(
    trx: &impl ConnectionTrait,
    from_entry_id: &Uuid,
    field_id: Uuid,
    to_entry_ids: &[String],
) -> Result<(), poem::Error> {
    let to_entries = entities::entries::Entity::find()
        .filter(entities::entries::Column::Id.is_in(to_entry_ids.to_vec()))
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
            from_entry_id: Set(from_entry_id.clone()),
            field_id: Set(field_id),
            to_entry_id: Set(to_entry.id),
            ..Default::default()
        }
        .insert(trx)
        .await
        .map_err(InternalServerError)?;
    }

    Ok(())
}
