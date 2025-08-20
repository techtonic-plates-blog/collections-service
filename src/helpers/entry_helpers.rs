use chrono::{Utc};
use entities::sea_orm_active_enums::DataTypes;
use poem::{Result, error::InternalServerError};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, FromQueryResult, QueryFilter, Related, Select, Statement,
};
use serde::Serialize;
use typst_as_lib::TypstEngine;
use uuid::Uuid;

#[macro_export]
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

#[macro_export]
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



fn model_name_from_data_type(data_type: &DataTypes) -> &'static str {
    match data_type {
        DataTypes::Text => "entry_text_values",
        DataTypes::TypstText => "entry_typst_text_values",
        DataTypes::Boolean => "entry_boolean_values",
        DataTypes::Number => "entry_number_values",
        DataTypes::Relation => "entry_relation_values",
        DataTypes::DateTime => "entry_date_time_values",
        DataTypes::TextList => "entry_text_list_values",
        DataTypes::NumberList => "entry_number_list_values",
        DataTypes::Object => "entry_object_values",
    }
}

pub async fn create_entry_field_value(
    db: &impl ConnectionTrait,
    entry_id: &Uuid,
    field_model: &entities::fields::Model,
    value: &serde_json::Value,
) -> Result<(), poem::Error> {
    use entities::sea_orm_active_enums::DataTypes;

    match field_model.data_type {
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
            .insert(db)
            .await
            .map_err(InternalServerError)?;

            Ok(())
        }
        DataTypes::Relation => {
            let to_entry_ids: Vec<String> =
                serde_json::from_value(value.clone()).map_err(|_| {
                    poem::Error::from_string(
                        "Invalid relation format",
                        poem::http::StatusCode::BAD_REQUEST,
                    )
                })?;

            create_relation(db, entry_id, field_model.id, &to_entry_ids).await
        }

        _ => {
            let sql = format!(
                "INSERT INTO {} (entry_id, field_id, created_at, value) VALUES ($1, $2, $3, $4)",
                model_name_from_data_type(&field_model.data_type)
            );
            let statement = Statement::from_sql_and_values(
                db.get_database_backend(),
                sql,
                vec![
                    sea_orm::Value::from(entry_id.clone()),
                    field_model.id.into(),
                    sea_orm::Value::from(Utc::now()),
                    sea_orm::Value::from(value.clone()),
                ],
            );
            db.execute(statement).await.map_err(InternalServerError)?;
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
        _ => {
            let table = model_name_from_data_type(&field.data_type);
            let stmt = Statement::from_sql_and_values(
                db.get_database_backend(),
                format!(
                    "SELECT v.*, f.name as field_name FROM {} v LEFT JOIN fields f ON v.field_id = f.id WHERE v.entry_id = $1 AND v.field_id = $2",
                    table
                ),
                vec![sea_orm::Value::from(entry.id.clone()), field.id.into()],
            );
            let res = sea_orm::JsonValue::find_by_statement(stmt)
                .one(db)
                .await
                .map_err(InternalServerError)?;
            if let Some(v) = res {
                Ok(v)
            } else {
                Ok(serde_json::Value::Null)
            }
        }
    }
}

/// Deletes all existing values for a specific field of an entry
pub async fn delete_existing_field_values(
    trx: &impl ConnectionTrait,
    field: &entities::fields::Model,
    entry_id: &Uuid,
) -> Result<(), poem::Error> {
    let table = model_name_from_data_type(&field.data_type);
    let stmt = Statement::from_sql_and_values(
        trx.get_database_backend(),
        format!(
            "DELETE FROM {} WHERE entry_id = $1 AND field_id = $2",
            table
        ),
        vec![sea_orm::Value::from(entry_id.clone()), field.id.into()],
    );
    trx.execute(stmt).await.map_err(InternalServerError)?;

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
